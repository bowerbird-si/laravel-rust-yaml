//! Integration tests for the Laravel adapter: YamlConfig, YamlService, YamlServiceProvider,
//! and YamlLintCommand.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;

use laravel::Application;
use laravel::config::Env;
use laravel_rust_yaml::{
    ConstantResolver, DumpFlags, ParseFlags, YamlConfig, YamlLintCommand, YamlService, YamlServiceProvider,
    YamlValue,
};
use tempfile::TempDir;

#[test]
fn config_defaults_and_validation() {
    let config = YamlConfig::default();
    assert_eq!(config.max_nesting_level, 128);
    assert_eq!(config.max_aliases_for_collections, 128);
    assert_eq!(config.default_indent, 4);
    assert_eq!(config.default_inline, 2);
    assert!(!config.parse_custom_tags);
    assert!(!config.parse_datetime);
    assert!(!config.parse_object_for_map);
    assert!(!config.parse_exception_on_alias);
    config.validate().expect("default config must be valid");

    let mut bad_nesting = YamlConfig::default();
    bad_nesting.max_nesting_level = 0;
    assert!(bad_nesting.validate().is_err());

    let mut bad_indent = YamlConfig::default();
    bad_indent.default_indent = 0;
    assert!(bad_indent.validate().is_err());
}

#[tokio::test]
async fn service_provider_boots_and_resolves_yaml_service() {
    let app = Application::configure()
        .replace_env(Env::default())
        .with_envs([
            ("YAML_MAX_NESTING_LEVEL", "64"),
            ("YAML_DUMP_INDENT", "2"),
            ("YAML_PARSE_CUSTOM_TAGS", "true"),
        ])
        .with_providers(|providers| {
            providers.add(YamlServiceProvider::new());
        })
        .create();

    let service = app.resolve::<YamlService>().await;
    let second = app.resolve::<YamlService>().await;
    assert!(std::ptr::eq(&*service, &*second));
    assert_eq!(service.config().max_nesting_level, 64);
    assert_eq!(service.config().default_indent, 2);
    assert!(service.config().parse_custom_tags);

    let parsed = service
        .parse("name: example\ncount: 3\n")
        .expect("parse via service");
    let dumped = service.dump(&parsed).expect("dump via service");
    assert_eq!(dumped, "name: example\ncount: 3\n");
}

#[test]
fn yaml_service_supports_custom_constants_and_file_parsing() {
    let mut constants = ConstantResolver::new();
    constants.define_constant("APP_MODE", YamlValue::String("testing".to_owned()));

    let service = YamlService::new(YamlConfig::default())
        .expect("service")
        .with_constants(constants);

    let dir = TempDir::new().expect("tempdir");
    let file = dir.path().join("settings.yaml");
    fs::write(&file, "mode: !php/const APP_MODE\n").expect("write");

    let parsed = service
        .parse_file_with_flags(&file, ParseFlags::CONSTANT)
        .expect("parse file with constant");
    assert_eq!(
        parsed
            .as_mapping()
            .and_then(|m| m.get_str("mode"))
            .and_then(YamlValue::as_str),
        Some("testing")
    );

    let inline = service
        .dump_with_options(&parsed, 0, 2, DumpFlags::NONE)
        .expect("inline dump");
    assert_eq!(inline, "{ mode: testing }");
}

#[test]
fn yaml_lint_command_handles_stdin_files_formats_and_schemas() {
    let service = YamlService::new(YamlConfig::default()).expect("service");

    // Stdin valid
    let cmd_stdin_ok = YamlLintCommand {
        filenames: vec!["-".to_owned()],
        format: Some("txt".to_owned()),
        exclude: vec![],
        parse_tags: false,
        check_schema: false,
        no_check_schema: true,
        schema: None,
    };
    let (code, out) = cmd_stdin_ok
        .run_with_stdin(&service, Some("a: 1\n"), true)
        .expect("stdin ok");
    assert_eq!(code, 0);
    assert!(out.contains("All 1 YAML files contain valid syntax."));

    // Stdin invalid JSON format
    let cmd_stdin_bad = YamlLintCommand {
        filenames: vec!["-".to_owned()],
        format: Some("json".to_owned()),
        exclude: vec![],
        parse_tags: false,
        check_schema: false,
        no_check_schema: true,
        schema: None,
    };
    let (code, out) = cmd_stdin_bad
        .run_with_stdin(&service, Some("a: 1\na: 2\n"), false)
        .expect("stdin err");
    assert_eq!(code, 1);
    let parsed_json: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    assert_eq!(parsed_json[0]["valid"], false);
    assert_eq!(parsed_json[0]["line"], 2);

    // Schema validation on file
    let dir = TempDir::new().expect("tempdir");
    let schema = dir.path().join("schema.json");
    fs::write(
        &schema,
        r#"{"type": "object", "required": ["host"], "properties": {"host": {"type": "string"}}}"#,
    )
    .expect("write schema");
    let yaml_file = dir.path().join("app.yaml");
    fs::write(&yaml_file, "host: 12345\n").expect("write yaml");

    let cmd_schema = YamlLintCommand {
        filenames: vec![yaml_file.to_string_lossy().into_owned()],
        format: Some("github".to_owned()),
        exclude: vec![],
        parse_tags: false,
        check_schema: true,
        no_check_schema: false,
        schema: Some(schema.to_string_lossy().into_owned()),
    };
    let (code, out) = cmd_schema.run_with_stdin(&service, None, false).expect("schema");
    assert_eq!(code, 1);
    assert!(out.contains("::error file="));

    // Conflicting --schema and --no-check-schema rejected
    let cmd_conflict = YamlLintCommand {
        filenames: vec![yaml_file.to_string_lossy().into_owned()],
        format: Some("txt".to_owned()),
        exclude: vec![],
        parse_tags: false,
        check_schema: false,
        no_check_schema: true,
        schema: Some(schema.to_string_lossy().into_owned()),
    };
    assert!(cmd_conflict.run_with_stdin(&service, None, false).is_err());
}

#[test]
fn schema_flag_order() {
    use laravel::console::clap::Parser;
    for (first, last, enabled) in [
        ("--check-schema", "--no-check-schema", false),
        ("--no-check-schema", "--check-schema", true),
    ] {
        let cmd = YamlLintCommand::try_parse_from(["yaml:lint", first, last]).unwrap();
        assert_eq!((cmd.check_schema, cmd.no_check_schema), (enabled, !enabled));
    }
}
