# Migrating from PHP

Map PHP `symfony/yaml` calls, flags, exceptions, and `lint:yaml` invocations to `laravel-rust-yaml`, and review every deliberate difference.

## Side-by-side comparison

### Parsing and dumping

PHP (`symfony/yaml`):

```php
use Symfony\Component\Yaml\Yaml;

$data = Yaml::parseFile('config/services.yaml', Yaml::PARSE_CUSTOM_TAGS | Yaml::PARSE_DATETIME);
$yaml = Yaml::dump($data, 2, 4, Yaml::DUMP_MULTI_LINE_LITERAL_BLOCK);
```

Rust (`laravel-rust-yaml`):

```rust
use laravel_rust_yaml::{DumpFlags, ParseFlags, Yaml};

let data = Yaml::parse_file(
    "config/services.yaml",
    ParseFlags::CUSTOM_TAGS | ParseFlags::DATETIME,
)?;
let yaml = Yaml::dump(&data, 2, 4, DumpFlags::MULTI_LINE_LITERAL_BLOCK)?;
```

### Custom parser limits

PHP:

```php
$parser = new \Symfony\Component\Yaml\Parser(maxNestingLevel: 64, maxAliasesForCollections: 32);
$value = $parser->parse($input);
```

Rust:

```rust
use laravel_rust_yaml::{ParseFlags, Parser};

let parser = Parser::with_symfony_limits(64, 32)?;
let value = parser.parse("a: 1\n", ParseFlags::NONE)?;
```

## API and flag mapping

| PHP (`symfony/yaml` 8.2) | Rust (`laravel-rust-yaml`) |
| --- | --- |
| `Yaml::parse($s, $flags)` | `Yaml::parse(s, flags)` |
| `Yaml::parseFile($path, $flags)` | `Yaml::parse_file(path, flags)` |
| `Yaml::dump($v, $inline, $indent, $flags)` | `Yaml::dump(&v, inline, indent, flags)` |
| `Yaml::PARSE_*` | `ParseFlags::*` (also re-exported on `Yaml::PARSE_*`) |
| `Yaml::DUMP_*` | `DumpFlags::*` (also re-exported on `Yaml::DUMP_*`) |
| `new Parser($maxNesting, $maxAliases)` | `Parser::with_symfony_limits(max_nesting, max_aliases)` or `Parser::with_limits(ParserLimits)` |
| `new Dumper($indent)` | `Dumper::new(indent)` |
| `TaggedValue` | `TaggedValue` (`YamlValue::Tagged`) |
| `ParseException` | `ParseError` (`kind()`, `parsed_line()`, `snippet()`, `parsed_file()`) |
| `DumpException` | `DumpError` |
| `FileHeaderSchemaResolver` | `FileHeaderSchemaResolver` |
| `SchemaValidator` | `SchemaValidator` |
| `bin/console lint:yaml` | `yaml:lint` (`YamlLintCommand`) |

## Deliberate differences from PHP

Every `diverged` row in `parity.toml` is listed here, and the one row that is still planned:

1. **`parse.php_object` (`Yaml::PARSE_OBJECT`):** `laravel-rust-yaml` never instantiates arbitrary PHP objects. When `ParseFlags::OBJECT` is unset, `!php/object` returns `YamlValue::Null` (or `ParseError` with `ParseFlags::EXCEPTION_ON_INVALID_TYPE`). When `ParseFlags::OBJECT` is set, `!php/object` returns an inert `YamlValue::Tagged(TaggedValue::new("php/object", YamlValue::String(payload)))` so applications can inspect the raw payload without executing deserialization.
2. **`parse.php_constant` (`Yaml::PARSE_CONSTANT`):** Rust has no PHP global constant table or PHP enum reflection. When `ParseFlags::CONSTANT` is set, `!php/const` and `!php/enum` resolve only entries registered explicitly on a `ConstantResolver` (empty by default).
3. **`dump.php_object_and_invalid_type` (`Yaml::DUMP_OBJECT`, `Yaml::DUMP_EXCEPTION_ON_INVALID_TYPE`):** Rust has no PHP `serialize()` or PHP resource handles. External opaque payloads are represented explicitly with `YamlValue::Opaque(String)`: `DumpFlags::NONE` dumps `null`, `DumpFlags::OBJECT` dumps `!php/object '...'`, and `DumpFlags::EXCEPTION_ON_INVALID_TYPE` returns `DumpError::UnsupportedType`.
4. **`lint.formats`:** the JSON report, the GitHub annotations and the exit codes of `yaml:lint` are PHP's, except that PHP escapes non-ASCII characters in JSON as `\uXXXX`. The text report keeps PHP's wording as plain lines instead of console blocks, and a GitLab fingerprint is the port's own 64-bit hash.

The row that is still planned:

- **`schema.validator.keywords`:** PHP validates schemas with `opis/json-schema`. The port checks `type`, `const`, `enum`, the length, number, item and property limits, `items`, `properties`, `additionalProperties`, `$ref`, `allOf`, `anyOf`, `oneOf`, `not` and boolean schemas, with PHP's messages. It ignores the other keywords, `pattern`, `format` and `if` among them: a file that breaks one of them passes `yaml:lint` here, where PHP's `lint:yaml` fails it.

The port also has limits PHP doesn't have. Input over 16 MiB, more than 250,000 nodes, more than 128 MiB of nested block text or more than 64 MiB copied for aliases is rejected; aliases to scalars count toward the last one, where PHP counts only aliases to collections. See [Security](security.md).

## Migration traps

- **Empty arrays vs empty objects:** Without `ParseFlags::OBJECT_FOR_MAP`, both `[]` and `{}` dump back as `{}` by default unless `DumpFlags::EMPTY_ARRAY_AS_SEQUENCE` is set. Pass `ParseFlags::OBJECT_FOR_MAP` when empty mappings must stay distinguishable from empty sequences (for example before JSON Schema validation).
- **Date rollover:** Matching PHP's `DateTimeImmutable`, calendar rollover such as `2026-02-30` resolves to `2026-03-02`, while out-of-range fields such as `2026-50-50` return `ParseErrorKind::InvalidDate`.
- **`DUMP_FORCE_DOUBLE_QUOTES_ON_VALUES` on block keys:** Matching `symfony/yaml` 8.2.1, block mapping keys are double-quoted when this flag is set, while flow mapping keys keep normal quoting rules.
