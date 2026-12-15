//! Integration tests for security bounds, file parsing, ConstantResolver, SchemaValidator,
//! Linter, and Opaque/dump edge cases.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;

use laravel_rust_yaml_core::{
    ConstantResolver, DumpError, DumpFlags, FileUri, LintFormat, LintOptions, Linter, ParseErrorKind,
    ParseFlags, Parser, ParserLimits, SchemaError, SchemaValidator, Yaml, YamlMapping, YamlValue,
    locate_line,
};
use tempfile::TempDir;

#[test]
fn parse_file_reads_valid_yaml_and_reports_missing_file() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("config.yaml");
    fs::write(&path, "app:\n  name: synthetic-app\n  port: 8080\n").expect("write");

    let val = Yaml::parse_file(&path, ParseFlags::NONE).expect("parse file");
    let app = val.as_mapping().expect("root map").get_str("app").expect("app");
    assert_eq!(
        app.as_mapping()
            .expect("app map")
            .get_str("name")
            .and_then(YamlValue::as_str),
        Some("synthetic-app")
    );

    let missing = dir.path().join("does-not-exist.yaml");
    let err = Yaml::parse_file(&missing, ParseFlags::NONE).expect_err("missing file must error");
    assert_eq!(err.kind(), ParseErrorKind::Io);
    assert!(err.to_string().contains("does not exist"));

    // Custom limits via parse_file_with_limits
    let nested = dir.path().join("nested.yaml");
    fs::write(&nested, "[[[[1]]]]\n").expect("write");
    let err = Yaml::parse_file_with_limits(&nested, ParseFlags::NONE, 2, 128).expect_err("exceeds nesting");
    assert_eq!(err.kind(), ParseErrorKind::MaxNestingExceeded);
    assert!(err.parsed_file().is_some());
}

#[test]
fn security_bounds_reject_oversized_input_and_node_bombs() {
    let tiny_limits = ParserLimits::new().with_max_input_bytes(16);
    let parser = Parser::with_limits(tiny_limits).expect("valid limits");
    let err = parser
        .parse("key: this-value-is-definitely-over-16-bytes", ParseFlags::NONE)
        .expect_err("must reject oversized input");
    assert_eq!(err.kind(), ParseErrorKind::MaxInputBytesExceeded);

    // Billion laughs capped by max_aliased_nodes even with generous max_aliases_for_collections
    let alias_limits = ParserLimits::new()
        .with_max_aliases_for_collections(128)
        .with_max_aliased_nodes(50);
    let alias_parser = Parser::with_limits(alias_limits).expect("valid limits");
    let bomb = "a: &a [1, 2, 3, 4]\nb: &b [*a, *a, *a, *a]\nc: &c [*b, *b, *b, *b]\n";
    let err = alias_parser
        .parse(bomb, ParseFlags::NONE)
        .expect_err("must reject alias expansion bomb");
    assert_eq!(err.kind(), ParseErrorKind::MaxAliasedNodesExceeded);

    // Total node count cap
    let node_limits = ParserLimits::new().with_max_nodes(5);
    let node_parser = Parser::with_limits(node_limits).expect("valid limits");
    let err = node_parser
        .parse("[1, 2, 3, 4, 5, 6]", ParseFlags::NONE)
        .expect_err("must reject excessive nodes");
    assert_eq!(err.kind(), ParseErrorKind::MaxNodesExceeded);
}

