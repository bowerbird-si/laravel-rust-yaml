# laravel-rust-yaml

Rust port of `symfony/yaml` v8.2.1: YAML parser, dumper, linter, and local JSON Schema validator with bounded alias expansion and nesting limits.

`laravel-rust-yaml` ships a framework-free core crate (`laravel-rust-yaml-core`) and a Laravel for Rust adapter (`laravel-rust-yaml`) with typed configuration, a service provider, and the `yaml:lint` console command.

| If you want to... | Read |
| --- | --- |
| Install the crate, parse your first document, and wire up the provider | [Getting started](getting-started.md) |
| Control `ParseFlags`, `DumpFlags`, anchors, dates, custom tags, and constants | [Parsing and dumping](parsing-and-dumping.md) |
| Run `yaml:lint` and validate YAML files against local JSON Schemas | [Linting and schemas](linting-and-schemas.md) |
| Copy complete end-to-end patterns for real tasks | [Cookbook](cookbook.md) |
| Look up `YAML_*` environment settings and error variants | [Configuration and errors](configuration.md) |
| Port code and flags from PHP `symfony/yaml` | [Migrating from PHP](migrating-from-php.md) |
| Diagnose parse, dump, and schema validation errors | [Troubleshooting](troubleshooting.md) |
| Review trust boundaries, limits, and fuzz targets | [Security](security.md) |

Community package, not affiliated with Laravel.
