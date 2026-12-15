# Architecture: `laravel-rust-yaml`

## Crate split

1. `crates/laravel-rust-yaml-core` (framework-free):
   - `YamlValue` (`Null`, `Bool(bool)`, `Int(i64)`, `Float(f64)`, `String(String)`, `Binary(Vec<u8>)`,
     `DateTime(YamlDateTime)`, `Sequence(Vec<YamlValue>)`, `Mapping(YamlMapping)`,
     `Tagged(Box<TaggedValue>)`).
   - `YamlMapping`: insertion-order-preserving map (`Vec<(YamlKey, YamlValue)>` / `IndexMap`) with an
     `as_object: bool` marker so `PARSE_OBJECT_FOR_MAP` distinguishes empty mappings `{}` from empty
     sequences `[]` and preserves `DUMP_OBJECT_AS_MAP` semantics.
   - `YamlKey`: `Int(i64)` or `String(String)` (matching PHP array keys).
   - `YamlDateTime`: pure-Rust Gregorian date/time with microsecond precision and UTC/offset seconds,
     matching PHP's `DateTimeImmutable($scalar, new DateTimeZone('UTC'))` and ISO-8601 dump formats.
   - `TaggedValue`: `tag: String`, `value: YamlValue`.
   - `ParseFlags` and `DumpFlags`: bitflags matching every `Yaml::PARSE_*` and `Yaml::DUMP_*`
     constant in `symfony/yaml` v8.2.1.
   - `ParserLimits`: `max_nesting_level` (128), `max_aliases_for_collections` (128),
     `max_aliased_nodes`, `max_nodes`, `max_input_bytes`.
   - `ConstantResolver`: explicit caller-provided allowlist for `!php/const` and `!php/enum` when
     `PARSE_CONSTANT` is set.
   - `Parser`, `Inline`, `Unescaper`, `Escaper`, `Dumper`, `Yaml` facade.
   - `Linter`, `LintOptions`, `LintFormat` (`Txt`, `Json`, `Github`, `Gitlab`), `LintReport`,
     `FileLintResult`.
   - `FileHeaderSchemaResolver`, `FileUri`, `SchemaValidator` (local JSON Schema validation + YAML
     line locator).
   - Typed `#[non_exhaustive]` errors: `ParseError`, `DumpError`, `YamlError`, `SchemaError`.
2. `crates/laravel-rust-yaml` (Laravel for Rust 0.3 adapter):
   - Re-exports core types and functions.
   - `YamlConfig` (`LARAVEL_YAML_*` / `YAML_*` env-driven settings: default parse/dump flags, limits,
     default indentation and inline depth).
   - `YamlService` (configured parser/dumper/linter bound in the container).
   - `YamlServiceProvider` (registers `YamlConfig`, `YamlService`, and `YamlLintCommand`).
   - `YamlLintCommand` (`yaml:lint` Artisan console command mirroring `symfony/yaml`'s `lint:yaml`
     with `--format`, `--exclude`, `--parse-tags`, `--check-schema`, `--schema`, and stdin `-`).

## Documented divergences from PHP

1. **`parse.php_object` (`Yaml::PARSE_OBJECT`):** PHP invokes `unserialize()`, which instantiates
   arbitrary classes. For security, Rust never instantiates objects; when `PARSE_OBJECT` is enabled,
   `!php/object` yields an inert `YamlValue::Tagged(TaggedValue::new("php/object", YamlValue::String(payload)))`.
   When disabled, it matches PHP (`YamlValue::Null`, or `ParseError` with `PARSE_EXCEPTION_ON_INVALID_TYPE`).
2. **`parse.php_constant` (`Yaml::PARSE_CONSTANT`):** Rust has no PHP runtime global constant table or
   PHP enum reflection. When `PARSE_CONSTANT` is enabled, `!php/const` and `!php/enum` resolve only
   against an explicit caller-provided `ConstantResolver` map (empty by default).
3. **`dump.php_object_and_invalid_type` (`Yaml::DUMP_OBJECT`, `Yaml::DUMP_EXCEPTION_ON_INVALID_TYPE`):**
   Rust has no PHP `serialize()` or PHP resource handles. All `YamlValue` variants are directly
   dumpable; `YamlValue::Opaque` (or `DumpFlags::EXCEPTION_ON_INVALID_TYPE`) models unsupported
   non-YAML values cleanly without calling PHP serialization.
4. **Additional default DoS bounds:** Beyond `max_nesting_level` (128) and `max_aliases_for_collections`
   (128), `ParserLimits` also caps `max_input_bytes` (16 MiB), `max_nodes` (250,000), and
   `max_aliased_nodes` (default `min(100_000, max_aliases_for_collections * input.len())`), all
   configurable via `Parser::with_limits`.
