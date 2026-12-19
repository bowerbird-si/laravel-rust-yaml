//! Conformance test runner for the PHP-generated `lint:yaml` fixtures (the `lint` group).
//!
//! PHP's command runs on relative file names inside a fresh directory, so every case runs the
//! linter in a child process of this test binary whose working directory is that directory.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use laravel_rust_yaml_core::{LintFormat, LintOptions, Linter};
use serde::Serialize;
use serde_json::Value as JsonValue;
use tempfile::TempDir;

const CASE_ENV: &str = "LARAVEL_RUST_YAML_LINT_CASE";
const RESULT_ENV: &str = "LARAVEL_RUST_YAML_LINT_RESULT";
/// What the PHP generator writes in place of the case directory.
const DIRECTORY_PLACEHOLDER: &str = "<dir>";

/// What the port answered for one case, in the shape of the fixture's `out`.
#[derive(Serialize)]
struct LintOutput {
    error: Option<String>,
    exit_code: i64,
    json: Option<JsonValue>,
    json_text: Option<String>,
    text: Option<String>,
}

fn lint_cases() -> Vec<JsonValue> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fixtures/lint.json");
    let doc: JsonValue = serde_json::from_str(&fs::read_to_string(&path).expect("read lint fixtures"))
        .expect("parse lint fixtures");
    doc["cases"].as_array().expect("cases").clone()
}

fn option<'a>(case: &'a JsonValue, name: &str) -> Option<&'a JsonValue> {
    case.get("options").and_then(|options| options.get(name))
}

