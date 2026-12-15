# Parsing and dumping

Use `Parser`, `Dumper`, `ParseFlags`, and `DumpFlags` to parse YAML syntax, resolve anchors, handle dates and custom tags, and control dumped formatting.

## Parsing values

`Yaml::parse` and `Parser::parse` return a `YamlValue` enum:

- `YamlValue::Null`, `Bool(bool)`, `Int(i64)`, `Float(f64)` (including `.Inf`, `-.Inf`, `.NaN`)
- `YamlValue::String(String)` and `YamlValue::Binary(Vec<u8>)` (from `!!binary` base64 payloads that are not valid UTF-8)
- `YamlValue::DateTime(YamlDateTime)` when `ParseFlags::DATETIME` is enabled
- `YamlValue::Sequence(Vec<YamlValue>)` and `YamlValue::Mapping(YamlMapping)` (preserving insertion order and integer vs string keys)
- `YamlValue::Tagged(Box<TaggedValue>)` for custom `!tag` values

### Parse flags

Combine flags with `|`:

| Flag | Behaviour |
| --- | --- |
| `ParseFlags::DATETIME` | Parse YAML timestamps as `YamlDateTime` instead of Unix timestamps |
| `ParseFlags::CUSTOM_TAGS` | Parse custom `!tag` values into `TaggedValue` instead of returning `ParseError` |
| `ParseFlags::OBJECT_FOR_MAP` | Mark mappings as objects so `{}` stays distinct from `[]`; reject NUL-prefixed keys |
| `ParseFlags::EXCEPTION_ON_ALIAS` | Reject any alias (`*ref`) with `ParseErrorKind::AliasesDisabled` |
| `ParseFlags::CONSTANT` | Resolve `!php/const` and `!php/enum` against the parser's `ConstantResolver` |
| `ParseFlags::OBJECT` | Return an inert `TaggedValue("php/object", String)` for `!php/object` tags |
| `ParseFlags::EXCEPTION_ON_INVALID_TYPE` | Return `ParseError` instead of `Null` on disabled `!php/*` tags |

### Anchors, aliases, and merge keys

Anchors (`&defaults`), aliases (`*defaults`), and merge keys (`<<: *defaults` or `<<: [*a, *b]`) work in both block and flow collections. Keys defined directly on a mapping take precedence over merged keys, while later keys may override merged values.

When parsing untrusted input that does not require aliases, pass `ParseFlags::EXCEPTION_ON_ALIAS` or tighten `ParserLimits`.

### Custom tags and built-in tags

Built-in YAML 1.2 tags (`!!str`, `!!null`, `!!bool`, `!!int`, `!!float`, `!!binary`, and non-specific `! `) work with `ParseFlags::NONE`. Custom tags such as `!service` require `ParseFlags::CUSTOM_TAGS`:

```rust
use laravel_rust_yaml::{ParseFlags, Yaml};

let value = Yaml::parse("item: !service\n  name: mailer\n", ParseFlags::CUSTOM_TAGS)?;
let item = value
    .as_mapping()
    .and_then(|m| m.get_str("item"))
    .and_then(|v| v.as_tagged())
    .ok_or("missing tagged item")?;
assert_eq!(item.tag(), "service");
```

### Allowlisted constants and enums

Because Rust has no PHP global constant table, `!php/const` and `!php/enum` only resolve entries you explicitly register on a `ConstantResolver`:

```rust
use laravel_rust_yaml::{ConstantResolver, ParseFlags, Parser, YamlValue};

let mut constants = ConstantResolver::new();
constants.define_constant("APP_CHANNEL", YamlValue::String("stable".to_owned()));

let parser = Parser::new().with_constants(constants);
let parsed = parser.parse("channel: !php/const APP_CHANNEL\n", ParseFlags::CONSTANT)?;
assert_eq!(
    parsed.as_mapping().and_then(|m| m.get_str("channel")).and_then(YamlValue::as_str),
    Some("stable")
);
```

## Dumping values

`Yaml::dump(value, inline, indent, flags)` writes YAML text with `indent` spaces per level (`indent >= 1`) and switches to flow style (`[...]` / `{ ... }`) once nesting reaches `inline`.

| Flag | Behaviour |
| --- | --- |
| `DumpFlags::MULTI_LINE_LITERAL_BLOCK` | Write multi-line `\n` strings as literal `\|` blocks with chomping and indentation indicators |
| `DumpFlags::COMPACT_NESTED_MAPPING` | Place mappings inside sequences on the same line as `- ` |
| `DumpFlags::EMPTY_ARRAY_AS_SEQUENCE` | Dump empty sequences as `[]` instead of `{}` |
| `DumpFlags::OBJECT_AS_MAP` | Dump object-marked mappings as YAML maps (including empty `{}`) |
| `DumpFlags::NULL_AS_TILDE` | Dump `null` as `~` |
| `DumpFlags::NULL_AS_EMPTY` | Dump nested `null` as empty (root `null` stays `null`) |
| `DumpFlags::NUMERIC_KEY_AS_STRING` | Quote integer mapping keys as strings (`'200'`) |
| `DumpFlags::FORCE_DOUBLE_QUOTES_ON_VALUES` | Double-quote string values (and block mapping keys) |
| `DumpFlags::OBJECT` | Dump `YamlValue::Opaque` with a `!php/object` tag |
| `DumpFlags::EXCEPTION_ON_INVALID_TYPE` | Return `DumpError::UnsupportedType` on `Opaque` or unmapped objects |

Combining `DumpFlags::NULL_AS_EMPTY` and `DumpFlags::NULL_AS_TILDE` returns `DumpError::ConflictingNullFlags`.
