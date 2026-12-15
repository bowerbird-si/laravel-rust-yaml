//! Framework-free Rust port of [`symfony/yaml`](https://github.com/symfony/yaml) v8.2.1: YAML
//! parser, dumper, linter, and local JSON Schema resolver/validator with bounded alias expansion
//! and nesting limits. Community package, not affiliated with Laravel.
//!
//! # Quick start
//!
//! ```
//! use laravel_rust_yaml_core::{DumpFlags, ParseFlags, Yaml};
//!
//! let parsed = Yaml::parse("name: example\nports:\n  - 80\n  - 443\n", ParseFlags::NONE)?;
//! let dumped = Yaml::dump(&parsed, 2, 2, DumpFlags::NONE)?;
//! assert!(dumped.contains("name: example"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod datetime;
mod dumper;
mod error;
pub mod escaper;
mod flags;
mod inline;
mod limits;
mod linter;
mod parser;
mod schema;
mod state;
pub mod unescaper;
mod value;

use std::path::Path;

pub use datetime::YamlDateTime;
pub use dumper::Dumper;
pub use error::{DumpError, ParseError, ParseErrorKind, SchemaError, YamlError};
pub use flags::{DumpFlags, ParseFlags};
pub use limits::{ConstantResolver, ParserLimits};
pub use linter::{FileLintResult, LintFormat, LintOptions, LintReport, Linter};
pub use parser::Parser;
pub use schema::{
    FileHeaderSchemaResolver, FileUri, SCHEMA_NONE, SchemaValidator, SchemaViolation, locate_line,
};
pub use value::{TaggedValue, YamlKey, YamlMapping, YamlValue};

/// Convenience entrypoint mirroring PHP's `Symfony\Component\Yaml\Yaml`.
#[derive(Debug, Clone, Copy)]
pub struct Yaml;

impl Yaml {
    /// PHP equivalent: `Yaml::DUMP_OBJECT`.
    pub const DUMP_OBJECT: DumpFlags = DumpFlags::OBJECT;
    /// PHP equivalent: `Yaml::PARSE_EXCEPTION_ON_INVALID_TYPE`.
    pub const PARSE_EXCEPTION_ON_INVALID_TYPE: ParseFlags = ParseFlags::EXCEPTION_ON_INVALID_TYPE;
    /// PHP equivalent: `Yaml::PARSE_OBJECT`.
    pub const PARSE_OBJECT: ParseFlags = ParseFlags::OBJECT;
    /// PHP equivalent: `Yaml::PARSE_OBJECT_FOR_MAP`.
    pub const PARSE_OBJECT_FOR_MAP: ParseFlags = ParseFlags::OBJECT_FOR_MAP;
    /// PHP equivalent: `Yaml::DUMP_EXCEPTION_ON_INVALID_TYPE`.
    pub const DUMP_EXCEPTION_ON_INVALID_TYPE: DumpFlags = DumpFlags::EXCEPTION_ON_INVALID_TYPE;
    /// PHP equivalent: `Yaml::PARSE_DATETIME`.
    pub const PARSE_DATETIME: ParseFlags = ParseFlags::DATETIME;
    /// PHP equivalent: `Yaml::DUMP_OBJECT_AS_MAP`.
    pub const DUMP_OBJECT_AS_MAP: DumpFlags = DumpFlags::OBJECT_AS_MAP;
    /// PHP equivalent: `Yaml::DUMP_MULTI_LINE_LITERAL_BLOCK`.
    pub const DUMP_MULTI_LINE_LITERAL_BLOCK: DumpFlags = DumpFlags::MULTI_LINE_LITERAL_BLOCK;
    /// PHP equivalent: `Yaml::PARSE_CONSTANT`.
    pub const PARSE_CONSTANT: ParseFlags = ParseFlags::CONSTANT;
    /// PHP equivalent: `Yaml::PARSE_CUSTOM_TAGS`.
    pub const PARSE_CUSTOM_TAGS: ParseFlags = ParseFlags::CUSTOM_TAGS;
    /// PHP equivalent: `Yaml::DUMP_EMPTY_ARRAY_AS_SEQUENCE`.
    pub const DUMP_EMPTY_ARRAY_AS_SEQUENCE: DumpFlags = DumpFlags::EMPTY_ARRAY_AS_SEQUENCE;
    /// PHP equivalent: `Yaml::DUMP_NULL_AS_TILDE`.
    pub const DUMP_NULL_AS_TILDE: DumpFlags = DumpFlags::NULL_AS_TILDE;
    /// PHP equivalent: `Yaml::DUMP_NUMERIC_KEY_AS_STRING`.
    pub const DUMP_NUMERIC_KEY_AS_STRING: DumpFlags = DumpFlags::NUMERIC_KEY_AS_STRING;
    /// PHP equivalent: `Yaml::DUMP_NULL_AS_EMPTY`.
    pub const DUMP_NULL_AS_EMPTY: DumpFlags = DumpFlags::NULL_AS_EMPTY;
    /// PHP equivalent: `Yaml::DUMP_COMPACT_NESTED_MAPPING`.
    pub const DUMP_COMPACT_NESTED_MAPPING: DumpFlags = DumpFlags::COMPACT_NESTED_MAPPING;
    /// PHP equivalent: `Yaml::DUMP_FORCE_DOUBLE_QUOTES_ON_VALUES`.
    pub const DUMP_FORCE_DOUBLE_QUOTES_ON_VALUES: DumpFlags = DumpFlags::FORCE_DOUBLE_QUOTES_ON_VALUES;
    /// PHP equivalent: `Yaml::PARSE_EXCEPTION_ON_ALIAS`.
    pub const PARSE_EXCEPTION_ON_ALIAS: ParseFlags = ParseFlags::EXCEPTION_ON_ALIAS;

