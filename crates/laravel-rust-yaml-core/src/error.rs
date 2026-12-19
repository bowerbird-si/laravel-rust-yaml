//! Error types matching `Symfony\Component\Yaml\Exception\*`.
//!
//! Provenance: ported from `symfony/yaml` v8.2.1 (`MIT`, commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use std::fmt;

use thiserror::Error;

/// Category of a YAML parsing error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// Input bytes are not valid UTF-8.
    InvalidUtf8,
    /// General YAML syntax error.
    Syntax,
    /// Block indentation mismatch.
    Indentation,
    /// Tab character used for block indentation.
    TabIndentation,
    /// Duplicate key in a mapping without an active merge key.
    DuplicateKey,
    /// Alias refers to an anchor that does not exist.
    ReferenceNotFound,
    /// Circular anchor/alias reference detected.
    CircularReference,
    /// Alias encountered while `PARSE_EXCEPTION_ON_ALIAS` is set.
    AliasesDisabled,
    /// Nesting depth exceeded `max_nesting_level`.
    MaxNestingExceeded,
    /// Number of collection aliases exceeded `max_aliases_for_collections`.
    MaxAliasesExceeded,
    /// Cumulative nodes expanded by collection aliases exceeded `max_aliased_nodes`.
    MaxAliasedNodesExceeded,
    /// More bytes were copied for aliases than [`crate::ParserLimits::max_aliased_bytes`] allows.
    MaxAliasedBytesExceeded,
    /// Nested blocks added up to more than [`crate::ParserLimits::max_nested_bytes`] allows.
    MaxNestedBytesExceeded,
    /// Total parsed nodes exceeded `max_nodes`.
    MaxNodesExceeded,
    /// Input byte length exceeded `max_input_bytes`.
    MaxInputBytesExceeded,
    /// Timestamp matched YAML syntax but is not a valid calendar date.
    InvalidDate,
    /// Built-in tag value could not be coerced to the target type.
    InvalidTagValue,
    /// Built-in tag is not implemented.
    UnsupportedTag,
    /// Custom tag encountered without `PARSE_CUSTOM_TAGS`.
    CustomTagsDisabled,
    /// PHP-specific tag encountered while disabled and `PARSE_EXCEPTION_ON_INVALID_TYPE` is set.
    InvalidType,
    /// Complex mapping key (`? `) or flow collection key is not supported.
    ComplexMapping,
    /// Multiple YAML documents (`---` / `...`) in one stream are not supported.
    MultipleDocuments,
    /// Merge key (`<<`) used with a non-mapping value.
    MergeError,
    /// File could not be found or read.
    Io,
    /// Invalid parser configuration argument (such as `max_nesting_level < 1`).
    InvalidArgument,
}

/// Error returned when parsing YAML fails.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Exception\ParseException`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParseError {
    kind: ParseErrorKind,
    raw_message: String,
    parsed_line: i64,
    snippet: Option<String>,
    parsed_file: Option<String>,
}

impl ParseError {
    /// Creates a new parse error with the given kind, raw message, line number, snippet, and file.
    #[must_use]
    pub fn new(
        kind: ParseErrorKind,
        raw_message: impl Into<String>,
        parsed_line: i64,
        snippet: Option<String>,
        parsed_file: Option<String>,
    ) -> Self {
        Self {
            kind,
            raw_message: raw_message.into(),
            parsed_line,
            snippet,
            parsed_file,
        }
    }

    /// Returns the error category.
    #[must_use]
    pub const fn kind(&self) -> ParseErrorKind {
        self.kind
    }

    /// Returns the raw message without file, line, or snippet formatting.
    #[must_use]
    pub fn raw_message(&self) -> &str {
        &self.raw_message
    }

    /// Returns the 1-based line number where the error occurred, or `-1` when unknown.
    ///
    /// PHP equivalent: `ParseException::getParsedLine()`.
    #[must_use]
    pub const fn parsed_line(&self) -> i64 {
        self.parsed_line
    }

    /// Updates the 1-based line number.
    ///
    /// PHP equivalent: `ParseException::setParsedLine()`.
    pub fn set_parsed_line(&mut self, line: i64) {
        self.parsed_line = line;
    }

    /// Returns the source snippet near the error, if available.
    ///
    /// PHP equivalent: `ParseException::getSnippet()`.
    #[must_use]
    pub fn snippet(&self) -> Option<&str> {
        self.snippet.as_deref()
    }

