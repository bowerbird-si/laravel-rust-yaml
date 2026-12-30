//! Integration tests for security bounds, file parsing, ConstantResolver, SchemaValidator,
//! Linter, and Opaque/dump edge cases.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::time::Instant;

use laravel_rust_yaml_core::{
    ConstantResolver, DumpError, DumpFlags, FileUri, LintFormat, LintOptions, Linter, ParseErrorKind,
    ParseFlags, Parser, ParserLimits, SchemaError, SchemaValidator, Yaml, YamlMapping, YamlValue,
    locate_line,
};
use tempfile::TempDir;

/// A document nested `levels` deep under mappings, whose innermost value is `inner`.
fn deeply_nested(levels: usize, inner: &str) -> String {
    let mut doc = String::new();
    for level in 0..levels {
        for _ in 0..level {
            doc.push(' ');
        }
        doc.push_str("k:\n");
    }
    for _ in 0..levels {
        doc.push(' ');
    }
    doc.push_str("- ");
    doc.push_str(inner);
    doc.push('\n');
    doc
}

/// A block-style list nested `levels` deep, whose innermost item is `inner`.
fn nested_block_list(levels: usize, inner: &str) -> String {
    let mut yaml = String::new();
    for _ in 0..levels.saturating_sub(1) {
        for _ in 0..yaml.lines().count() * 2 {
            yaml.push(' ');
        }
        yaml.push_str("-\n");
    }
    for _ in 0..(levels - 1) * 2 {
        yaml.push(' ');
    }
    yaml.push_str("- ");
    yaml.push_str(inner);
    yaml.push('\n');
    yaml
}

/// A schema whose `items` nest `levels` deep and end in `leaf`.
fn nested_items_schema(levels: usize, leaf: &str) -> String {
    let mut schema = String::new();
    for _ in 0..levels {
        schema.push_str("{\"type\":\"array\",\"items\":");
    }
    schema.push_str(leaf);
    for _ in 0..levels {
        schema.push('}');
    }
    schema
}

/// Runs `f` on a thread with a large stack. A debug build needs about 30 KiB of stack per level of
/// nested YAML, and test threads have 2 MiB.
fn on_large_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(f)
        .expect("spawn a thread with a large stack")
        .join()
        .expect("the thread must not panic")
}

/// Writes a schema file and returns its path.
fn schema_path(dir: &TempDir, name: &str, content: &str) -> String {
    let path = dir.path().join(name);
    fs::write(&path, content).expect("write schema");
    path.to_str().expect("utf-8 path").to_owned()
}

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

    // As in PHP, which checks is_file(): a directory is not a file.
    let err = Yaml::parse_file(dir.path(), ParseFlags::NONE).expect_err("a directory must error");
    assert_eq!(err.kind(), ParseErrorKind::Io);
    assert_eq!(
        err.to_string(),
        format!("File \"{}\" does not exist.", dir.path().display())
    );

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

#[test]
fn php_tags_after_a_split_character_report_a_missing_value() {
    // PHP reads the text after these tags at a byte offset; a character split by that offset is not text.
    for (input, flags, tag) in [
        ("{!php/consté: 1}", ParseFlags::CONSTANT, "!php/const"),
        ("{!php/enumée: 1}", ParseFlags::CONSTANT, "!php/enum"),
        ("{!php/objecté: 1}", ParseFlags::OBJECT, "!php/object"),
    ] {
        let err = Yaml::parse(input, flags).expect_err("a character split by the tag offset");
        assert_eq!(err.kind(), ParseErrorKind::Syntax, "{input}");
        assert_eq!(
            err.raw_message(),
            format!("Missing value for tag \"{tag}\"."),
            "{input}"
        );
    }

    // PHP's own shortest inputs keep their errors.
    let err = Yaml::parse("!php/enum x", ParseFlags::CONSTANT).expect_err("short enum value");
    assert_eq!(err.raw_message(), "Missing value for tag \"!php/enum\".");
    let err = Yaml::parse("{!php/const X: 1}", ParseFlags::CONSTANT).expect_err("unknown constant");
    assert_eq!(err.raw_message(), "The constant \"X\" is not defined.");
}

#[test]
fn file_uri_compares_its_prefix_without_slicing_inside_a_character() {
    assert_eq!(FileUri::to_path("fil€:schema.json"), None);
    assert_eq!(FileUri::to_path("fié:/schema.json"), None);
    assert_eq!(
        FileUri::to_path("FILE:///tmp/a.json").as_deref(),
        Some("/tmp/a.json")
    );
}