#[test]
fn php_constant_and_enum_resolver_uses_explicit_allowlist() {
    let mut resolver = ConstantResolver::new();
    resolver.define_constant("APP_ENV_TEST", YamlValue::String("testing".to_owned()));
    resolver.define_unit_enum_case("Status", "Active", YamlValue::String("Status::Active".to_owned()));
    resolver.define_backed_enum_case(
        "HttpCode",
        "Ok",
        YamlValue::String("HttpCode::Ok".to_owned()),
        YamlValue::Int(200),
    );

    let parser = Parser::new().with_constants(resolver);
    let parsed = parser
        .parse(
            "env: !php/const APP_ENV_TEST\nstatus: !php/enum Status::Active\ncode: !php/enum HttpCode::Ok->value\nall: !php/enum Status\n",
            ParseFlags::CONSTANT,
        )
        .expect("parse constants and enums");

    let map = parsed.as_mapping().expect("map");
    assert_eq!(map.get_str("env").and_then(YamlValue::as_str), Some("testing"));
    assert_eq!(
        map.get_str("status").and_then(YamlValue::as_str),
        Some("Status::Active")
    );
    assert_eq!(map.get_str("code").and_then(YamlValue::as_i64), Some(200));
    assert_eq!(
        map.get_str("all")
            .and_then(YamlValue::as_sequence)
            .map(<[YamlValue]>::len),
        Some(1)
    );

    // Unregistered enum fails cleanly
    let err = parser
        .parse("!php/enum Unknown::Case", ParseFlags::CONSTANT)
        .expect_err("unknown enum must fail");
    assert_eq!(err.kind(), ParseErrorKind::InvalidType);
}

#[test]
fn dump_opaque_and_invalid_type_flags_behave_consistently() {
    let opaque = YamlValue::Opaque("O:8:\"stdClass\":0:{}".to_owned());

    // Disabled without exception dumps null
    assert_eq!(
        Yaml::dump(&opaque, 2, 4, DumpFlags::NONE).expect("dump null"),
        "null"
    );

    // DUMP_OBJECT tags payload without PHP serialize()
    assert_eq!(
        Yaml::dump(&opaque, 2, 4, DumpFlags::OBJECT).expect("dump tagged opaque"),
        "!php/object 'O:8:\"stdClass\":0:{}'"
    );

    // DUMP_EXCEPTION_ON_INVALID_TYPE returns DumpError::UnsupportedType
    let err = Yaml::dump(&opaque, 2, 4, DumpFlags::EXCEPTION_ON_INVALID_TYPE)
        .expect_err("must error when invalid type exception enabled");
    assert!(matches!(err, DumpError::UnsupportedType(_)));

    // Object-marked map without DUMP_OBJECT_AS_MAP errors with EXCEPTION_ON_INVALID_TYPE
    let mut obj = YamlMapping::new_object();
    obj.insert("a", YamlValue::Int(1));
    let obj_val = YamlValue::Mapping(obj);
    let err = Yaml::dump(&obj_val, 2, 4, DumpFlags::EXCEPTION_ON_INVALID_TYPE)
        .expect_err("object map without DUMP_OBJECT_AS_MAP must error");
    assert!(matches!(err, DumpError::UnsupportedType(_)));
}

#[test]
fn schema_validator_validates_local_schemas_refs_and_blocks_remote() {
    let dir = TempDir::new().expect("tempdir");
    let version_schema = dir.path().join("version.json");
    fs::write(&version_schema, r#"{"type": "integer", "minimum": 1}"#).expect("write");

    let main_schema = dir.path().join("app.schema.json");
    fs::write(
        &main_schema,
        r#"{
            "type": "object",
            "required": ["name", "version"],
            "additionalProperties": false,
            "properties": {
                "name": {"type": "string", "minLength": 2},
                "version": {"$ref": "version.json"},
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "count": {"type": "integer"}
                        }
                    }
                }
            }
        }"#,
    )
    .expect("write");

    let validator = SchemaValidator::new();
    assert!(validator.is_supported());

    // Valid YAML
    let valid_yaml = "name: example\nversion: 8\nitems:\n  - count: 1\n  - count: 2\n";
    let parsed = Yaml::parse(valid_yaml, ParseFlags::OBJECT_FOR_MAP).expect("parse");
    let violations = validator
        .validate(&parsed, main_schema.to_str().expect("str"), Some(valid_yaml))
        .expect("validate");
    assert!(violations.is_empty());

    // Invalid YAML reports exact line numbers
    let invalid_yaml = "name: example\nversion: not-an-int\nitems:\n  - count: 1\n  - count: bad\n";
    let parsed_bad = Yaml::parse(invalid_yaml, ParseFlags::OBJECT_FOR_MAP).expect("parse");
    let violations = validator
        .validate(
            &parsed_bad,
            main_schema.to_str().expect("str"),
            Some(invalid_yaml),
        )
        .expect("validate");
    assert_eq!(violations.len(), 2);
    assert_eq!(violations[0].line, 2);
    assert_eq!(violations[1].line, 5);

    // Remote schema rejected
    let err = validator
        .validate(&parsed, "https://example.test/schema.json", None)
        .expect_err("remote schema must fail");
    assert!(matches!(err, SchemaError::RemoteSchemaUnsupported(_)));

    // Non-local $ref rejected
    let remote_ref_schema = dir.path().join("remote-ref.json");
    fs::write(
        &remote_ref_schema,
        r#"{"type": "object", "properties": {"version": {"$ref": "https://example.test/v.json"}}}"#,
    )
    .expect("write");
    let err = validator
        .validate(&parsed, remote_ref_schema.to_str().expect("str"), None)
        .expect_err("remote $ref must fail");
    assert!(matches!(err, SchemaError::UnresolvedReference { .. }));

    // FileUri round-trip and remote host rejection
    assert_eq!(FileUri::to_path("file://example.test/a.json"), None);
    assert_eq!(
        FileUri::to_path("file://localhost/tmp/a%20b.json").as_deref(),
        Some("/tmp/a b.json")
    );
    assert_eq!(locate_line(invalid_yaml, "/items/1/count"), 5);
}

