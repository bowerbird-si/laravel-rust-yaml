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
- `json`: pretty-printed JSON array with `file`, `valid`, `line`, `message`, and `schema`, the report PHP's `lint:yaml` prints
- `github`: `txt` output plus GitHub Actions `::error file=...,line=...,col=0::...` annotations (auto-selected when `GITHUB_ACTIONS` is set)
- `gitlab`: GitLab Code Quality JSON array with `check_name: "yaml-lint"`, fingerprint, and line location

The command returns exit code `0` when all files are valid and `1` when any file has a syntax or schema error. A file is read up to the parser's input limit plus one byte, and reported as invalid when it is larger. The text report keeps the wording of PHP's `lint:yaml` but is plain text, without the console's block layout, and a GitLab fingerprint is the port's own 64-bit hash.

A wrong option or an unreadable path ends the command with its message, as in PHP: for example `Please provide a filename or pipe file content to STDIN.` or `File or directory "missing.yaml" is not readable.`.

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
- Violations carry the messages of PHP's validator (`opis/json-schema`), in its order, and map JSON Pointer paths back to 1-based YAML line numbers via `locate_line`. At most 100 are reported for one file.
- A schema that cannot be loaded, a `$ref` that cannot be followed, a `$ref` chain deeper than 128 levels or a schema that needs more than a million checks makes the file invalid; the file is never reported as valid because a check could not be run.

These keywords are checked: `type`, `const`, `enum`, `minLength`, `maxLength`, `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `minItems`, `maxItems`, `uniqueItems`, `items`, `minProperties`, `maxProperties`, `required`, `properties`, `additionalProperties`, `pattern`, `patternProperties`, `propertyNames`, `multipleOf`, `contains`, `minContains`, `maxContains`, `prefixItems`, `dependentRequired`, `dependentSchemas`, `if`, `then`, `else`, `$ref`, `allOf`, `anyOf`, `oneOf`, `not`, and `true` and `false` as a schema. Any other keyword, such as `format` or `contentSchema`, is ignored: a file that breaks one of them passes, where PHP's `lint:yaml` fails it.

## Programmatic linting

Call `Linter` directly in tests or build tools without booting the console. `lint_arguments` takes what the command's arguments name, `-` being standard input:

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

let stdin = "name: example\nport: 8080\n";
let report = linter.lint_arguments(&["-".to_owned()], stdin.as_bytes())?;
assert!(report.is_valid());
assert!(linter.lint_arguments(&[], std::io::empty()).is_err());
```

## Checking the same files in both ports

When both schema switches appear, the last one wins. For example, `--check-schema --no-check-schema`
checks syntax only. A syntax error has no schema field, even when it occurs while reading dates as strings.
JSON reports escape non-ASCII characters, including both halves of a UTF-16 surrogate pair.

Use portable regular expressions for `pattern` and `patternProperties`. Go uses `regexp` and Rust
uses `regex`. Unicode character classes can differ. Neither accepts lookaround or backreferences.
Each validation accepts up to 64 distinct expressions of at most 512 bytes each. Go limits a compiled
expression to 4,096 instructions and Rust limits it to 256 KiB. Unsupported expressions fail validation.

The validator rejects malformed `type` and `multipleOf` values. It does not validate the whole
schema against a meta-schema. Use `prefixItems` for tuple entries and `items` for the remaining
entries. The legacy `additionalItems` keyword is ignored. For `format`, `contentEncoding`,
`contentMediaType`, `contentSchema`, `unevaluatedItems` or `unevaluatedProperties`, run a separate
validator that supports the schema's dialect. A directory reached twice in one walk is listed once.