    /// Updates the source snippet near the error.
    ///
    /// PHP equivalent: `ParseException::setSnippet()`.
    pub fn set_snippet(&mut self, snippet: impl Into<String>) {
        self.snippet = Some(snippet.into());
    }

    /// Returns the filename being parsed when the error occurred, if any.
    ///
    /// PHP equivalent: `ParseException::getParsedFile()`.
    #[must_use]
    pub fn parsed_file(&self) -> Option<&str> {
        self.parsed_file.as_deref()
    }

    /// Updates the filename being parsed.
    ///
    /// PHP equivalent: `ParseException::setParsedFile()`.
    pub fn set_parsed_file(&mut self, file: impl Into<String>) {
        self.parsed_file = Some(file.into());
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (base, has_dot) = match self.raw_message.strip_suffix('.') {
            Some(stripped) => (stripped, true),
            None => (self.raw_message.as_str(), false),
        };
        f.write_str(base)?;

        if let Some(file) = &self.parsed_file {
            // Mirrors PHP's json_encode($parsedFile, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE).
            f.write_str(" in ")?;
            write_json_string(f, file)?;
        }

        if self.parsed_line >= 0 {
            write!(f, " at line {}", self.parsed_line)?;
        }

        if let Some(snippet) = &self.snippet
            && !snippet.is_empty()
        {
            write!(f, " (near \"{snippet}\")")?;
        }

        if has_dot {
            f.write_str(".")?;
        }

        Ok(())
    }
}

impl std::error::Error for ParseError {}

fn write_json_string(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    f.write_str("\"")?;
    for ch in s.chars() {
        match ch {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\x08' => f.write_str("\\b")?,
            '\x0c' => f.write_str("\\f")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            c if (c as u32) < 0x20 => write!(f, "\\u{:04x}", c as u32)?,
            c => write!(f, "{c}")?,
        }
    }
    f.write_str("\"")
}

/// Error returned when dumping a YAML value fails.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Exception\DumpException` and `InvalidArgumentException`
/// checks in `Dumper`.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DumpError {
    /// Indentation passed to `Dumper::new` or `Yaml::dump` was less than 1.
    #[error("The indentation must be greater than zero.")]
    InvalidIndentation,
    /// `DUMP_NULL_AS_EMPTY` and `DUMP_NULL_AS_TILDE` were combined.
    #[error("The Yaml::DUMP_NULL_AS_EMPTY and Yaml::DUMP_NULL_AS_TILDE flags cannot be used together.")]
    ConflictingNullFlags,
    /// Unsupported or disabled type encountered with `DUMP_EXCEPTION_ON_INVALID_TYPE`.
    #[error("{0}")]
    UnsupportedType(String),
    /// In-memory value exceeded the maximum dump nesting depth.
    #[error("Maximum dump nesting depth of {0} exceeded.")]
    MaxDepthExceeded(usize),
}

/// Error returned during JSON Schema resolution or validation.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Exception\RuntimeException` in `SchemaValidator`.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SchemaError {
    /// Remote HTTP(S) schema URI rejected because only local schema files are supported.
    #[error("Cannot validate against remote schema \"{0}\": only local schema files are supported.")]
    RemoteSchemaUnsupported(String),
    /// Unresolved or non-local `$ref` reference inside a schema.
    #[error("Unable to validate against schema \"{schema}\": Unresolved reference: {reference}")]
    UnresolvedReference {
        /// Schema path or URI being validated against.
        schema: String,
        /// Target `$ref` that could not be resolved locally.
        reference: String,
    },
    /// Schema file could not be read or parsed as JSON.
    #[error("Unable to validate against schema \"{schema}\": {detail}")]
    InvalidSchema {
        /// Schema path or URI.
        schema: String,
        /// Reason the schema failed to load or parse.
        detail: String,
    },
    /// Parsed YAML value could not be represented in JSON (for example `NaN` or `Infinity`).
    #[error(
        "Unable to convert the content to JSON before validating it against schema \"{schema}\": {detail}"
    )]
    JsonConversion {
        /// Schema path or URI.
        schema: String,
        /// Conversion failure detail.
        detail: String,
    },
}

/// Top-level error enum for YAML operations.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum YamlError {
    /// Parsing failed.
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// Dumping failed.
    #[error(transparent)]
    Dump(#[from] DumpError),
    /// Schema validation failed.
    #[error(transparent)]
    Schema(#[from] SchemaError),
    /// I/O error outside parsing.
    #[error("{0}")]
    Io(String),
}
