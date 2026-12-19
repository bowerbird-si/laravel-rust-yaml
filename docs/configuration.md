# Configuration and errors

Reference for `YamlConfig` environment variables, defaults, and the `#[non_exhaustive]` error types returned by parser, dumper, and schema validation calls.

## `YamlConfig` environment variables

`YamlServiceProvider` discovers `YamlConfig` from the application environment and validates every setting on boot.

| Field | Environment variable | Default | Validation |
| --- | --- | --- | --- |
| `max_nesting_level` | `YAML_MAX_NESTING_LEVEL` | `128` | Must be `>= 1` |
| `max_aliases_for_collections` | `YAML_MAX_ALIASES_FOR_COLLECTIONS` | `128` | Non-negative integer |
| `max_aliased_nodes` | `YAML_MAX_ALIASED_NODES` | `100000` | Non-negative integer |
| `max_nodes` | `YAML_MAX_NODES` | `250000` | Must be `>= 1` |
| `max_input_bytes` | `YAML_MAX_INPUT_BYTES` | `16777216` (16 MiB) | Must be `>= 1` |
| `max_nested_bytes` | `YAML_MAX_NESTED_BYTES` | `134217728` (128 MiB) | Must be `>= 1` |
| `max_aliased_bytes` | `YAML_MAX_ALIASED_BYTES` | `67108864` (64 MiB) | Must be `>= 1` |
| `default_indent` | `YAML_DUMP_INDENT` | `4` | Must be `>= 1` |
| `default_inline` | `YAML_DUMP_INLINE` | `2` | Any signed 32-bit integer |
| `parse_custom_tags` | `YAML_PARSE_CUSTOM_TAGS` | `false` | Boolean |
| `parse_datetime` | `YAML_PARSE_DATETIME` | `false` | Boolean |
| `parse_object_for_map` | `YAML_PARSE_OBJECT_FOR_MAP` | `false` | Boolean |
| `parse_exception_on_alias` | `YAML_PARSE_EXCEPTION_ON_ALIAS` | `false` | Boolean |

Malformed numeric environment values fail `YamlConfig::validate()` with `ConfigError`.

`max_nested_bytes` bounds what the parser builds for nested collections: every nested block costs its byte
length plus 64 bytes per line, added up over the document. A large document that is also deeply nested
uses more; raise the limit for one that is rejected. `max_aliased_bytes` bounds the total size of the values
copied when aliases are resolved. PHP has neither limit. See [Security](security.md).

## Error types

All error enums are `#[non_exhaustive]` so new variants can be added without breaking callers.

### `ParseError` and `ParseErrorKind`

`ParseError` formats messages with file, 1-based line number, and snippet identically to `Symfony\Component\Yaml\Exception\ParseException`. Inspect `err.kind()`, `err.parsed_line()`, `err.snippet()`, and `err.parsed_file()` programmatically:

- `ParseErrorKind::InvalidUtf8` — input bytes are not valid UTF-8
- `ParseErrorKind::Syntax` — malformed inline syntax, reserved leading indicators (`@`, `` ` ``, `|`, `>`, `%`), unquoted colons, missing keys
- `ParseErrorKind::Indentation` / `TabIndentation` — inconsistent indentation or leading tabs
- `ParseErrorKind::DuplicateKey` — repeated mapping key without an active `<<` merge key
- `ParseErrorKind::ReferenceNotFound` / `CircularReference` / `AliasesDisabled` — alias lookup or policy errors
- `ParseErrorKind::MaxNestingExceeded` / `MaxAliasesExceeded` / `MaxAliasedNodesExceeded` / `MaxNodesExceeded` / `MaxInputBytesExceeded` / `MaxAliasedBytesExceeded` / `MaxNestedBytesExceeded` — security and resource limits
- `ParseErrorKind::InvalidDate` — out-of-range timestamp components (for example `2026-50-50`)
- `ParseErrorKind::InvalidTagValue` / `UnsupportedTag` / `CustomTagsDisabled` — tag errors
- `ParseErrorKind::InvalidType` — disabled `!php/*` tag with `PARSE_EXCEPTION_ON_INVALID_TYPE`, or unregistered constant/enum
- `ParseErrorKind::ComplexMapping` / `MultipleDocuments` / `MergeError` — unsupported YAML constructs
- `ParseErrorKind::Io` / `InvalidArgument` — file read failures or invalid constructor limits

### `DumpError`

- `DumpError::InvalidIndentation` — indentation `< 1`
- `DumpError::ConflictingNullFlags` — `DUMP_NULL_AS_EMPTY` combined with `DUMP_NULL_AS_TILDE`
- `DumpError::UnsupportedType(String)` — `YamlValue::Opaque` or unmapped object with `DUMP_EXCEPTION_ON_INVALID_TYPE`
- `DumpError::MaxDepthExceeded(usize)` — in-memory value deeper than 512 levels

### `SchemaError`

- `SchemaError::RemoteSchemaUnsupported(String)` — remote `http://` or `https://` schema rejected
- `SchemaError::UnresolvedReference { schema, reference }` — missing or non-local `$ref`
- `SchemaError::InvalidSchema { schema, detail }` — a schema that is missing, not a file, not JSON or
  too large; a `$ref` chain past the validator's depth limit; or a schema that multiplies its checks past
  the validator's budget
- `SchemaError::JsonConversion { schema, detail }` — non-JSON value such as `NaN` or `Infinity`
