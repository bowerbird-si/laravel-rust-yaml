# Threat Model: `laravel-rust-yaml`

This document records the trust boundaries, attacker capabilities, threats, and mitigations for
`laravel-rust-yaml-core` and `laravel-rust-yaml`, a Rust port of `symfony/yaml` v8.2.1.

## Trust boundaries

1. **Untrusted YAML input** passed to `Yaml::parse`, `Parser::parse`, `Yaml::parse_file`, or the
   `yaml:lint` console command. Attackers may supply arbitrary byte sequences, deeply nested
   collections, cyclic or exponential anchor/alias graphs, huge scalars, or PHP-specific tags.
2. **Untrusted file paths and schema headers** passed to `Yaml::parse_file`, `FileHeaderSchemaResolver`,
   or `SchemaValidator`. Attackers may embed `# yaml-language-server: $schema=...` headers pointing at
   remote URLs, non-local `file://host/...` URIs, or symlink/path-traversal targets.
3. **Untrusted values passed to `Yaml::dump` / `Dumper::dump`**, which may be deeply nested or contain
   control characters, invalid UTF-8 bytes, or YAML indicator characters that could inject new keys
   if not properly escaped.

## Threats and mitigations

### T1: Exponential alias expansion ("Billion Laughs" DoS)

- **Threat:** A small YAML input defines chained anchors (`&a [1, 1]`, `&b [*a, *a]`, ...) so that
  resolving aliases expands exponentially in memory and CPU.
- **Mitigation:**
  - `ParserLimits::max_aliases_for_collections` (default `128`, matching `symfony/yaml`) bounds the
    total number of collection aliases resolved.
  - `ParserLimits::max_aliased_nodes` (default `min(100_000, max_aliases_for_collections * input.len())`,
    and configurable) bounds the cumulative number of nodes expanded through collection aliases, as in
    `symfony/yaml`. A node count is not a byte count: one alias can copy a value as large as the input.
  - `ParserLimits::max_aliased_bytes` (default `64 MiB`) bounds the bytes copied for every alias, before
    the copy is made. PHP has no such limit because its arrays are copied only when modified, and it
    leaves aliases to scalars uncounted; here they are charged too.
  - `ParserLimits::max_nodes` (default `250_000`) bounds total parsed nodes across the document.
  - `ParserLimits::max_input_bytes` (default `16 MiB`) rejects oversized inputs before parsing starts.
  - `Yaml::PARSE_EXCEPTION_ON_ALIAS` disables alias resolution completely when aliases are not needed.

### T1b: Memory for nested collections

- **Threat:** The parser reads the block of every nested collection once more per nesting level and
  keeps its text and lines while it descends. Measured before the limit below existed: a 15 MiB
  document with one long scalar nested 127 levels deep took 7.7 GiB, and one of 128,000 short lines
  3.8 GiB, both within the default limits.
- **Mitigation:**
  - `ParserLimits::max_nested_bytes` (default `128 MiB`) charges every nested block its byte length
    plus 64 bytes per line before it is split and descended into, and rejects the document past the
    limit. The same two documents now take 587 MiB and 350 MiB, most of it transient.
  - PHP reads large nested blocks in place (`Parser::MAX_COPIED_BYTES`). Doing the same would remove
    the amplification instead of capping it; until then the limit holds it.

### T2: Stack exhaustion via deep nesting

- **Threat:** Deeply nested flow collections (`[[[[...]]]]`) or indented block structures exhaust the
  call stack and crash the process.
- **Mitigation:**
  - `ParserLimits::max_nesting_level` (default `128`, matching `symfony/yaml`) is enforced on every
    block recursion (`parse_block`) and every flow collection (`[` / `{`) during both lexing and
    inline parsing.
  - `Dumper` also enforces a maximum dump nesting depth (`MAX_DUMP_DEPTH = 512`) to prevent stack
    overflow on adversarially constructed in-memory trees.
  - Measured stack per nesting level: about 3 KiB in a release build and about 30 KiB in a debug
    build (127 levels: 338 KiB and 3.7 MiB). A document at the default limit fits the main thread's
    8 MiB stack in both; a 2 MiB worker thread only in a release build, from about 70 levels in a
    debug build. Raising `max_nesting_level` needs a stack to match: about 3 MiB per 1,000 levels
    in release.

### T3: Arbitrary code execution / object instantiation via `!php/object`, `!php/const`, `!php/enum`

- **Threat:** In PHP, `Yaml::PARSE_OBJECT` passes untrusted strings to `unserialize()`, which enables
  PHP object-injection gadget chains. `Yaml::PARSE_CONSTANT` reads arbitrary PHP runtime constants.
- **Mitigation:**
  - `laravel-rust-yaml` **never** instantiates arbitrary objects or executes deserialization logic for
    `!php/object`. When `PARSE_OBJECT` is disabled, `!php/object` returns `YamlValue::Null` (or
    `ParseError` when `PARSE_EXCEPTION_ON_INVALID_TYPE` is set), matching PHP. When `PARSE_OBJECT`
    is enabled, `!php/object` returns an inert `YamlValue::Tagged(TaggedValue::new("php/object", ...))`
    holding the raw string payload without executing anything.
  - `!php/const` and `!php/enum` never read ambient environment variables or process globals. When
    `PARSE_CONSTANT` is enabled, they consult only an explicit caller-supplied `ConstantResolver`
    allowlist (empty by default).