#[test]
fn nested_blocks_and_alias_copies_are_bounded_in_bytes() {
    on_large_stack(nested_blocks_and_alias_copies_are_bounded_in_bytes_on_a_large_stack);
}

fn nested_blocks_and_alias_copies_are_bounded_in_bytes_on_a_large_stack() {
    // Nested blocks: each costs its bytes plus 64 per line it is split into.
    // "b: 1\n" is 6 bytes and 2 lines: 134.
    let parser = Parser::with_limits(ParserLimits::new().with_max_nested_bytes(134)).expect("valid limits");
    let parsed = parser
        .parse("a:\n  b: 1\n", ParseFlags::NONE)
        .expect("one small block");
    assert_eq!(parsed.as_mapping().expect("mapping").len(), 1);
    let err = parser
        .parse("a:\n  b:\n    c: 1\n", ParseFlags::NONE)
        .expect_err("204 for the outer block, then 133 more");
    assert_eq!(err.kind(), ParseErrorKind::MaxNestedBytesExceeded);
    for zeroed in [
        ParserLimits::new().with_max_nested_bytes(0),
        ParserLimits::new().with_max_aliased_bytes(0),
    ] {
        assert_eq!(
            zeroed.validate().expect_err("zero budget").kind(),
            ParseErrorKind::InvalidArgument
        );
    }

    // The defaults take a document with a 100 KiB scalar nested 127 levels deep...
    let doc = deeply_nested(127, &format!("\"{}\"", "x".repeat(100 * 1024)));
    Yaml::parse(&doc, ParseFlags::NONE).expect("12 MiB of nested blocks fit the default budget");

    // ...and stop one whose nested blocks add up past the budget, after a few levels.
    let parser = Parser::with_limits(ParserLimits::new().with_max_nested_bytes(16 * 1024 * 1024))
        .expect("valid limits");
    let doc = deeply_nested(127, &format!("\"{}\"", "x".repeat(4 * 1024 * 1024)));
    let err = parser
        .parse(&doc, ParseFlags::NONE)
        .expect_err("4 MiB nested 127 times");
    assert_eq!(err.kind(), ParseErrorKind::MaxNestedBytesExceeded);

    // Aliases: every copy is charged, of a collection or of a scalar.
    let scalar = "x".repeat(70_000);
    let parser =
        Parser::with_limits(ParserLimits::new().with_max_aliased_bytes(100_000)).expect("valid limits");
    parser
        .parse(&format!("a: &x [\"{scalar}\"]\nb: *x\n"), ParseFlags::NONE)
        .expect("one copy of a 70 KB collection fits");
    let err = parser
        .parse(&format!("a: &x [\"{scalar}\"]\nb: *x\nc: *x\n"), ParseFlags::NONE)
        .expect_err("two copies of a 70 KB collection");
    assert_eq!(err.kind(), ParseErrorKind::MaxAliasedBytesExceeded);
    parser
        .parse(&format!("a: &x \"{scalar}\"\nb: *x\n"), ParseFlags::NONE)
        .expect("one copy of a 70 KB scalar fits");
    let err = parser
        .parse(&format!("a: &x \"{scalar}\"\nb: *x\nc: *x\n"), ParseFlags::NONE)
        .expect_err("two copies of a 70 KB scalar");
    assert_eq!(err.kind(), ParseErrorKind::MaxAliasedBytesExceeded);
}

#[test]
fn schema_validator_reports_deep_violations_and_fails_closed_past_its_limits() {
    on_large_stack(schema_validator_limits_on_a_large_stack);
}

