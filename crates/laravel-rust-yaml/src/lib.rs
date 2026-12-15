//! Rust port of [`symfony/yaml`](https://github.com/symfony/yaml) v8.2.1: YAML parser, dumper,
//! and linter with bounded alias expansion and nesting limits. Community package, not affiliated
//! with Laravel.
//!
//! # Quick start
//!
//! ```
//! use laravel_rust_yaml::{DumpFlags, ParseFlags, Yaml};
//!
//! let data = Yaml::parse("app:\n  name: example\n  ports: [80, 443]\n", ParseFlags::NONE)?;
//! let yaml = Yaml::dump(&data, 2, 2, DumpFlags::NONE)?;
//! assert!(yaml.contains("name: example"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Register [`YamlServiceProvider`] on your Laravel for Rust application to bind [`YamlService`]
//! from [`YamlConfig`] and add the `yaml:lint` console command:
//!
//! ```
//! use laravel::Application;
//! use laravel_rust_yaml::YamlServiceProvider;
//!
//! let _app = Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(YamlServiceProvider::new());
//!     })
//!     .create();
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod command;
mod config;
mod provider;
mod service;

pub use laravel_rust_yaml_core::*;

pub use command::YamlLintCommand;
pub use config::{ConfigError, YamlConfig};
pub use provider::YamlServiceProvider;
pub use service::YamlService;

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_yaml::version().is_empty());
/// ```
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
