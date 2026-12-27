# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html)
(see `STANDARDS.md` section 15 for `0.x` breaking-change rules).

## [Unreleased]

## [0.3.0] - 2026-12-27

Requires `laravel-rust` 0.7 (was 0.5).

### Changed

- **Breaking:** requires `laravel-rust` 0.7 (was 0.5).

### Migration from 0.2
Update your dependencies in `Cargo.toml`.
Before:

```toml
[dependencies]
laravel-rust-yaml = "0.2"
```

After:

```toml
[dependencies]
laravel-rust-yaml = "0.3"
```

## [0.2.0] - 2026-12-24

Requires `laravel-rust` 0.5 (was 0.4).

### Changed

- **Breaking:** requires `laravel-rust` 0.5 (was 0.4).

### Added

- A `Provenance` section in `README.md` and a paragraph in `NOTICE` say that the schema validator is an independent implementation of what `lint:yaml` does with `opis/json-schema` (Apache-2.0): no code, data or table of that project is included.

### Fixed

- The install lines and requirement lines in `README.md` and the guides name the current versions.

### Migration from 0.1

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
laravel-rust-yaml = "0.1"
```

After:

```toml
[dependencies]
laravel-rust-yaml = "0.2"
```

## [0.1.0] - 2026-12-19

### Added

- Framework-free `laravel-rust-yaml-core` crate porting `symfony/yaml` v8.2.1: block and inline YAML parser, dumper, `Unescaper`, `Escaper`, `YamlDateTime`, `TaggedValue`, `ParseFlags`, `DumpFlags`, `ParserLimits`, `ConstantResolver`, `FileHeaderSchemaResolver`, `FileUri`, local-only `SchemaValidator` with YAML line locator, and `Linter` (`txt`, `json`, `github`, `gitlab`).
- Laravel for Rust `0.4` adapter crate `laravel-rust-yaml` with `YamlConfig`, `YamlService`, `YamlServiceProvider`, and `yaml:lint` console command (`YamlLintCommand`).
- 317 PHP-generated conformance fixtures across 9 groups, 73 of them running `symfony/yaml`'s `lint:yaml` itself (with `opis/json-schema` and `symfony/console`), and 4 `libFuzzer` targets with committed seed corpora.
- Resource limits PHP doesn't have: `ParserLimits::max_aliased_bytes`, `ParserLimits::max_nested_bytes` (also `YAML_MAX_ALIASED_BYTES` and `YAML_MAX_NESTED_BYTES`), `Linter::lint_reader` and `Linter::lint_arguments` for bounded reads and for what a `lint:yaml` invocation names.
- Package documentation under `docs/`, `docs/home.toml`, and `design/threat-model.md`.