fn schema_validator_limits_on_a_large_stack() {
    let dir = TempDir::new().expect("tempdir");
    let validator = SchemaValidator::new();

    // Deeper than the former cut-off at 64: the violation is reported.
    let schema = schema_path(
        &dir,
        "items.json",
        &nested_items_schema(70, "{\"type\":\"integer\",\"minimum\":5}"),
    );
    let yaml = nested_block_list(70, "1");
    let data = Yaml::parse(&yaml, ParseFlags::NONE).expect("parse 70 levels");
    let violations = validator.validate(&data, &schema, Some(&yaml)).expect("validate");
    assert_eq!(violations.len(), 1);
    assert!(
        violations[0]
            .message
            .ends_with("Number must be greater than or equal to 5"),
        "{}",
        violations[0].message
    );
    assert_eq!(violations[0].line, 70);

    // A `$ref` chain is followed when it is long...
    let data = Yaml::parse("a: 1", ParseFlags::NONE).expect("parse");
    let chain = |hops: usize| {
        let mut chain = String::from("{\"$defs\": {\"n0\": {\"type\": \"integer\"}");
        for index in 1..=hops {
            chain.push_str(&format!(
                ", \"n{index}\": {{\"$ref\": \"#/$defs/n{}\"}}",
                index - 1
            ));
        }
        chain.push_str(&format!("}}, \"$ref\": \"#/$defs/n{hops}\"}}"));
        chain
    };
    let schema = schema_path(&dir, "chain-100.json", &chain(100));
    let violations = validator.validate(&data, &schema, None).expect("validate");
    assert_eq!(violations.len(), 1);

    // ...and one past the depth limit makes the document invalid instead of valid.
    let schema = schema_path(&dir, "chain-600.json", &chain(600));
    let err = validator.validate(&data, &schema, None).expect_err("too deep");
    assert!(matches!(err, SchemaError::InvalidSchema { .. }));
    assert!(
        err.to_string()
            .contains("Maximum schema validation depth of 128 exceeded."),
        "{err}"
    );

    // A schema that doubles its checks at each level stops at the budget.
    let mut doubling = String::from("{\"$defs\": {\"n0\": {\"type\": \"string\"}");
    for index in 1..=24 {
        doubling.push_str(&format!(
            ", \"n{index}\": {{\"anyOf\": [{{\"$ref\": \"#/$defs/n{}\"}}, {{\"$ref\": \"#/$defs/n{}\"}}]}}",
            index - 1,
            index - 1
        ));
    }
    doubling.push_str("}, \"$ref\": \"#/$defs/n24\"}");
    let schema = schema_path(&dir, "doubling.json", &doubling);
    let start = Instant::now();
    let err = validator
        .validate(&data, &schema, None)
        .expect_err("budget spent");
    assert!(matches!(err, SchemaError::InvalidSchema { .. }));
    assert!(
        err.to_string()
            .contains("Maximum number of schema checks (1000000) exceeded."),
        "{err}"
    );
    assert!(start.elapsed().as_secs_f64() < 30.0);

    // At most 100 violations are reported, as in PHP.
    let schema = schema_path(
        &dir,
        "list.json",
        "{\"type\":\"array\",\"items\":{\"type\":\"integer\"}}",
    );
    let yaml = "- text\n".repeat(500);
    let data = Yaml::parse(&yaml, ParseFlags::OBJECT_FOR_MAP).expect("parse");
    let violations = validator.validate(&data, &schema, Some(&yaml)).expect("validate");
    assert_eq!(violations.len(), 100);
    assert_eq!(violations[0].line, 1);
    assert_eq!(violations[99].line, 100);
}

#[test]
fn schema_validator_reads_each_referenced_document_once() {
    let dir = TempDir::new().expect("tempdir");
    // 3 MiB of definitions next to the rule every list item is checked against.
    let mut definitions = String::from("{\"padding\": [");
    for index in 0..40_000 {
        if index > 0 {
            definitions.push(',');
        }
        definitions.push_str(&format!(
            "\"padding-value-{index}-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\""
        ));
    }
    definitions.push_str("], \"rule\": {\"type\": \"integer\"}}");
    schema_path(&dir, "defs.json", &definitions);
    let schema = schema_path(
        &dir,
        "main.json",
        "{\"type\":\"object\",\"properties\":{\"items\":{\"type\":\"array\",\"items\":{\"$ref\":\"defs.json#/rule\"}}}}",
    );
    let yaml = "items:\n".to_owned() + &"  - 1\n".repeat(5_000);
    let data = Yaml::parse(&yaml, ParseFlags::OBJECT_FOR_MAP).expect("parse");

    let start = Instant::now();
    let violations = SchemaValidator::new()
        .validate(&data, &schema, Some(&yaml))
        .expect("validate");
    assert!(violations.is_empty());
    // Parsing the definitions again for every item took minutes.
    assert!(start.elapsed().as_secs_f64() < 30.0, "{:.1?}", start.elapsed());
}

