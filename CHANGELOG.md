# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html)
(see `STANDARDS.md` section 15 for `0.x` breaking-change rules).

## [Unreleased]

### Added

- Framework-free `laravel-rust-yaml-core` crate porting `symfony/yaml` v8.2.1: block and inline YAML parser, dumper, `Unescaper`, `Escaper`, `YamlDateTime`, `TaggedValue`, `ParseFlags`, `DumpFlags`, `ParserLimits`, `ConstantResolver`, `FileHeaderSchemaResolver`, `FileUri`, local-only `SchemaValidator` with YAML line locator, and `Linter` (`txt`, `json`, `github`, `gitlab`).
- Laravel for Rust `0.3` adapter crate `laravel-rust-yaml` with `YamlConfig`, `YamlService`, `YamlServiceProvider`, and `yaml:lint` console command (`YamlLintCommand`).
- 235 PHP-generated conformance fixtures across 8 groups and 3 `libFuzzer` targets with committed seed corpora.
- Package documentation under `docs/`, `docs/home.toml`, and `design/threat-model.md`.
