//! Compiled tests verifying every code snippet in `docs/*.md` and `docs/home.toml`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;

use laravel::Application;
use laravel_rust_yaml::{
    ConstantResolver, DumpFlags, LintFormat, LintOptions, LintReport, Linter, ParseErrorKind, ParseFlags,
    Parser, ParserLimits, Yaml, YamlConfig, YamlMapping, YamlService, YamlServiceProvider, YamlValue,
};

#[test]
fn docs_getting_started_and_home_examples() -> Result<(), Box<dyn std::error::Error>> {
    let source = "\
service:
  host: app.example.test
  ports: [80, 443]
  tls: true
";
    let parsed = Yaml::parse(source, ParseFlags::NONE)?;
    let dumped = Yaml::dump(&parsed, 2, 2, DumpFlags::NONE)?;
    assert!(dumped.contains("host: app.example.test"));

    let _app = Application::configure()
        .with_providers(|providers| {
            providers.add(YamlServiceProvider::new());
        })
        .create();
    Ok(())
}

#[test]
fn docs_parsing_and_dumping_examples() -> Result<(), Box<dyn std::error::Error>> {
    let value = Yaml::parse("item: !service\n  name: mailer\n", ParseFlags::CUSTOM_TAGS)?;
    let item = value
        .as_mapping()
        .and_then(|m| m.get_str("item"))
        .and_then(|v| v.as_tagged())
        .ok_or("missing tagged item")?;
    assert_eq!(item.tag(), "service");

    let mut constants = ConstantResolver::new();
    constants.define_constant("APP_CHANNEL", YamlValue::String("stable".to_owned()));
    let parser = Parser::new().with_constants(constants);
    let parsed = parser.parse("channel: !php/const APP_CHANNEL\n", ParseFlags::CONSTANT)?;
    assert_eq!(
        parsed
            .as_mapping()
            .and_then(|m| m.get_str("channel"))
            .and_then(YamlValue::as_str),
        Some("stable")
    );
    Ok(())
}

#[test]
fn docs_linting_and_schemas_example() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = LintOptions::default();
    options.check_schema = false;
    let linter = Linter::new(options);

    let result = linter.lint_str("name: example\nport: 8080\n", Some("app.yaml"))?;
    assert!(result.valid);
    let output = linter.format_report(&LintReport { files: vec![result] }, LintFormat::Json)?;
    assert!(output.contains("\"valid\": true"));
    Ok(())
}

#[test]
fn docs_cookbook_recipes() -> Result<(), Box<dyn std::error::Error>> {
    // Recipe 1: strict limits
    let limits = ParserLimits::new()
        .with_max_input_bytes(64 * 1024)
        .with_max_nesting_level(16)
        .with_max_aliases_for_collections(16)
        .with_max_aliased_nodes(1_024)
        .with_max_nodes(2_048);
    let parser = Parser::with_limits(limits)?;
    let err = parser
        .parse("a: &x [1, 2]\nb: *x\n", ParseFlags::EXCEPTION_ON_ALIAS)
        .expect_err("aliases blocked");
    assert_eq!(err.kind(), ParseErrorKind::AliasesDisabled);

    // Recipe 2: literal blocks and compact mappings
    let mut step = YamlMapping::new();
    step.insert("name", YamlValue::from("deploy"));
    step.insert("run", YamlValue::from("echo start\necho done"));
    let mut root = YamlMapping::new();
    root.insert("steps", YamlValue::Sequence(vec![YamlValue::Mapping(step)]));
    let flags = DumpFlags::MULTI_LINE_LITERAL_BLOCK | DumpFlags::COMPACT_NESTED_MAPPING;
    let dumped = Yaml::dump(&YamlValue::Mapping(root), 4, 2, flags)?;
    assert_eq!(
        dumped,
        "steps:\n  - name: deploy\n    run: |-\n      echo start\n      echo done"
    );

    // Recipe 3: custom tags and ISO-8601 timestamps
    let doc = "\
scheduled_at: 2026-12-15T10:20:30+02:00
handler: !job
  queue: mail
  retries: 3
";
    let parsed = Yaml::parse(doc, ParseFlags::DATETIME | ParseFlags::CUSTOM_TAGS)?;
    let root_map = parsed.as_mapping().ok_or("expected mapping")?;
    let dt = root_map
        .get_str("scheduled_at")
        .and_then(|v| v.as_datetime())
        .ok_or("expected datetime")?;
    assert_eq!(dt.to_iso8601(), "2026-12-15T10:20:30+02:00");
    assert_eq!(dt.offset_seconds(), 7200);
    let job = root_map
        .get_str("handler")
        .and_then(|v| v.as_tagged())
        .ok_or("expected tagged handler")?;
    assert_eq!(job.tag(), "job");
    assert_eq!(
        job.value()
            .as_mapping()
            .and_then(|m| m.get_str("retries"))
            .and_then(|v| v.as_i64()),
        Some(3)
    );

    // Recipe 4: allowlisted constants and enums
    let mut constants = ConstantResolver::new();
    constants.define_constant("APP_TIMEOUT", YamlValue::Int(30));
    constants.define_backed_enum_case(
        "LogLevel",
        "Info",
        YamlValue::from("LogLevel::Info"),
        YamlValue::from("info"),
    );
    let service = YamlService::new(YamlConfig::default())?.with_constants(constants);
    let parsed_consts = service.parse_with_flags(
        "timeout: !php/const APP_TIMEOUT\nlevel: !php/enum LogLevel::Info->value\n",
        ParseFlags::CONSTANT,
    )?;
    let map = parsed_consts.as_mapping().ok_or("expected map")?;
    assert_eq!(map.get_str("timeout").and_then(YamlValue::as_i64), Some(30));
    assert_eq!(map.get_str("level").and_then(YamlValue::as_str), Some("info"));

    // Recipe 5: local JSON Schema linting in CI
    let dir = tempfile::TempDir::new()?;
    let schema = dir.path().join("service.schema.json");
    fs::write(
        &schema,
        r#"{"type": "object", "required": ["host", "port"], "properties": {"host": {"type": "string"}, "port": {"type": "integer"}}}"#,
    )?;
    let file = dir.path().join("service.yaml");
    fs::write(&file, "host: api.example.test\nport: not-a-number\n")?;

    let mut options = LintOptions::default();
    options.schema = Some(schema.to_string_lossy().into_owned());
    options.require_schema = true;

    let linter = Linter::new(options);
    let report = linter.lint_paths(&[dir.path()])?;
    assert_eq!(report.exit_code(), 1);
    let annotations = linter.format_report(&report, LintFormat::Github)?;
    assert!(annotations.contains("::error file="));
    assert!(annotations.contains("line=2"));

    Ok(())
}