#[test]
fn linter_reads_no_more_than_its_input_limit() {
    let dir = TempDir::new().expect("tempdir");
    fs::write(dir.path().join("big.yaml"), format!("a: {}", "x".repeat(200))).expect("write");
    fs::write(dir.path().join("bytes.yaml"), [0xff, 0xfe, b'\n']).expect("write");
    fs::write(dir.path().join("fine.yaml"), "ok: true\n").expect("write");

    let mut options = LintOptions::default();
    options.limits = ParserLimits::new().with_max_input_bytes(64);
    let linter = Linter::new(options);
    let report = linter.lint_paths(&[dir.path()]).expect("lint");
    let linted = |name: &str| {
        report
            .files
            .iter()
            .find(|info| info.file.as_deref().is_some_and(|file| file.ends_with(name)))
            .expect(name)
    };

    // A file past the limit is reported, not loaded; the run goes on.
    assert!(!linted("big.yaml").valid);
    assert_eq!(
        linted("big.yaml").message.as_deref(),
        Some("YAML input size exceeds maximum allowed limit of 64 bytes.")
    );
    assert_eq!(linted("big.yaml").line, Some(-1));

    // A file that is not UTF-8 is reported as invalid, as in PHP, instead of ending the run.
    assert!(!linted("bytes.yaml").valid);
    assert_eq!(
        linted("bytes.yaml").message.as_deref(),
        Some("The YAML value does not appear to be valid UTF-8.")
    );
    assert!(linted("fine.yaml").valid);

    // A stream stops at the limit too.
    let result = linter
        .lint_reader(std::io::Cursor::new("y".repeat(65)), None)
        .expect("lint a stream");
    assert!(!result.valid);
    assert_eq!(
        result.message.as_deref(),
        Some("YAML input size exceeds maximum allowed limit of 64 bytes.")
    );
    let result = linter
        .lint_reader(std::io::Cursor::new("ok: true\n".to_owned()), None)
        .expect("lint a stream");
    assert!(result.valid);
}