fn lint_options(case: &JsonValue) -> LintOptions {
    let mut options = LintOptions::default();
    options.parse_tags = option(case, "parse_tags")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    // As in PHP: an explicit --check-schema, or --schema, fails when the validation cannot run.
    options.require_schema = option(case, "check_schema")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    if let Some(check_schema) = option(case, "check_schema").and_then(JsonValue::as_bool) {
        options.check_schema = check_schema;
    }
    options.schema = option(case, "schema")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    options.require_schema |= options.schema.is_some();
    options.excludes = option(case, "exclude")
        .and_then(JsonValue::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(JsonValue::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    options.display_correct_files = option(case, "verbose")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    // PHP's command names schemas relative to the working directory.
    options.base_dir = std::env::current_dir()
        .ok()
        .map(|dir| dir.to_string_lossy().into_owned());
    options
}

/// The format a case asks for, or the error for one the command rejects.
fn lint_format(case: &JsonValue) -> Result<LintFormat, String> {
    match option(case, "format").and_then(JsonValue::as_str) {
        Some(name) => LintFormat::parse(name).map_err(|e| e.to_string()),
        None => Ok(LintFormat::Txt),
    }
}

/// Runs one case in the working directory, as the child of [`conformance_lint`].
fn run_lint_case(case: &JsonValue) -> LintOutput {
    let linter = Linter::new(lint_options(case));
    let run = || -> Result<(i64, String), String> {
        // The command reads its options before it lints anything.
        let format = lint_format(case)?;
        let targets: Vec<String> = case["targets"]
            .as_array()
            .expect("targets")
            .iter()
            .map(|target| target.as_str().expect("target").to_owned())
            .collect();
        let stdin = case["stdin"].as_str().unwrap_or("").as_bytes();
        let report = linter
            .lint_arguments(&targets, stdin)
            .map_err(|e| e.to_string())?;
        let text = linter.format_report(&report, format).map_err(|e| e.to_string())?;
        Ok((i64::from(report.exit_code()), text))
    };

    match run() {
        Ok((exit_code, text)) => {
            if lint_format(case) == Ok(LintFormat::Json) {
                let json = serde_json::from_str(&text).expect("the port's JSON parses");
                LintOutput {
                    error: None,
                    exit_code,
                    json: Some(json),
                    json_text: Some(text),
                    text: None,
                }
            } else {
                LintOutput {
                    error: None,
                    exit_code,
                    json: None,
                    json_text: None,
                    text: Some(text),
                }
            }
        }
        Err(message) => LintOutput {
            error: Some(message),
            exit_code: 255,
            json: None,
            json_text: None,
            text: None,
        },
    }
}

/// Orders report rows as the fixture does: PHP lists a directory's files in the order the file
/// system returns them, which is not part of the behaviour.
fn sorted_rows(rows: &mut JsonValue) {
    let key = |row: &JsonValue| {
        (
            row["file"].as_str().unwrap_or("").to_owned(),
            i64::from(!row["valid"].as_bool().unwrap_or(false)),
            row["line"].as_i64().unwrap_or(0),
        )
    };
    rows.as_array_mut().expect("rows").sort_by_key(key);
}

/// The lines of a report that a CI provider reads.
fn annotations(text: &str) -> Vec<&str> {
    text.lines().filter(|line| line.starts_with("::")).collect()
}

fn without_fingerprints(report: &mut JsonValue) {
    for item in report.as_array_mut().expect("GitLab report rows") {
        item.as_object_mut()
            .expect("GitLab report row")
            .remove("fingerprint");
    }
}

#[test]
fn conformance_lint() {
    if let Ok(case_id) = std::env::var(CASE_ENV) {
        let case = lint_cases()
            .into_iter()
            .find(|case| case["id"] == case_id)
            .expect("the case exists");
        let result = serde_json::to_vec(&run_lint_case(&case)).expect("serialize the result");
        fs::write(std::env::var_os(RESULT_ENV).expect("result path"), result).expect("write result");
        return;
    }

    // Differences are collected and reported together.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut failures = Vec::new();

    for case in lint_cases() {
        let id = case["id"].as_str().expect("case id");
        let format = lint_format(&case).unwrap_or(LintFormat::Txt);
        let directory = TempDir::new().expect("case directory");
        for (key, encoded) in [("files", false), ("files_b64", true)] {
            for (name, content) in case[key].as_object().into_iter().flatten() {
                let path = directory.path().join(name);
                fs::create_dir_all(path.parent().expect("parent")).expect("create folder");
                let bytes = if encoded {
                    BASE64_STANDARD
                        .decode(content.as_str().expect("base64"))
                        .expect("valid base64")
                } else {
                    content.as_str().expect("content").as_bytes().to_vec()
                };
                fs::write(path, bytes).expect("write case file");
            }
        }

        let result_path = directory.path().join(".lint-result.json");
        let status = Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", "conformance_lint", "--nocapture"])
            .env(CASE_ENV, id)
            .env(RESULT_ENV, &result_path)
            .current_dir(directory.path())
            .status()
            .expect("run the child test process");
        assert!(status.success(), "case {id}: the child test process failed");

        // A schema that could not be loaded is named by its real path; PHP's generator writes a placeholder.
        let result = fs::read_to_string(&result_path)
            .unwrap_or_else(|e| panic!("case {id}: the child wrote no result: {e}"))
            .replace(directory.path().to_string_lossy().as_ref(), DIRECTORY_PLACEHOLDER);
        let actual: JsonValue = serde_json::from_str(&result).expect("the child's result parses");

        // Every case is reported, so one run shows every difference.
        let checked = std::panic::catch_unwind(|| assert_lint_case(id, format, &case["out"], &actual));
        if let Err(failure) = checked {
            let message = failure
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| failure.downcast_ref::<&str>().map(|text| text.to_string()))
                .unwrap_or_default();
            failures.push(message);
        }
    }

    std::panic::set_hook(previous_hook);
    assert!(
        failures.is_empty(),
        "{} lint case(s) differ from PHP:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

fn assert_lint_case(id: &str, format: LintFormat, expected: &JsonValue, actual: &JsonValue) {
    if let Some(error) = expected.get("error") {
        assert_eq!(
            actual["error"].as_str(),
            Some(error["message"].as_str().expect("PHP error message")),
            "case {id}: the rejected command's message"
        );
        return;
    }
    assert_eq!(
        actual["exit_code"].as_i64(),
        expected["exit_code"].as_i64(),
        "case {id}: exit code, the port answered {}",
        actual["error"]
    );

    match format {
        LintFormat::Json => {
            let mut expected_rows = expected["json"].clone();
            sorted_rows(&mut expected_rows);
            let mut actual_rows = actual["json"].clone();
            sorted_rows(&mut actual_rows);
            assert_eq!(actual_rows, expected_rows, "case {id}: JSON report rows");

            // PHP escapes characters outside ASCII in JSON as \uXXXX; the port keeps them.
            let expected_text = expected["json_text"].as_str().expect("PHP JSON text");
            if !expected_text.contains("\\u") {
                assert_eq!(
                    actual["json_text"].as_str(),
                    Some(expected_text),
                    "case {id}: JSON report text"
                );
            }
        }
        LintFormat::Gitlab => {
            let mut expected_report: JsonValue =
                serde_json::from_str(expected["stdout"].as_str().expect("PHP output")).expect("PHP report");
            let mut actual_report: JsonValue =
                serde_json::from_str(actual["text"].as_str().expect("the port's report"))
                    .expect("the port's report parses");
            // A GitLab fingerprint identifies a finding across runs; the port's hash is its own.
            without_fingerprints(&mut expected_report);
            without_fingerprints(&mut actual_report);
            assert_eq!(actual_report, expected_report, "case {id}: GitLab report");
        }
        LintFormat::Github | LintFormat::Txt => {
            // The wording is PHP's; the layout of the console blocks is the console's own.
            let text = actual["text"].as_str().expect("the port's report");
            for message in expected["stdout"].as_str().expect("PHP output").lines() {
                if let Some(message) = message.strip_prefix("  >> ") {
                    assert!(
                        text.contains(message),
                        "case {id}: the report must contain {message:?}"
                    );
                }
            }
            if format == LintFormat::Github {
                assert_eq!(
                    annotations(text),
                    annotations(expected["stdout"].as_str().expect("PHP output")),
                    "case {id}: GitHub annotations"
                );
            }
        }
        _ => unreachable!("every lint format is handled"),
    }
}