    /// Parses a YAML string into a [`YamlValue`] using default [`ParserLimits`].
    ///
    /// PHP equivalent: `Yaml::parse($input, $flags = 0)`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] when the input is invalid YAML or exceeds configured security bounds.
    pub fn parse(input: &str, flags: ParseFlags) -> Result<YamlValue, ParseError> {
        Parser::new().parse(input, flags)
    }

    /// Parses a YAML string with explicit nesting and collection-alias limits matching PHP's
    /// `Yaml::parse($input, $flags, $maxNestingLevel, $maxAliasesForCollections)`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] when limits are invalid, exceeded, or the input is invalid YAML.
    pub fn parse_with_limits(
        input: &str,
        flags: ParseFlags,
        max_nesting_level: i32,
        max_aliases_for_collections: i32,
    ) -> Result<YamlValue, ParseError> {
        Parser::with_symfony_limits(max_nesting_level, max_aliases_for_collections)?.parse(input, flags)
    }

    /// Parses raw bytes as UTF-8 YAML using default [`ParserLimits`].
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if `bytes` is not valid UTF-8 or is not valid YAML.
    pub fn parse_bytes(bytes: &[u8], flags: ParseFlags) -> Result<YamlValue, ParseError> {
        Parser::new().parse_bytes(bytes, flags)
    }

    /// Reads and parses a YAML file using default [`ParserLimits`].
    ///
    /// PHP equivalent: `Yaml::parseFile($filename, $flags = 0)`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if the file does not exist, cannot be read, or contains invalid YAML.
    pub fn parse_file(filename: impl AsRef<Path>, flags: ParseFlags) -> Result<YamlValue, ParseError> {
        Parser::new().parse_file(filename, flags)
    }

    /// Reads and parses a YAML file with explicit nesting and collection-alias limits matching
    /// PHP's `Yaml::parseFile($filename, $flags, $maxNestingLevel, $maxAliasesForCollections)`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if limits are invalid, the file cannot be read, or YAML is invalid.
    pub fn parse_file_with_limits(
        filename: impl AsRef<Path>,
        flags: ParseFlags,
        max_nesting_level: i32,
        max_aliases_for_collections: i32,
    ) -> Result<YamlValue, ParseError> {
        Parser::with_symfony_limits(max_nesting_level, max_aliases_for_collections)?
            .parse_file(filename, flags)
    }

    /// Dumps a [`YamlValue`] to a YAML string.
    ///
    /// PHP equivalent: `Yaml::dump($input, $inline = 2, $indent = 4, $flags = 0)`.
    ///
    /// # Errors
    ///
    /// Returns [`DumpError`] if `indent < 1`, null flags conflict, or dumping fails.
    pub fn dump(input: &YamlValue, inline: i32, indent: i32, flags: DumpFlags) -> Result<String, DumpError> {
        Dumper::new(indent)?.dump(input, inline, 0, flags)
    }
}
