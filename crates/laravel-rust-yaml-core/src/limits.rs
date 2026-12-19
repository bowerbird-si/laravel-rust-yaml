//! Parser resource limits and explicit constant/enum resolution.
//!
//! Provenance: limits follow `symfony/yaml` v8.2.1 (`Parser::DEFAULT_MAX_NESTING_LEVEL` and
//! `Parser::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS`) with additional defense-in-depth allocation caps.

use std::collections::HashMap;

use crate::error::{ParseError, ParseErrorKind};
use crate::value::YamlValue;

/// Resource bounds enforced by [`crate::Parser`] on untrusted YAML input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParserLimits {
    /// Maximum nesting depth for block and flow collections.
    ///
    /// PHP equivalent: `Parser::DEFAULT_MAX_NESTING_LEVEL` (`128`).
    pub max_nesting_level: usize,
    /// Maximum number of collection aliases (`*ref` resolving to a sequence or mapping).
    ///
    /// PHP equivalent: `Parser::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS` (`128`).
    pub max_aliases_for_collections: usize,
    /// Maximum cumulative nodes expanded by collection aliases (further capped by
    /// `max_aliases_for_collections.saturating_mul(input.len())` to match `symfony/yaml`).
    pub max_aliased_nodes: usize,
    /// Maximum total parsed nodes across a single YAML document.
    pub max_nodes: usize,
    /// Maximum input size in bytes.
    pub max_input_bytes: usize,
    /// Maximum total size of the nested block texts the parser builds while descending into nested
    /// collections. A block costs its byte length plus 64 bytes per line, the memory its lines take.
    ///
    /// PHP has no such limit: it reads large nested blocks in place.
    pub max_nested_bytes: usize,
    /// Maximum total size of the values copied when aliases (`*name`) are resolved, aliases to
    /// scalars included.
    ///
    /// PHP has no such limit: its arrays are copied only when modified.
    pub max_aliased_bytes: usize,
}

impl ParserLimits {
    /// Default maximum nesting depth (`128`), matching `Parser::DEFAULT_MAX_NESTING_LEVEL`.
    pub const DEFAULT_MAX_NESTING_LEVEL: usize = 128;
    /// Default maximum collection aliases (`128`), matching
    /// `Parser::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS`.
    pub const DEFAULT_MAX_ALIASES_FOR_COLLECTIONS: usize = 128;
    /// Default maximum cumulative expanded alias nodes (`100_000`).
    pub const DEFAULT_MAX_ALIASED_NODES: usize = 100_000;
    /// Default maximum total parsed nodes (`250_000`).
    pub const DEFAULT_MAX_NODES: usize = 250_000;
    /// Default maximum YAML input length (`16 MiB`).
    pub const DEFAULT_MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
    /// Default maximum total size of nested block texts (`128 MiB`).
    pub const DEFAULT_MAX_NESTED_BYTES: usize = 128 * 1024 * 1024;
    /// Default maximum total size of values expanded by aliases (`64 MiB`).
    pub const DEFAULT_MAX_ALIASED_BYTES: usize = 64 * 1024 * 1024;

    /// Weight of one line of a nested block in [`Self::max_nested_bytes`], besides the line's bytes.
    pub(crate) const NESTED_LINE_WEIGHT: usize = 64;

