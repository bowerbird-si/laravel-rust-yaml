# Cookbook

End-to-end recipes for common YAML parsing, dumping, custom tag, constant allowlist, and schema linting workflows.

## 1. Parse untrusted YAML with strict security limits

**Goal:** Reject deeply nested payloads, oversized inputs, and alias expansion bombs before they allocate memory.

**Setup:** Depends on `laravel-rust-yaml` (or `laravel-rust-yaml-core`).

```rust
use laravel_rust_yaml::{ParseErrorKind, ParseFlags, Parser, ParserLimits};

fn parse_untrusted(input: &str) -> Result<laravel_rust_yaml::YamlValue, laravel_rust_yaml::ParseError> {
    let limits = ParserLimits::new()
        .with_max_input_bytes(64 * 1024)
        .with_max_nesting_level(16)
        .with_max_aliases_for_collections(16)
        .with_max_aliased_nodes(1_024)
        .with_max_nodes(2_048);

    let parser = Parser::with_limits(limits)?;
    parser.parse(input, ParseFlags::EXCEPTION_ON_ALIAS)
}

let err = parse_untrusted("a: &x [1, 2]\nb: *x\n").expect_err("aliases blocked");
assert_eq!(err.kind(), ParseErrorKind::AliasesDisabled);
```

**How it works and pitfalls:** `ParserLimits::validate` rejects `max_nesting_level == 0`, and `max_nested_bytes` or `max_aliased_bytes` set to `0`. Passing `ParseFlags::EXCEPTION_ON_ALIAS` disables all alias resolution when your schema does not need anchors and aliases.

## 2. Dump human-readable config with literal blocks and compact sequences

**Goal:** Format multi-line scripts as YAML literal blocks (`|-`) and keep sequence-of-mapping items compact.

**Setup:** Depends on `laravel-rust-yaml`.

```rust
use laravel_rust_yaml::{DumpFlags, Yaml, YamlMapping, YamlValue};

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
```

**How it works and pitfalls:** Strings containing `\r`, control bytes, or YAML 1.1 line separators (`U+0085`, `U+2028`, `U+2029`) cannot be represented safely in a literal block and fall back automatically to double-quoted escaping.

## 3. Parse custom tags and ISO-8601 timestamps

**Goal:** Preserve `!tag` annotations and timezone offsets when loading workflow or deployment manifests.

**Setup:** Depends on `laravel-rust-yaml`.

```rust
use laravel_rust_yaml::{ParseFlags, Yaml};

let doc = "\
scheduled_at: 2026-12-15T10:20:30+02:00
handler: !job
  queue: mail
  retries: 3
";

let parsed = Yaml::parse(doc, ParseFlags::DATETIME | ParseFlags::CUSTOM_TAGS)?;
let root = parsed.as_mapping().ok_or("expected mapping")?;

let dt = root
    .get_str("scheduled_at")
    .and_then(|v| v.as_datetime())
    .ok_or("expected datetime")?;
assert_eq!(dt.to_iso8601(), "2026-12-15T10:20:30+02:00");
assert_eq!(dt.offset_seconds(), 7200);

let job = root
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
```

**How it works and pitfalls:** Without `ParseFlags::DATETIME`, timestamps parse as integer (or fractional float) UTC Unix timestamps. Without `ParseFlags::CUSTOM_TAGS`, any custom `!tag` returns `ParseErrorKind::CustomTagsDisabled`.

## 4. Resolve allowlisted `!php/const` and `!php/enum` values in Laravel

**Goal:** Support legacy Symfony/Laravel YAML files that reference named constants or enum values without exposing process globals.

**Setup:** Depends on `laravel-rust-yaml`.

```rust
use laravel_rust_yaml::{ConstantResolver, ParseFlags, YamlConfig, YamlService, YamlValue};

let mut constants = ConstantResolver::new();
constants.define_constant("APP_TIMEOUT", YamlValue::Int(30));
constants.define_backed_enum_case(
    "LogLevel",
    "Info",
    YamlValue::from("LogLevel::Info"),
    YamlValue::from("info"),
);

let service = YamlService::new(YamlConfig::default())?.with_constants(constants);
let parsed = service.parse_with_flags(
    "timeout: !php/const APP_TIMEOUT\nlevel: !php/enum LogLevel::Info->value\n",
    ParseFlags::CONSTANT,
)?;

let map = parsed.as_mapping().ok_or("expected map")?;
assert_eq!(map.get_str("timeout").and_then(YamlValue::as_i64), Some(30));
assert_eq!(map.get_str("level").and_then(YamlValue::as_str), Some("info"));
```

**How it works and pitfalls:** Any constant or enum name not explicitly registered in `ConstantResolver` returns `ParseErrorKind::InvalidType`.

## 5. Validate a config directory against a local JSON Schema in CI

**Goal:** Lint every `*.yml` and `*.yaml` file in a folder against a local JSON Schema and emit GitHub Actions annotations.

**Setup:** Depends on `laravel-rust-yaml`.

```rust
use std::fs;
use laravel_rust_yaml::{LintFormat, LintOptions, Linter};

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
```

**How it works and pitfalls:** `Linter::lint_paths` ignores non-YAML files (such as `.json` schema files in the same directory) and sorts discovered files deterministically.