#[test]
fn schema_rules() {
    let dir = TempDir::new().unwrap();
    let mut options = LintOptions::default();
    let path = dir.path().join("rule.json");
    options.schema = Some(path.to_string_lossy().into_owned());
    let linter = Linter::new(options);
    for (input, rule, message) in [
        ("abc", r##"{"pattern":"^a"}"##, ""),
        (
            "abc",
            r##"{"pattern":"^b"}"##,
            "The string should match pattern: ^b",
        ),
        (
            "abc",
            r##"{"pattern":"["}"##,
            "Invalid or unsupported schema pattern",
        ),
        (
            "a: 1",
            r##"{"patternProperties":{"^a":{"type":"string"}},"additionalProperties":false}"##,
            "a: The data (integer) must match the type: string",
        ),
        (
            "a: test",
            r##"{"patternProperties":{"^a":{"type":"string"}},"additionalProperties":false}"##,
            "",
        ),
        (
            "[a, 2]",
            r##"{"contains":{"type":"integer"},"minContains":2}"##,
            "At least 2 array items must match schema",
        ),
        ("3", r##"{"multipleOf":2}"##, "Number must be a multiple of 2"),
        ("0.3", r##"{"multipleOf":0.1}"##, ""),
        (
            "1",
            r##"{"type":12}"##,
            "type can only be a string or an array of string",
        ),
        ("1", r##"{"type":"bad"}"##, "type contains invalid json type: bad"),
        (
            "1",
            r##"{"multipleOf":0}"##,
            "multipleOf must be greater than zero",
        ),
        (
            "a: 1",
            r##"{"propertyNames":{"minLength":2}}"##,
            "Minimum string length is 2, found 1",
        ),
        (
            "a: 1",
            r##"{"dependentRequired":{"a":["b","c"]}}"##,
            "'b' property is required by 'a' property",
        ),
        (
            "a: 1",
            r##"{"dependentSchemas":{"a":{"required":["b"]}}}"##,
            "The required properties (b) are missing",
        ),
        (
            "2",
            r##"{"if":{"type":"integer"},"then":{"minimum":3}}"##,
            "Number must be greater than or equal to 3",
        ),
        (
            "abc",
            r##"{"if":{"type":"integer"},"else":{"minLength":4}}"##,
            "Minimum string length is 4",
        ),
        (
            "[1,2]",
            r##"{"contains":{"type":"string"}}"##,
            "The data (integer) must match the type: string",
        ),
        ("[a,2]", r##"{"contains":{"type":"integer"}}"##, ""),
        (
            "[1,2]",
            r##"{"contains":{"type":"integer"},"maxContains":1}"##,
            "At most 1 array items must match schema",
        ),
        (
            "[1,2]",
            r##"{"prefixItems":[{"type":"integer"}],"items":false}"##,
            "Array must be empty",
        ),
        (
            "[1,a]",
            r##"{"prefixItems":[{"type":"integer"}],"items":{"type":"string"}}"##,
            "",
        ),
        ("a: 1", r##"{"$ref":"#"}"##, ""),
    ] {
        fs::write(&path, rule).unwrap();
        let result = linter.lint_str(input, Some("test.yaml")).unwrap();
        assert_eq!(result.valid, message.is_empty(), "{input} {rule}: {result:?}");
        assert!(
            result.message.as_deref().unwrap_or("").contains(message),
            "{rule}: {result:?}"
        );
    }
}

#[test]
fn lint_details() {
    use laravel_rust_yaml_core::{FileHeaderSchemaResolver, LintReport};
    assert_eq!(locate_line("\u{a0}name: a", "/name"), 0);
    assert_eq!(locate_line("\u{b}name: a", "/name"), 1);
    assert_eq!(locate_line("\"a.b\": a", "/a.b"), 1);
    assert_eq!(
        FileHeaderSchemaResolver::new().resolve("#yaml-language-server:$schema=x", None),
        None
    );
    let dir = TempDir::new().unwrap();
    let mut options = LintOptions::default();
    options.display_correct_files = true;
    options.schema = Some(schema_path(&dir, "rule.json", "{}"));
    let linter = Linter::new(options);
    for input in ["a: [", "2026-06-15: a\n\"2026-06-15\": b\n"] {
        let file = linter.lint_str(input, Some("é🌿\u{2028}")).unwrap();
        assert!(!file.valid && file.schema.is_none(), "{file:?}");
        let report = LintReport { files: vec![file] };
        let json = linter.format_report(&report, LintFormat::Json).unwrap();
        assert!(json.contains(r"\u00e9\ud83c\udf3f\u2028") && !json.contains("\"schema\""));
        let text = linter.format_report(&report, LintFormat::Txt).unwrap();
        assert!(
            !text.contains("(no schema)") && !text.contains("validated against"),
            "{text}"
        );
    }
}

#[test]
fn collection_node_accounting() {
    let parser = Parser::with_limits(ParserLimits::new().with_max_nodes(2)).unwrap();
    for input in [
        "- a\n- b\n- c\n- [",
        "a: a\nb: b\nc: c\nd: [",
        "[1,2,3, *unknown]",
        "{a: 1, b: 2, c: 3, d: *unknown}",
    ] {
        assert_eq!(
            parser.parse(input, ParseFlags::NONE).unwrap_err().kind(),
            ParseErrorKind::MaxNodesExceeded,
            "{input}"
        );
    }
}

#[test]
fn parser_and_value_boundaries() {
    let mut options = LintOptions::default();
    options.limits.max_input_bytes = usize::MAX;
    assert!(
        !Linter::new(options)
            .lint_reader("a: [".as_bytes(), None)
            .unwrap()
            .valid
    );
    use laravel_rust_yaml_core::{Dumper, YamlDateTime};
    let date = YamlDateTime::from_parts(i32::MAX, 12, 31, 0, 0, 0, 0, 0).unwrap();
    assert_eq!(date.year(), i32::MAX);
    assert!(YamlDateTime::from_parts(i32::MAX, 12, 32, 0, 0, 0, 0, 0).is_err());
    let value = Yaml::parse("[1]", ParseFlags::NONE).unwrap();
    assert_eq!(
        Dumper::default()
            .dump(&value, i32::MIN, 0, DumpFlags::NONE)
            .unwrap(),
        "[1]"
    );
    let mut map = YamlMapping::new();
    map.insert(1_i64, YamlValue::Null);
    map.insert("1", value.clone());
    assert_eq!(map.get_str("1"), Some(&value));
    assert_eq!(map.get_int(1), Some(&YamlValue::Null));
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            Yaml::parse(&deeply_nested(127, "a"), ParseFlags::NONE).unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[cfg(unix)]
#[test]
fn lint_directory_aliases_once() {
    let dir = TempDir::new().unwrap();
    let folder = dir.path().join("first");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("file.yml"), "a: test").unwrap();
    std::os::unix::fs::symlink(&folder, dir.path().join("second")).unwrap();
    let report = Linter::default().lint_paths(&[dir.path()]).unwrap();
    assert_eq!(report.files.len(), 1);
    assert!(report.files[0].file.as_ref().unwrap().ends_with("first/file.yml"));
}
