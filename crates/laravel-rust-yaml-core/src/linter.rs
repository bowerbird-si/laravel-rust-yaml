//! YAML file/directory linter and CI report formatters (`txt`, `json`, `github`, `gitlab`).
//!
//! Provenance: ported from `Symfony\Component\Yaml\Command\LintCommand` in `symfony/yaml` v8.2.1
//! (`MIT`, commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::YamlError;
use crate::flags::ParseFlags;
use crate::limits::ParserLimits;
use crate::parser::{Parser, oversized_input_stream};
use crate::schema::{FileHeaderSchemaResolver, SCHEMA_NONE, SchemaValidator};

/// Output format supported by [`Linter::format_report`].
///
/// Mirrors PHP's `lint:yaml --format=...` options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum LintFormat {
    /// Human-readable text summary.
    #[default]
    Txt,
    /// Pretty-printed JSON array matching Symfony's `--format=json`.
    Json,
    /// Human-readable text plus GitHub Actions `::error` annotations (`--format=github`).
    Github,
    /// GitLab Code Quality JSON report (`--format=gitlab`).
    Gitlab,
}

impl LintFormat {
    /// Parses a CLI format name (`txt`, `json`, `github`, `gitlab`).
    ///
    /// # Errors
    ///
    /// Returns [`YamlError::Io`] if the format name is not supported.
    pub fn parse(name: &str) -> Result<Self, YamlError> {
        match name {
            "txt" => Ok(Self::Txt),
            "json" => Ok(Self::Json),
            "github" => Ok(Self::Github),
            "gitlab" => Ok(Self::Gitlab),
            _ => Err(YamlError::Io(
                "Supported formats are \"txt\", \"json\", \"github\", \"gitlab\".".to_owned(),
            )),
        }
    }
}

/// Options controlling [`Linter`] behavior.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LintOptions {
    /// Allow custom `!tag` syntax (`--parse-tags`).
    pub parse_tags: bool,
    /// Validate parsed documents against their declared or forced local JSON Schema (`--check-schema`).
    pub check_schema: bool,
    /// Fail when a declared schema is unavailable or remote (set when `--check-schema` or
    /// `--schema` was explicitly requested).
    pub require_schema: bool,
    /// Forced local JSON Schema file path applied to every linted document (`--schema`).
    pub schema: Option<String>,
    /// File paths to exclude when traversing directories (`--exclude`).
    pub excludes: Vec<String>,
    /// Display valid files in `txt`/`github` output (verbose mode).
    pub display_correct_files: bool,
    /// Base directory for relativizing displayed schema paths.
    pub base_dir: Option<String>,
    /// Resource bounds passed to the underlying [`Parser`].
    pub limits: ParserLimits,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            parse_tags: false,
            check_schema: true,
            require_schema: false,
            schema: None,
            excludes: Vec::new(),
            display_correct_files: false,
            base_dir: None,
            limits: ParserLimits::new(),
        }
    }
}