    /// Creates limits with the default security bounds.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_nesting_level: Self::DEFAULT_MAX_NESTING_LEVEL,
            max_aliases_for_collections: Self::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS,
            max_aliased_nodes: Self::DEFAULT_MAX_ALIASED_NODES,
            max_nodes: Self::DEFAULT_MAX_NODES,
            max_input_bytes: Self::DEFAULT_MAX_INPUT_BYTES,
            max_nested_bytes: Self::DEFAULT_MAX_NESTED_BYTES,
            max_aliased_bytes: Self::DEFAULT_MAX_ALIASED_BYTES,
        }
    }

    /// Sets `max_nesting_level`.
    #[must_use]
    pub const fn with_max_nesting_level(mut self, max_nesting_level: usize) -> Self {
        self.max_nesting_level = max_nesting_level;
        self
    }

    /// Sets `max_aliases_for_collections`.
    #[must_use]
    pub const fn with_max_aliases_for_collections(mut self, max_aliases_for_collections: usize) -> Self {
        self.max_aliases_for_collections = max_aliases_for_collections;
        self
    }

    /// Sets `max_aliased_nodes`.
    #[must_use]
    pub const fn with_max_aliased_nodes(mut self, max_aliased_nodes: usize) -> Self {
        self.max_aliased_nodes = max_aliased_nodes;
        self
    }

    /// Sets `max_nodes`.
    #[must_use]
    pub const fn with_max_nodes(mut self, max_nodes: usize) -> Self {
        self.max_nodes = max_nodes;
        self
    }

    /// Sets `max_input_bytes`.
    #[must_use]
    pub const fn with_max_input_bytes(mut self, max_input_bytes: usize) -> Self {
        self.max_input_bytes = max_input_bytes;
        self
    }

    /// Sets `max_nested_bytes`.
    #[must_use]
    pub const fn with_max_nested_bytes(mut self, max_nested_bytes: usize) -> Self {
        self.max_nested_bytes = max_nested_bytes;
        self
    }

    /// Sets `max_aliased_bytes`.
    #[must_use]
    pub const fn with_max_aliased_bytes(mut self, max_aliased_bytes: usize) -> Self {
        self.max_aliased_bytes = max_aliased_bytes;
        self
    }

    /// Validates that limits satisfy Symfony's constructor invariants.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] with [`ParseErrorKind::InvalidArgument`] when
    /// `max_nesting_level == 0`, or when `max_nested_bytes` or `max_aliased_bytes` is `0`.
    pub fn validate(&self) -> Result<(), ParseError> {
        if self.max_nesting_level < 1 {
            return Err(ParseError::new(
                ParseErrorKind::InvalidArgument,
                "The maximum nesting depth must be greater than 0.",
                -1,
                None,
                None,
            ));
        }
        for (name, value) in [
            ("max_nested_bytes", self.max_nested_bytes),
            ("max_aliased_bytes", self.max_aliased_bytes),
        ] {
            if value < 1 {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidArgument,
                    format!("ParserLimits::{name} must be greater than 0."),
                    -1,
                    None,
                    None,
                ));
            }
        }
        Ok(())
    }
}

impl Default for ParserLimits {
    fn default() -> Self {
        Self::new()
    }
}

/// Explicit allowlist mapping `!php/const` and `!php/enum` names to [`YamlValue`] values.
///
/// Rust has no PHP global constant table or PHP enum reflection. When [`crate::ParseFlags::CONSTANT`]
/// is enabled, the parser consults only the entries explicitly registered in this resolver.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConstantResolver {
    constants: HashMap<String, YamlValue>,
    enums: HashMap<String, YamlValue>,
    enum_cases: HashMap<String, Vec<YamlValue>>,
    backed_enum_values: HashMap<String, YamlValue>,
}

impl ConstantResolver {
    /// Creates an empty resolver with no constants or enums registered.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a constant accessible through `!php/const NAME`.
    pub fn define_constant(&mut self, name: impl Into<String>, value: YamlValue) -> &mut Self {
        self.constants.insert(name.into(), value);
        self
    }

    /// Registers a unit enum case accessible through `!php/enum Enum::Case`.
    pub fn define_unit_enum_case(
        &mut self,
        enum_name: impl Into<String>,
        case_name: impl Into<String>,
        value: YamlValue,
    ) -> &mut Self {
        let enum_name = enum_name.into();
        let full = format!("{enum_name}::{}", case_name.into());
        self.enums.insert(full, value.clone());
        self.enum_cases.entry(enum_name).or_default().push(value);
        self
    }

    /// Registers a backed enum case accessible through `!php/enum Enum::Case` and
    /// `!php/enum Enum::Case->value`.
    pub fn define_backed_enum_case(
        &mut self,
        enum_name: impl Into<String>,
        case_name: impl Into<String>,
        case_value: YamlValue,
        backed_value: YamlValue,
    ) -> &mut Self {
        let enum_name = enum_name.into();
        let full = format!("{enum_name}::{}", case_name.into());
        self.enums.insert(full.clone(), case_value.clone());
        self.backed_enum_values.insert(full, backed_value);
        self.enum_cases.entry(enum_name).or_default().push(case_value);
        self
    }

    /// Looks up a constant by exact name.
    #[must_use]
    pub fn get_constant(&self, name: &str) -> Option<&YamlValue> {
        self.constants.get(name)
    }

    /// Returns whether an enum type name has been registered.
    #[must_use]
    pub fn has_enum(&self, enum_name: &str) -> bool {
        self.enum_cases.contains_key(enum_name)
    }

    /// Returns all registered cases for an enum type name.
    #[must_use]
    pub fn get_enum_cases(&self, enum_name: &str) -> Option<&[YamlValue]> {
        self.enum_cases.get(enum_name).map(Vec::as_slice)
    }

    /// Looks up a specific enum case (`Enum::Case`).
    #[must_use]
    pub fn get_enum_case(&self, full_name: &str) -> Option<&YamlValue> {
        self.enums.get(full_name)
    }

    /// Looks up the backed value of an enum case (`Enum::Case->value`).
    #[must_use]
    pub fn get_backed_enum_value(&self, full_name: &str) -> Option<&YamlValue> {
        self.backed_enum_values.get(full_name)
    }
}
