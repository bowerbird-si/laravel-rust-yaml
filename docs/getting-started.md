# Getting started

Install `laravel-rust-yaml`, parse and dump your first YAML document, and register `YamlServiceProvider` in a Laravel for Rust application.

## Prerequisites

- Rust 1.99 or newer (edition 2024)
- Laravel for Rust `0.4` (optional: depend on `laravel-rust-yaml-core` directly if you do not use the framework)

## Install

Add the adapter crate from Git while the package is in pre-release:

```shellscript
cargo add --git https://github.com/bowerbird-si/laravel-rust-yaml laravel-rust-yaml
```

For framework-free usage, add the core crate instead:

```shellscript
cargo add --git https://github.com/bowerbird-si/laravel-rust-yaml laravel-rust-yaml-core
```

## Parse and dump a YAML string

`Yaml::parse` converts YAML text into a typed `YamlValue`, and `Yaml::dump` serializes it back with configurable inline depth and indentation:

```rust
use laravel_rust_yaml::{DumpFlags, ParseFlags, Yaml};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = "\
service:
  host: app.example.test
  ports: [80, 443]
  tls: true
";

    let parsed = Yaml::parse(source, ParseFlags::NONE)?;
    let dumped = Yaml::dump(&parsed, 2, 2, DumpFlags::NONE)?;
    assert!(dumped.contains("host: app.example.test"));
    println!("{dumped}");
    Ok(())
}
```

## Register the Laravel service provider

Register `YamlServiceProvider` on your `Application` to load `YamlConfig` from `YAML_*` environment variables, bind `YamlService` as a singleton, and register the `yaml:lint` Artisan command:

```rust
use laravel::Application;
use laravel_rust_yaml::YamlServiceProvider;

fn build_app() -> Application {
    Application::configure()
        .with_providers(|providers| {
            providers.add(YamlServiceProvider::new());
        })
        .create()
}
```

Invalid `YAML_*` settings fail fast during application boot.

## Next steps

- Learn all parser and dumper flags in [Parsing and dumping](parsing-and-dumping.md).
- Set up CI linting and local JSON Schema checks in [Linting and schemas](linting-and-schemas.md).
- See complete recipes in [Cookbook](cookbook.md).