### T4: Algorithmic complexity / ReDoS

- **Threat:** Crafted strings trigger catastrophic regex backtracking in scalar, quote, or key
  matching.
- **Mitigation:**
  - `laravel-rust-yaml-core` uses hand-written linear-time byte/char scanners instead of backtracking
    regular expressions. All parsing loops make strictly forward progress.

### T5: SSRF and unintended filesystem access during schema validation

- **Threat:** A YAML file contains `# yaml-language-server: $schema=https://internal.example.test/...`
  or a JSON Schema contains `"$ref": "https://..."` or `"$ref": "file://remote-host/..."`.
- **Mitigation:**
  - `SchemaValidator` never performs network requests. Remote `http://` and `https://` schemas and
    `$ref` targets are rejected (or skipped when schema validation is optional, matching `symfony/yaml`).
  - `FileUri::to_path` rejects `file:` URIs with any host other than empty or `localhost`, prevents
    UNC paths, and strips query/fragment components before decoding.
  - Local `$ref` resolution rejects NUL bytes, caps schema file size (`4 MiB`), and tracks active
    `$ref` chains to break reference cycles safely.

### T5b: Schema validation that runs too long or passes too much

- **Threat:** A schema multiplies its checks through stacked `anyOf`, `oneOf` and `allOf` (2 to the
  power of its depth), makes every list item load the same multi-megabyte `$ref` document again, or
  nests deeper than the validator recursed. Before the limits below, validation stopped silently at
  depth 64 and reported the file valid; 100,000 items each re-reading a 3.9 MiB document had not
  finished after 200 seconds.
- **Mitigation:**
  - `MAX_SCHEMA_DEPTH = 128`: a deeper check returns an error, and the file is reported invalid.
  - `MAX_VALIDATION_STEPS = 1_000_000`: the same for a schema that needs more checks.
  - Each document loaded through `$ref` is parsed once per validation, 64 MiB altogether at most.
  - At most 100 violations are reported, as in PHP, and the linted content is split into lines once
    per file, not once per violation.
  - The validator checks a subset of JSON Schema (`parity.toml`, `schema.validator.keywords` lists the
    rest). An unchecked keyword is a check that does not run: the linter then passes a file PHP
    fails. This is a gap in coverage, documented, not a resource problem.

### T5c: Unbounded reads while linting

- **Threat:** `yaml:lint` reads every file it finds, and standard input, in full. A huge `.yml` file
  in a linted tree would be loaded before the parser's input limit applied.
- **Mitigation:** `Linter::lint_reader` reads up to the input limit plus one byte; anything larger is
  reported as invalid without being loaded, and so is input that is not UTF-8, as PHP reports it.

### T6: YAML injection when dumping untrusted strings

- **Threat:** Control characters, newlines, indicator characters, or non-UTF-8 bytes in dumped
  strings break out of scalar context and inject sibling keys.
- **Mitigation:**
  - `Escaper` enforces double-quoting for control characters (`0x00..=0x1F`, `0x7F`, `U+0085`,
    `U+00A0`, `U+2028`, `U+2029`), `!!binary` base64 encoding for non-UTF-8 or binary byte strings,
    and single/double quoting for reserved words, indicators, numbers, timestamps, and whitespace.
  - Literal block dumping (`DUMP_MULTI_LINE_LITERAL_BLOCK`) refuses strings containing CR, control
    characters, invalid UTF-8, or YAML 1.1 line separators (`U+0085`, `U+2028`, `U+2029`), falling
    back to double-quoted escaping.

### T7: Memory safety

- **Threat:** Undefined behavior or out-of-bounds memory access when slicing UTF-8 strings on byte
  offsets.
- **Mitigation:**
  - `#![forbid(unsafe_code)]`, `#![deny(clippy::unwrap_used)]`, `#![deny(clippy::expect_used)]` across
    all workspace crates.
  - Fuzz targets (`fuzz/`) exercise `Yaml::parse` (with every flag, the PHP tags included),
    `Yaml::dump`, round-trip, `FileHeaderSchemaResolver::resolve`, `FileUri`, and schema validation,
    with committed seed corpora.
  - Found in review and fixed: slicing inside a multi-byte character after `!php/const`, `!php/enum`
    and `!php/object`, and in `FileUri::to_path` on a string whose `file` prefix is not a boundary.

## Residual responsibilities for applications

- Enforce request-body size limits at the HTTP layer before buffering untrusted YAML uploads.
- Keep `Yaml::PARSE_CUSTOM_TAGS` and `ConstantResolver` allowlists narrow when parsing untrusted
  documents.
- Pass `--no-check-schema` or confine `--schema` paths to trusted directories when linting untrusted
  repositories in CI.
