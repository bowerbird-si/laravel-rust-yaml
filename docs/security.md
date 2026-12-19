# Security

Trust boundaries, default resource limits, and operational responsibilities when parsing untrusted YAML or validating schemas with `laravel-rust-yaml`.

For vulnerability reporting and supported release lines, see [SECURITY.md](../SECURITY.md). For the full threat analysis, see [design/threat-model.md](../design/threat-model.md).

## What this package enforces

1. **Bounded alias expansion:** `ParserLimits` caps collection alias count (`max_aliases_for_collections = 128`), cumulative nodes expanded through aliases (`max_aliased_nodes = min(100_000, max_aliases_for_collections * input.len())`), the total size of the values copied for aliases of any kind (`max_aliased_bytes = 64 MiB`), total parsed nodes (`max_nodes = 250_000`), and input byte length (`max_input_bytes = 16 MiB`). Set `ParseFlags::EXCEPTION_ON_ALIAS` to forbid aliases altogether.
2. **Bounded memory for nested collections:** the parser reads the block of every nested collection once more per nesting level. What it builds for them is capped (`max_nested_bytes = 128 MiB`, where a block costs its bytes plus 64 per line), so a large document nested many levels deep is rejected instead of taking gigabytes.
3. **Bounded nesting depth:** Both block recursion and flow collection lexing/parsing enforce `max_nesting_level` (default `128`). `Dumper` caps in-memory dump depth at `512` levels. Every nesting level needs about 3 KiB of stack in a release build and about 30 KiB in a debug build: a document nested the full 128 levels fits the main thread's stack in both, and a 2 MiB worker thread only in a release build.
4. **No object instantiation:** `!php/object` never executes deserialization logic or instantiates objects. With `ParseFlags::OBJECT` enabled it produces an inert `TaggedValue("php/object", String)`.
5. **Explicit constant allowlist:** `!php/const` and `!php/enum` never read environment variables or process globals. They only resolve entries you explicitly add to a `ConstantResolver`.
6. **Local-only JSON Schema loading, failing closed:** `SchemaValidator` never opens network connections, rejects `http://` and `https://` schemas and `$ref` targets, rejects `file:` URIs with remote hosts, caps schema files at `4 MiB`, and detects `$ref` cycles. Each schema document referenced through `$ref` is read once (64 MiB altogether at most), a `$ref` chain stops at 128 levels, a schema that multiplies its checks through `anyOf`, `oneOf`, `allOf` and `$ref` stops after a million, and a document past any of these limits is reported as invalid, never as valid.
7. **Bounded linting reads:** `yaml:lint` reads a file or standard input up to the input limit plus one byte, and reports anything larger as invalid without loading it.
8. **Memory safety and fuzzing:** Every library crate sets `#![forbid(unsafe_code)]`, denies `clippy::unwrap_used` and `clippy::expect_used`, and avoids backtracking regexes. Four `libFuzzer` targets (`parse_yaml`, `roundtrip_yaml`, `resolve_schema_header`, `validate_schema`) with seed corpora live in `fuzz/`.

## What your application must still do

- Enforce HTTP request-body size limits before buffering uploaded YAML files into memory.
- Tighten `ParserLimits` (for example `max_input_bytes` of 64 KiB and `ParseFlags::EXCEPTION_ON_ALIAS`) on public endpoints accepting untrusted YAML.
- Keep `ConstantResolver` allowlists narrow and never register secrets or credentials as YAML constants.
- When running `yaml:lint` in CI on untrusted pull requests, pass `--no-check-schema` or confine `--schema` to trusted schema files so untrusted `# $schema:` headers cannot probe arbitrary local paths.
- Count only on the keywords `SchemaValidator` checks; a schema keyword it does not know is ignored, so a file that breaks it passes. See [Linting and schemas](linting-and-schemas.md).
- Keep `max_nesting_level` at 128 unless the thread that parses has a stack to match: each extra level needs the stack above.
