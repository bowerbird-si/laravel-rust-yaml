# Troubleshooting

Common YAML parse, dump, and schema validation failures, what causes them, and how to fix them.

## `A YAML file cannot contain tabs as indentation`

- **Cause:** A block line begins with a `\t` character. YAML forbids tabs for block indentation.
- **Fix:** Replace leading tabs with spaces (2 or 4 spaces per level). Tabs inside double-quoted strings (`"\t"`) and block scalar content after the block's indentation are allowed.

## `Duplicate key "..." detected`

- **Cause:** The same mapping key appears more than once in a block or flow mapping without an active `<<` merge key.
- **Fix:** Remove the duplicate key or merge a base anchor with `<<: *base` before overriding specific keys.

## `Tags support is not enabled. Enable the "Yaml::PARSE_CUSTOM_TAGS" flag`

- **Cause:** The input uses a custom tag such as `!service` or `!query`, but `ParseFlags::CUSTOM_TAGS` was not enabled.
- **Fix:** Pass `ParseFlags::CUSTOM_TAGS` to `Yaml::parse`, set `YAML_PARSE_CUSTOM_TAGS=true` in the environment, or pass `--parse-tags` to `yaml:lint`.

## `Maximum nesting depth ... exceeded` or `Maximum number of collection aliases ... exceeded`

- **Cause:** Input exceeded `ParserLimits::max_nesting_level` (default `128`), `max_aliases_for_collections` (default `128`), `max_aliased_nodes` (default `100_000`), `max_nodes` (default `250_000`), or `max_input_bytes` (default `16 MiB`).
- **Fix:** For trusted, deeply nested documents, raise the specific bound via `Parser::with_limits` or `YAML_MAX_*` environment variables. Keep strict limits for untrusted input.

## `Maximum number of nested block bytes ... exceeded` or `Maximum number of bytes expanded by aliases ... exceeded`

- **Cause:** The document is large and deeply nested, so the blocks the parser builds for its nested collections add up past `max_nested_bytes` (default `128 MiB`, a block costing its bytes plus 64 per line); or its aliases copy more than `max_aliased_bytes` (default `64 MiB`). PHP has neither limit.
- **Fix:** Raise `YAML_MAX_NESTED_BYTES` or `YAML_MAX_ALIASED_BYTES`, or `ParserLimits::max_nested_bytes` or `ParserLimits::max_aliased_bytes` in `Parser::with_limits`. A document that takes these limits is unusually large or adversarial: check which before raising them.

## `Maximum schema validation depth of 128 exceeded` or `Maximum number of schema checks (1000000) exceeded`

- **Cause:** A schema chains `$ref` more than 128 levels deep, or stacks `anyOf`, `oneOf`, `allOf` and `$ref` so that validating one file needs more than a million checks. The file is reported invalid: a check that could not run never counts as passed.
- **Fix:** Simplify the schema: inline long `$ref` chains and share repeated branches through `$defs`. At most 100 violations are reported per file, as in PHP.

## A file passes `yaml:lint` here that PHP's `lint:yaml` fails

- **Cause:** Its schema uses a keyword the port does not check yet: `pattern`, `format`, `if`, `patternProperties`, `propertyNames`, `multipleOf`, `contains` or another listed under `schema.validator.keywords` in `parity.toml`. The keyword is ignored.
- **Fix:** Keep those files on PHP's `lint:yaml` until the keyword lands, and watch the package's changelog.

## `The Yaml::DUMP_NULL_AS_EMPTY and Yaml::DUMP_NULL_AS_TILDE flags cannot be used together`

- **Cause:** Both `DumpFlags::NULL_AS_EMPTY` and `DumpFlags::NULL_AS_TILDE` were passed to `Yaml::dump` or `Dumper::dump`.
- **Fix:** Choose one null representation (`NULL_AS_EMPTY`, `NULL_AS_TILDE`, or neither for `null`).

## `Cannot validate against remote schema "...": only local schema files are supported`

- **Cause:** `SchemaValidator` or `yaml:lint --check-schema` / `--schema` received an `http://` or `https://` schema URL.
- **Fix:** Vendor the JSON Schema into your repository and point the header or `--schema` option at the local path, or pass `--no-check-schema` to check syntax only.

## `A colon cannot be used in an unquoted mapping value`

- **Cause:** An unquoted mapping value contains `: ` (colon followed by space), for example `url: note: value`.
- **Fix:** Quote the value with single or double quotes (`url: 'note: value'`).

## FAQ

**Does `laravel-rust-yaml` support multi-document YAML streams (`---` followed by another `---`)?**
No. Matching `symfony/yaml` v8.2.1, a single leading `---` and trailing `...` are accepted, while additional document markers return `ParseErrorKind::MultipleDocuments`.

**Why did `!!binary SGVsbG8=` parse as `YamlValue::String("Hello")` instead of `YamlValue::Binary`?**
Valid UTF-8 bytes decoded from `!!binary` return `YamlValue::String` and non-UTF-8 bytes return `YamlValue::Binary` so parsing and re-dumping match `symfony/yaml`. Call `YamlValue::as_bytes()` to read raw bytes from either variant.