#[test]
fn linter_checks_directories_excludes_tags_schemas_and_formats() {
    let dir = TempDir::new().expect("tempdir");
    let schema = dir.path().join("config.schema.json");
    fs::write(
        &schema,
        r#"{"type": "object", "properties": {"port": {"type": "integer"}}}"#,
    )
    .expect("write");

    let good = dir.path().join("good.yaml");
    fs::write(
        &good,
        "# yaml-language-server: $schema=config.schema.json\nport: 8080\n",
    )
    .expect("write");

    let bad = dir.path().join("bad.yml");
    fs::write(&bad, "a: 1\na: 2\n").expect("write");

    let tagged = dir.path().join("tagged.yaml");
    fs::write(&tagged, "service: !custom_ref mailer\n").expect("write");

    // Non-YAML file should be ignored by directory walk
    fs::write(dir.path().join("notes.txt"), ":::not yaml").expect("write");

    // Default lint excludes bad.yml and fails on tagged.yaml without --parse-tags
    let mut opts = LintOptions::default();
    opts.excludes = vec![bad.to_string_lossy().into_owned()];
    let linter = Linter::new(opts);
    let report = linter.lint_paths(&[dir.path()]).expect("lint dir");
    assert_eq!(report.files.len(), 2);
    assert_eq!(report.exit_code(), 1);

    let txt = linter.format_report(&report, LintFormat::Txt).expect("txt");
    assert!(txt.contains("Use the --parse-tags option"));

    let json = linter.format_report(&report, LintFormat::Json).expect("json");
    let parsed_json: serde_json::Value = serde_json::from_str(&json).expect("valid json");
    assert_eq!(parsed_json.as_array().map(Vec::len), Some(2));

    let github = linter.format_report(&report, LintFormat::Github).expect("github");
    assert!(github.contains("::error file="));

    let gitlab = linter.format_report(&report, LintFormat::Gitlab).expect("gitlab");
    let parsed_gl: serde_json::Value = serde_json::from_str(&gitlab).expect("valid gitlab json");
    assert_eq!(parsed_gl.as_array().map(Vec::len), Some(1));
    assert_eq!(parsed_gl[0]["check_name"], "yaml-lint");

    // With parse_tags enabled and bad.yml excluded, all files pass
    let mut ok_opts = LintOptions::default();
    ok_opts.parse_tags = true;
    ok_opts.display_correct_files = true;
    ok_opts.excludes = vec![bad.to_string_lossy().into_owned()];
    let ok_linter = Linter::new(ok_opts);
    let ok_report = ok_linter.lint_paths(&[dir.path()]).expect("lint ok");
    assert!(ok_report.is_valid());
    assert_eq!(ok_report.exit_code(), 0);
    let ok_txt = ok_linter
        .format_report(&ok_report, LintFormat::Txt)
        .expect("ok txt");
    assert!(ok_txt.contains("All 2 YAML files contain valid syntax and conform to the schema."));
}
