//! Internal parser state tracking nesting depth, alias expansion, and total node counts.
//!
//! Provenance: ported from `Symfony\Component\Yaml\ParserState` in `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`), extended with total-node bounds.

use std::collections::HashMap;

use crate::error::{ParseError, ParseErrorKind};
use crate::limits::{ConstantResolver, ParserLimits};
use crate::value::YamlValue;

/// Mutable parsing state shared across block and inline parser frames.
#[derive(Debug)]
pub(crate) struct ParserState<'a> {
    pub(crate) limits: ParserLimits,
    pub(crate) current_nesting_level: usize,
    pub(crate) collection_alias_count: usize,
    pub(crate) aliases_enabled: bool,
    pub(crate) max_aliased_node_count: usize,
    pub(crate) aliased_node_count: usize,
    pub(crate) aliased_byte_count: usize,
    pub(crate) node_count: usize,
    pub(crate) nested_byte_count: usize,
    pub(crate) anchor_node_counts: HashMap<String, usize>,
    pub(crate) parsed_line_number: i64,
    pub(crate) parsed_filename: Option<String>,
    pub(crate) constants: &'a ConstantResolver,
}

impl<'a> ParserState<'a> {
    pub(crate) fn new(
        limits: ParserLimits,
        input_len: usize,
        aliases_enabled: bool,
        parsed_filename: Option<String>,
        constants: &'a ConstantResolver,
    ) -> Self {
        let php_cap = limits.max_aliases_for_collections.saturating_mul(input_len);
        let max_aliased_node_count = limits.max_aliased_nodes.min(php_cap);
        Self {
            limits,
            current_nesting_level: 0,
            collection_alias_count: 0,
            aliases_enabled,
            max_aliased_node_count,
            aliased_node_count: 0,
            aliased_byte_count: 0,
            node_count: 0,
            nested_byte_count: 0,
            anchor_node_counts: HashMap::new(),
            parsed_line_number: -1,
            parsed_filename,
            constants,
        }
    }

    pub(crate) fn enter_nesting_level(&mut self, line: i64, snippet: Option<&str>) -> Result<(), ParseError> {
        self.current_nesting_level = self.current_nesting_level.saturating_add(1);
        if self.current_nesting_level > self.limits.max_nesting_level {
            self.current_nesting_level = self.current_nesting_level.saturating_sub(1);
            return Err(ParseError::new(
                ParseErrorKind::MaxNestingExceeded,
                format!(
                    "Maximum nesting depth of {} exceeded.",
                    self.limits.max_nesting_level
                ),
                line,
                snippet.map(str::to_owned),
                self.parsed_filename.clone(),
            ));
        }
        Ok(())
    }

    pub(crate) fn leave_nesting_level(&mut self) {
        self.current_nesting_level = self.current_nesting_level.saturating_sub(1);
    }

    pub(crate) fn add_nodes(
        &mut self,
        count: usize,
        line: i64,
        snippet: Option<String>,
    ) -> Result<(), ParseError> {
        self.node_count = self.node_count.saturating_add(count);
        if self.node_count > self.limits.max_nodes {
            return Err(ParseError::new(
                ParseErrorKind::MaxNodesExceeded,
                format!(
                    "Maximum number of YAML nodes ({}) exceeded.",
                    self.limits.max_nodes
                ),
                line,
                snippet,
                self.parsed_filename.clone(),
            ));
        }
        Ok(())
    }

    /// Charges a nested block against [`ParserLimits::max_nested_bytes`], before the parser splits it
    /// into lines and descends into it.
    pub(crate) fn add_nested_block(
        &mut self,
        bytes: usize,
        lines: usize,
        line: i64,
        snippet: Option<&str>,
    ) -> Result<(), ParseError> {
        self.nested_byte_count = self
            .nested_byte_count
            .saturating_add(bytes.saturating_add(lines.saturating_mul(ParserLimits::NESTED_LINE_WEIGHT)));
        if self.nested_byte_count > self.limits.max_nested_bytes {
            return Err(ParseError::new(
                ParseErrorKind::MaxNestedBytesExceeded,
                format!(
                    "Maximum number of nested block bytes ({}) exceeded. Raise `ParserLimits::max_nested_bytes` to parse a larger or more deeply nested document.",
                    self.limits.max_nested_bytes
                ),
                line,
                snippet.map(str::to_owned),
                self.parsed_filename.clone(),
            ));
        }
        Ok(())
    }

    /// Counts an alias before its value is copied, and checks every alias limit.
    ///
    /// PHP equivalent: `ParserState::countAlias()`. PHP does not bound the memory an alias expands
    /// to: its arrays are copied only when modified. Here the copy is charged against
    /// [`ParserLimits::max_aliased_bytes`], for scalars as well as for collections.
    pub(crate) fn count_alias(
        &mut self,
        name: &str,
        ref_value: &YamlValue,
        line: i64,
        snippet: Option<String>,
    ) -> Result<(), ParseError> {
        if !self.aliases_enabled {
            return Err(ParseError::new(
                ParseErrorKind::AliasesDisabled,
                "Aliases are disabled.",
                line,
                snippet,
                self.parsed_filename.clone(),
            ));
        }

        let inner = match ref_value {
            YamlValue::Tagged(tagged) => tagged.value(),
            other => other,
        };

        // PHP leaves aliases to scalars uncounted; the copy is still charged to the byte limit.
        if !inner.is_collection() {
            return self.add_aliased_bytes(ref_value, line, snippet);
        }

        self.collection_alias_count = self.collection_alias_count.saturating_add(1);
        if self.collection_alias_count > self.limits.max_aliases_for_collections {
            return Err(ParseError::new(
                ParseErrorKind::MaxAliasesExceeded,
                format!(
                    "Maximum number of collection aliases ({}) exceeded. This limit can be increased via the Parser constructor.",
                    self.limits.max_aliases_for_collections
                ),
                line,
                snippet,
                self.parsed_filename.clone(),
            ));
        }

        let node_count = self.anchor_node_counts.get(name).copied().unwrap_or(0);
        self.aliased_node_count = self.aliased_node_count.saturating_add(node_count);
        if self.aliased_node_count > self.max_aliased_node_count {
            return Err(ParseError::new(
                ParseErrorKind::MaxAliasedNodesExceeded,
                format!(
                    "Maximum number of nodes expanded by collection aliases ({}) exceeded. This limit can be increased via the Parser constructor.",
                    self.max_aliased_node_count
                ),
                line,
                snippet,
                self.parsed_filename.clone(),
            ));
        }

        // The alias is about to be copied whole, tag included.
        self.add_aliased_bytes(ref_value, line, snippet.clone())?;
        self.add_nodes(node_count, line, snippet)
    }

    fn add_aliased_bytes(
        &mut self,
        value: &YamlValue,
        line: i64,
        snippet: Option<String>,
    ) -> Result<(), ParseError> {
        self.aliased_byte_count = self.aliased_byte_count.saturating_add(value.approx_bytes());
        if self.aliased_byte_count > self.limits.max_aliased_bytes {
            return Err(ParseError::new(
                ParseErrorKind::MaxAliasedBytesExceeded,
                format!(
                    "Maximum number of bytes expanded by aliases ({}) exceeded. Raise `ParserLimits::max_aliased_bytes` to resolve more or larger aliases.",
                    self.limits.max_aliased_bytes
                ),
                line,
                snippet,
                self.parsed_filename.clone(),
            ));
        }
        Ok(())
    }
}
