# Linting and schemas

Validate YAML syntax and local JSON Schema compliance from the `yaml:lint` console command or programmatically with `Linter`, `FileHeaderSchemaResolver`, and `SchemaValidator`.

## Console command (`yaml:lint`)

Register `YamlServiceProvider` to expose `yaml:lint`:

```shellscript
# Lint a single file
cargo run -- yaml:lint config/services.yaml

# Lint a directory recursively (*.yml and *.yaml), excluding one file
cargo run -- yaml:lint config --exclude config/legacy.yaml --format=json

# Lint YAML from standard input
cat config/services.yaml | cargo run -- yaml:lint -

# Allow custom !tag values
cargo run -- yaml:lint config --parse-tags

# Validate all files against one local JSON Schema
cargo run -- yaml:lint config --schema schemas/service.schema.json

# Check syntax only and skip schema validation
cargo run -- yaml:lint config --no-check-schema
```

### Output formats

Pass `--format` with one of four values:

- `txt`: human-readable summary (default outside GitHub Actions; pass `-v` to list valid files as well)
- `json`: pretty-printed JSON array with `file`, `valid`, `line`, `message`, and `schema`
- `github`: `txt` output plus GitHub Actions `::error file=...,line=...::...` annotations (auto-selected when `GITHUB_ACTIONS` is set)
- `gitlab`: GitLab Code Quality JSON array with `check_name: "yaml-lint"`, fingerprint, and line location

The command returns exit code `0` when all files are valid and `1` when any file has a syntax or schema error.

## Header schema declarations

Files can declare their JSON Schema in leading comments before the first YAML node, matching `yaml-language-server` syntax:

```yaml
# yaml-language-server: $schema=./schemas/app.schema.json
name: example
port: 8080
```

Short header syntax (`# $schema: ./schemas/app.schema.json`) is also recognized. Use `# $schema: none` to opt a file out of automatic schema validation unless `--schema` overrides it on the command line.

## Local-only schema validation

`SchemaValidator` reads local JSON Schema files and local `$ref` targets only:

- Relative schema paths resolve against the YAML file's directory.
- `file://` and `file://localhost/` URIs decode to local paths; `file:` URIs naming any other host are rejected.
- Remote `http://` and `https://` schemas are never fetched over the network. When `--check-schema` or `--schema` is explicitly passed, remote or missing schemas fail with `SchemaError::RemoteSchemaUnsupported` or `SchemaError::InvalidSchema`. In default opportunistic mode, unavailable schemas are skipped.
- Violations map JSON Pointer paths back to 1-based YAML line numbers via `locate_line`.

## Programmatic linting

Call `Linter` directly in tests or build tools without booting the console:

```rust
use laravel_rust_yaml::{LintFormat, LintOptions, Linter};

let mut options = LintOptions::default();
options.check_schema = false;
let linter = Linter::new(options);

let result = linter.lint_str("name: example\nport: 8080\n", Some("app.yaml"))?;
assert!(result.valid);
let output = linter.format_report(
    &laravel_rust_yaml::LintReport { files: vec![result] },
    LintFormat::Json,
)?;
assert!(output.contains("\"valid\": true"));
```