impl LintOptions {
    /// Validates option combinations (rejecting `--schema` combined with `--no-check-schema`).
    ///
    /// # Errors
    ///
    /// Returns [`YamlError::Io`] when conflicting options are set.
    pub fn validate(&self) -> Result<(), YamlError> {
        if self.schema.is_some() && !self.check_schema {
            return Err(YamlError::Io(
                "The \"--schema\" option cannot be used with \"--no-check-schema\".".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Result of linting a single YAML file or stdin stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileLintResult {
    /// File path (or `None` when linted from stdin).
    pub file: Option<String>,
    /// 1-based line number of the first error, when invalid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
    /// Whether the file passed syntax (and optional schema) checks.
    pub valid: bool,
    /// Error message when invalid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Schema path used to validate the file, if schema checking was active.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Non-local or missing schema skipped when `require_schema` is `false`.
    #[serde(skip)]
    pub unavailable_schema: Option<String>,
}

/// Aggregated lint results across one or more YAML files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintReport {
    /// Per-file lint results in deterministic order.
    pub files: Vec<FileLintResult>,
}

impl LintReport {
    /// Returns the number of files that contained errors.
    #[must_use]
    pub fn error_count(&self) -> usize {
        self.files.iter().filter(|f| !f.valid).count()
    }

    /// Returns `true` if every linted file is valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.error_count() == 0
    }

    /// Returns the CLI exit code (`0` when all valid, `1` when any file failed).
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        if self.is_valid() { 0 } else { 1 }
    }
}

/// Lints YAML strings, files, and directories with optional local JSON Schema validation.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Command\LintCommand`.
#[derive(Debug, Clone)]
pub struct Linter {
    options: LintOptions,
    resolver: FileHeaderSchemaResolver,
    validator: SchemaValidator,
}

impl Default for Linter {
    fn default() -> Self {
        Self::new(LintOptions::default())
    }
}

impl Linter {
    /// Creates a new linter with the given options.
    #[must_use]
    pub const fn new(options: LintOptions) -> Self {
        Self {
            options,
            resolver: FileHeaderSchemaResolver::new(),
            validator: SchemaValidator::new(),
        }
    }

    /// Returns the active [`LintOptions`].
    #[must_use]
    pub const fn options(&self) -> &LintOptions {
        &self.options
    }

    /// Lints a single YAML string (with optional source file path for relative schema lookup).
    ///
    /// # Errors
    ///
    /// Returns [`YamlError`] if [`LintOptions`] are invalid.
    pub fn lint_str(&self, content: &str, file: Option<&str>) -> Result<FileLintResult, YamlError> {
        self.options.validate()?;
        let parser = Parser::with_limits(self.options.limits)?;

        let mut flags = ParseFlags::CONSTANT;
        if self.options.parse_tags {
            flags |= ParseFlags::CUSTOM_TAGS;
        }
        if self.options.check_schema {
            flags |= ParseFlags::OBJECT_FOR_MAP;
        }

        let data = match parser.parse(content, flags) {
            Ok(d) => d,
            Err(e) => {
                return Ok(FileLintResult {
                    file: file.map(str::to_owned),
                    line: Some(e.parsed_line()),
                    valid: false,
                    message: Some(e.to_string()),
                    schema: None,
                    unavailable_schema: None,
                });
            }
        };

        if !self.options.check_schema {
            return Ok(FileLintResult {
                file: file.map(str::to_owned),
                line: None,
                valid: true,
                message: None,
                schema: None,
                unavailable_schema: None,
            });
        }

        let resolved_schema = self
            .options
            .schema
            .clone()
            .or_else(|| self.resolver.resolve(content, file));

        let Some(schema) = resolved_schema else {
            return Ok(FileLintResult {
                file: file.map(str::to_owned),
                line: None,
                valid: true,
                message: None,
                schema: None,
                unavailable_schema: None,
            });
        };

        if data.is_null() || (self.options.schema.is_none() && schema == SCHEMA_NONE) {
            return Ok(FileLintResult {
                file: file.map(str::to_owned),
                line: None,
                valid: true,
                message: None,
                schema: None,
                unavailable_schema: None,
            });
        }

        if !self.options.require_schema && !SchemaValidator::is_local_file(&schema) {
            return Ok(FileLintResult {
                file: file.map(str::to_owned),
                line: None,
                valid: true,
                message: None,
                schema: None,
                unavailable_schema: Some(schema),
            });
        }

        // Re-parse with DATETIME_AS_STRING so unquoted dates validate as JSON Schema strings,
        // matching Symfony's LintCommand::validate().
        let schema_flags = flags | ParseFlags::DATETIME_AS_STRING;
        let schema_data = match parser.parse(content, schema_flags) {
            Ok(d) => d,
            Err(e) => {
                return Ok(FileLintResult {
                    file: file.map(str::to_owned),
                    line: Some(e.parsed_line()),
                    valid: false,
                    message: Some(e.to_string()),
                    schema: None,
                    unavailable_schema: None,
                });
            }
        };

        match self.validator.validate(&schema_data, &schema, Some(content)) {
            Ok(violations) if violations.is_empty() => Ok(FileLintResult {
                file: file.map(str::to_owned),
                line: None,
                valid: true,
                message: None,
                schema: Some(schema),
                unavailable_schema: None,
            }),
            Ok(violations) => {
                let first_line = violations.first().map_or(0, |v| v.line as i64);
                let joined = violations
                    .iter()
                    .map(|v| v.message.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(FileLintResult {
                    file: file.map(str::to_owned),
                    line: Some(first_line),
                    valid: false,
                    message: Some(joined),
                    schema: Some(schema),
                    unavailable_schema: None,
                })
            }
            Err(e) => Ok(FileLintResult {
                file: file.map(str::to_owned),
                line: Some(0),
                valid: false,
                message: Some(e.to_string()),
                schema: Some(schema),
                unavailable_schema: None,
            }),
        }
    }

    /// Lints YAML read from `reader`, such as standard input.
    ///
    /// PHP equivalent: `file_get_contents()` followed by `LintCommand::validate()` in `lint:yaml`.
    /// At most one byte more than [`ParserLimits::max_input_bytes`] is read: a larger input is
    /// reported as invalid without being loaded, and so is input that is not UTF-8.
    ///
    /// # Errors
    ///
    /// Returns [`YamlError`] if [`LintOptions`] are invalid or the reader fails.
    pub fn lint_reader(&self, reader: impl Read, file: Option<&str>) -> Result<FileLintResult, YamlError> {
        self.options.validate()?;
        let limit = self.options.limits.max_input_bytes;
        let mut bytes = Vec::new();
        reader
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| YamlError::Io(e.to_string()))?;
        if bytes.len() > limit {
            return Ok(self.not_parsed(file, oversized_input_stream(limit, None).to_string()));
        }
        match String::from_utf8(bytes) {
            Ok(content) => self.lint_str(&content, file),
            Err(_) => Ok(self.not_parsed(
                file,
                "The YAML value does not appear to be valid UTF-8.".to_owned(),
            )),
        }
    }

    /// Lints what a `lint:yaml` invocation names: files, directories, or `-` for `stdin`.
    ///
    /// PHP equivalent: the `filename` argument of `LintCommand::execute()`, including its error
    /// for an empty argument list.
    ///
    /// # Errors
    ///
    /// Returns [`YamlError::Io`] when `filenames` is empty, a path does not exist or cannot be
    /// opened, or the options are invalid.
    pub fn lint_arguments(&self, filenames: &[String], stdin: impl Read) -> Result<LintReport, YamlError> {
        if filenames.len() == 1 && filenames[0] == "-" {
            return Ok(LintReport {
                files: vec![self.lint_reader(stdin, None)?],
            });
        }
        if filenames.is_empty() {
            return Err(YamlError::Io(
                "Please provide a filename or pipe file content to STDIN.".to_owned(),
            ));
        }
        self.lint_paths(filenames)
    }

    /// Lints one or more file or directory paths (recursively finding `*.yml` and `*.yaml` files
    /// inside directories, skipping any path in `options.excludes`).
    ///
    /// # Errors
    ///
    /// Returns [`YamlError::Io`] if any supplied path does not exist or cannot be opened.
    pub fn lint_paths<P: AsRef<Path>>(&self, paths: &[P]) -> Result<LintReport, YamlError> {
        self.options.validate()?;
        let excludes: HashSet<&str> = self.options.excludes.iter().map(String::as_str).collect();
        let mut results = Vec::new();

        for path in paths {
            let p = path.as_ref();
            if !p.exists() {
                return Err(YamlError::Io(format!(
                    "File or directory \"{}\" is not readable.",
                    p.display()
                )));
            }
            let files = collect_yaml_files(p)?;
            for file in files {
                let display = file.to_string_lossy().into_owned();
                if excludes.contains(display.as_str()) {
                    continue;
                }
                let handle = fs::File::open(&file).map_err(|_| {
                    YamlError::Io(format!("File or directory \"{display}\" is not readable."))
                })?;
                results.push(self.lint_reader(handle, Some(&display))?);
            }
        }

        Ok(LintReport { files: results })
    }

    /// The result for input that was rejected before it reached the parser. PHP's `lint:yaml`
    /// reports a `ParseException` without a line the same way: as an invalid file at line `-1`.
    fn not_parsed(&self, file: Option<&str>, message: String) -> FileLintResult {
        FileLintResult {
            file: file.map(str::to_owned),
            line: Some(-1),
            valid: false,
            message: Some(message),
            schema: None,
            unavailable_schema: None,
        }
    }

    /// Formats a [`LintReport`] in the requested [`LintFormat`].
    ///
    /// # Errors
    ///
    /// Returns [`YamlError::Io`] if JSON serialization fails.
    pub fn format_report(&self, report: &LintReport, format: LintFormat) -> Result<String, YamlError> {
        match format {
            LintFormat::Txt => Ok(self.format_txt(report, false)),
            LintFormat::Github => Ok(self.format_txt(report, true)),
            LintFormat::Json => format_json(report, self.options.check_schema),
            LintFormat::Gitlab => format_gitlab(report),
        }
    }

    fn format_txt(&self, report: &LintReport, github_annotations: bool) -> String {
        let mut out = String::new();
        let mut errored = 0usize;
        let mut suggest_tags = false;

        for info in &report.files {
            if info.valid && self.options.display_correct_files {
                out.push_str("OK");
                if let Some(ref f) = info.file {
                    out.push_str(&format!(" in {f}"));
                }
                out.push_str(&self.schema_comment(info));
                out.push('\n');
            } else if !info.valid {
                errored += 1;
                out.push_str("ERROR");
                if let Some(ref f) = info.file {
                    out.push_str(&format!(" in {f}"));
                }
                out.push_str(&self.schema_comment(info));
                out.push('\n');
                let msg = info.message.as_deref().unwrap_or("");
                out.push_str(&format!(" >> {msg}\n"));
                if msg.contains("PARSE_CUSTOM_TAGS") {
                    suggest_tags = true;
                }
                if github_annotations {
                    let file = info.file.as_deref().unwrap_or("php://stdin");
                    let line = info.line.unwrap_or(0);
                    out.push_str(&format!(
                        "::error file={},line={},col=0::{}\n",
                        escape_github_property(file),
                        line,
                        escape_github_data(msg)
                    ));
                }
            }
        }

        let total = report.files.len();
        if errored == 0 {
            let any_schema = report.files.iter().any(|f| f.schema.is_some());
            out.push_str(&format!(
                "All {total} YAML files contain valid syntax{}.\n",
                if any_schema {
                    " and conform to the schema"
                } else {
                    ""
                }
            ));
        } else {
            out.push_str(&format!(
                "{} YAML files have valid syntax and {errored} contain errors.{}\n",
                total - errored,
                if suggest_tags {
                    " Use the --parse-tags option if you want parse custom tags."
                } else {
                    ""
                }
            ));
        }

        out
    }

    fn schema_comment(&self, info: &FileLintResult) -> String {
        if !self.options.display_correct_files
            || !self.options.check_schema
            || (!info.valid && info.schema.is_none())
        {
            return String::new();
        }
        if let Some(ref schema) = info.schema {
            format!(" (validated against {})", self.relativize_schema(schema))
        } else if let Some(ref unavailable) = info.unavailable_schema {
            format!(" (schema {} not available)", self.relativize_schema(unavailable))
        } else {
            " (no schema)".to_owned()
        }
    }

    fn relativize_schema(&self, schema: &str) -> String {
        let Some(ref base) = self.options.base_dir else {
            return schema.to_owned();
        };
        let norm_base = base.replace('\\', "/");
        let norm_schema = schema.replace('\\', "/");
        let prefix = format!("{norm_base}/");
        if !norm_base.is_empty() && norm_schema.starts_with(&prefix) {
            schema[prefix.len()..].to_owned()
        } else {
            schema.to_owned()
        }
    }
}

/// PHP equivalent: `LintCommand::displayJson()`. A file that passed the schema check names the schema it
/// was checked against, as `null` when it had none.
fn format_json(report: &LintReport, schema_checked: bool) -> Result<String, YamlError> {
    #[derive(Serialize)]
    struct JsonRow {
        file: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        line: Option<i64>,
        valid: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        schema: Option<Option<String>>,
    }

    let rows: Vec<JsonRow> = report
        .files
        .iter()
        .map(|f| {
            let message = f.message.as_ref().map(|m| {
                if m.contains("PARSE_CUSTOM_TAGS") {
                    format!("{m} Use the --parse-tags option if you want parse custom tags.")
                } else {
                    m.clone()
                }
            });
            JsonRow {
                file: f.file.clone().unwrap_or_default(),
                line: f.line,
                valid: f.valid,
                message,
                schema: if f.valid && schema_checked {
                    Some(f.schema.clone())
                } else {
                    f.schema.clone().map(Some)
                },
            }
        })
        .collect();

    // PHP indents JSON by four spaces.
    let mut bytes = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(
        &mut bytes,
        serde_json::ser::PrettyFormatter::with_indent(b"    "),
    );
    rows.serialize(&mut serializer)
        .map_err(|e| YamlError::Io(e.to_string()))?;
    bytes.push(b'\n');
    String::from_utf8(bytes)
        .map(escape_json)
        .map_err(|e| YamlError::Io(e.to_string()))
}

fn format_gitlab(report: &LintReport) -> Result<String, YamlError> {
    #[derive(Serialize)]
    struct Lines {
        begin: i64,
    }
    #[derive(Serialize)]
    struct Location {
        path: String,
        lines: Lines,
    }
    #[derive(Serialize)]
    struct GitlabIssue {
        description: String,
        check_name: &'static str,
        fingerprint: String,
        severity: &'static str,
        location: Location,
    }

    let mut issues = Vec::new();
    for info in &report.files {
        if info.valid {
            continue;
        }
        let path = info.file.clone().unwrap_or_else(|| "php://stdin".to_owned());
        let line = info.line.unwrap_or(0);
        let description = info.message.clone().unwrap_or_default();
        let fingerprint = simple_fingerprint(&path, line, &description);
        issues.push(GitlabIssue {
            description,
            check_name: "yaml-lint",
            fingerprint,
            severity: "major",
            location: Location {
                path,
                lines: Lines { begin: line },
            },
        });
    }

    serde_json::to_string_pretty(&issues)
        .map(|s| escape_json(format!("{s}\n")))
        .map_err(|e| YamlError::Io(e.to_string()))
}

fn simple_fingerprint(path: &str, line: i64, message: &str) -> String {
    // Deterministic 64-bit FNV-1a hex fingerprint
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in format!("{path}:{line}:{message}").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn escape_github_property(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
        .replace(':', "%3A")
        .replace(',', "%2C")
}

fn escape_github_data(s: &str) -> String {
    s.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A")
}

fn collect_yaml_files(path: &Path) -> Result<Vec<PathBuf>, YamlError> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let mut out = Vec::new();
    walk_dir(path, &mut out, &mut HashSet::new(), 0)?;
    out.sort();
    Ok(out)
}

fn walk_dir(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    seen: &mut HashSet<PathBuf>,
    depth: usize,
) -> Result<(), YamlError> {
    if depth > 64 || !seen.insert(dir.canonicalize().map_err(|e| YamlError::Io(e.to_string()))?) {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|_| {
        YamlError::Io(format!(
            "File or directory \"{}\" is not readable.",
            dir.display()
        ))
    })?;
    let mut entries = entries
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| YamlError::Io(e.to_string()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let p = entry.path();
        if p.is_dir() {
            walk_dir(&p, out, seen, depth + 1)?;
        } else if p.is_file() && matches!(p.extension().and_then(|e| e.to_str()), Some("yml" | "yaml")) {
            out.push(p);
        }
    }
    Ok(())
}

fn escape_json(text: String) -> String {
    use std::fmt::Write;
    if text.is_ascii() {
        return text;
    }
    let mut result = String::with_capacity(text.len());
    for unit in text.encode_utf16() {
        if unit < 128 {
            result.push(unit as u8 as char);
        } else {
            let _ = write!(result, "\\u{unit:04x}");
        }
    }
    result
}
