//! Block YAML parser matching `Symfony\Component\Yaml\Parser`.
//!
//! Provenance: ported from `Symfony\Component\Yaml\Parser` in `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`), with additional input-size and total-node
//! security bounds.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::error::{ParseError, ParseErrorKind};
use crate::flags::ParseFlags;
use crate::inline;
use crate::limits::{ConstantResolver, ParserLimits};
use crate::state::ParserState;
use crate::value::{TaggedValue, YamlKey, YamlMapping, YamlValue};

/// Block and inline YAML parser with configurable nesting, alias, and allocation bounds.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Parser`.
#[derive(Debug, Clone)]
pub struct Parser {
    limits: ParserLimits,
    constants: ConstantResolver,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    /// Default maximum nesting depth (`128`), matching `Parser::DEFAULT_MAX_NESTING_LEVEL`.
    pub const DEFAULT_MAX_NESTING_LEVEL: usize = ParserLimits::DEFAULT_MAX_NESTING_LEVEL;
    /// Default maximum collection aliases (`128`), matching
    /// `Parser::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS`.
    pub const DEFAULT_MAX_ALIASES_FOR_COLLECTIONS: usize = ParserLimits::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS;

    /// Creates a new parser with default [`ParserLimits`] and an empty [`ConstantResolver`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            limits: ParserLimits::new(),
            constants: ConstantResolver::new(),
        }
    }

    /// Creates a new parser matching PHP's `Parser::__construct($maxNestingLevel, $maxAliasesForCollections)`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] with [`ParseErrorKind::InvalidArgument`] if `max_nesting_level < 1`
    /// or `max_aliases_for_collections < 0`.
    pub fn with_symfony_limits(
        max_nesting_level: i32,
        max_aliases_for_collections: i32,
    ) -> Result<Self, ParseError> {
        if max_nesting_level < 1 {
            return Err(ParseError::new(
                ParseErrorKind::InvalidArgument,
                "The maximum nesting depth must be greater than 0.",
                -1,
                None,
                None,
            ));
        }
        if max_aliases_for_collections < 0 {
            return Err(ParseError::new(
                ParseErrorKind::InvalidArgument,
                "The maximum number of collection aliases must be greater than or equal to 0.",
                -1,
                None,
                None,
            ));
        }
        Ok(Self {
            limits: ParserLimits::new()
                .with_max_nesting_level(max_nesting_level as usize)
                .with_max_aliases_for_collections(max_aliases_for_collections as usize),
            constants: ConstantResolver::new(),
        })
    }

    /// Creates a new parser with explicit [`ParserLimits`].
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if `limits.validate()` fails.
    pub fn with_limits(limits: ParserLimits) -> Result<Self, ParseError> {
        limits.validate()?;
        Ok(Self {
            limits,
            constants: ConstantResolver::new(),
        })
    }

    /// Attaches a [`ConstantResolver`] used when [`ParseFlags::CONSTANT`] is enabled.
    #[must_use]
    pub fn with_constants(mut self, constants: ConstantResolver) -> Self {
        self.constants = constants;
        self
    }

    /// Returns the parser's configured [`ParserLimits`].
    #[must_use]
    pub const fn limits(&self) -> ParserLimits {
        self.limits
    }

    /// Parses raw bytes as UTF-8 YAML, matching PHP's UTF-8 validation check in `Parser::parse()`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] with [`ParseErrorKind::InvalidUtf8`] if `bytes` is not valid UTF-8,
    /// or any YAML parsing error.
    pub fn parse_bytes(&self, bytes: &[u8], flags: ParseFlags) -> Result<YamlValue, ParseError> {
        let input = std::str::from_utf8(bytes).map_err(|_| {
            ParseError::new(
                ParseErrorKind::InvalidUtf8,
                "The YAML value does not appear to be valid UTF-8.",
                -1,
                None,
                None,
            )
        })?;
        self.parse_internal(input, flags, None)
    }

    /// Parses a UTF-8 YAML string into a [`YamlValue`].
    ///
    /// PHP equivalent: `Parser::parse($value, $flags = 0)`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] when the YAML document is invalid or violates configured limits.
    pub fn parse(&self, value: &str, flags: ParseFlags) -> Result<YamlValue, ParseError> {
        self.parse_internal(value, flags, None)
    }

    /// Reads and parses a YAML file from disk.
    ///
    /// PHP equivalent: `Parser::parseFile($filename, $flags = 0)`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if the file does not exist, cannot be read, exceeds
    /// `max_input_bytes`, contains invalid UTF-8, or contains invalid YAML.
    pub fn parse_file(&self, filename: impl AsRef<Path>, flags: ParseFlags) -> Result<YamlValue, ParseError> {
        let path = filename.as_ref();
        let display_name = path.to_string_lossy().into_owned();
        let metadata = match fs::metadata(path) {
            Ok(meta) if meta.is_file() => meta,
            _ => {
                return Err(ParseError::new(
                    ParseErrorKind::Io,
                    format!("File \"{display_name}\" does not exist."),
                    -1,
                    None,
                    None,
                ));
            }
        };

        if metadata.len() > self.limits.max_input_bytes as u64 {
            return Err(oversized_input_stream(
                self.limits.max_input_bytes,
                Some(display_name),
            ));
        }

        let bytes = fs::read(path).map_err(|_| {
            ParseError::new(
                ParseErrorKind::Io,
                format!("File \"{display_name}\" cannot be read."),
                -1,
                None,
                None,
            )
        })?;

        let input = std::str::from_utf8(&bytes).map_err(|_| {
            ParseError::new(
                ParseErrorKind::InvalidUtf8,
                "The YAML value does not appear to be valid UTF-8.",
                -1,
                None,
                Some(display_name.clone()),
            )
        })?;

        self.parse_internal(input, flags, Some(display_name))
    }

    pub(crate) fn parse_internal(
        &self,
        value: &str,
        flags: ParseFlags,
        filename: Option<String>,
    ) -> Result<YamlValue, ParseError> {
        self.limits.validate()?;
        if value.len() > self.limits.max_input_bytes {
            return Err(oversized_input(
                value.len(),
                self.limits.max_input_bytes,
                filename,
            ));
        }

        let aliases_enabled = !flags.contains(ParseFlags::EXCEPTION_ON_ALIAS);
        let mut state = ParserState::new(
            self.limits,
            value.len(),
            aliases_enabled,
            filename,
            &self.constants,
        );
        let mut refs: HashMap<String, YamlValue> = HashMap::new();
        let mut frame = BlockParser::new(0, None, Vec::new(), Vec::new());
        let (cleaned, marker) = frame.cleanup(value, &state)?;
        frame.lines = cleaned.split('\n').collect();
        frame.do_parse(marker, flags, &mut refs, &mut state)
    }
}

/// The error for input of `len` bytes, which is past the limit.
pub(crate) fn oversized_input(len: usize, limit: usize, filename: Option<String>) -> ParseError {
    ParseError::new(
        ParseErrorKind::MaxInputBytesExceeded,
        format!("YAML input size ({len} bytes) exceeds maximum allowed limit of {limit} bytes."),
        -1,
        None,
        filename,
    )
}

/// The error for a file or stream that has more than `limit` bytes and was not read past the limit.
pub(crate) fn oversized_input_stream(limit: usize, filename: Option<String>) -> ParseError {
    ParseError::new(
        ParseErrorKind::MaxInputBytesExceeded,
        format!("YAML input size exceeds maximum allowed limit of {limit} bytes."),
        -1,
        None,
        filename,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockContext {
    Sequence,
    Mapping,
}

struct BlockParser<'a> {
    offset: usize,
    total_number_of_lines: Option<usize>,
    lines: Vec<&'a str>,
    current_line_nb: isize,
    current_line: &'a str,
    skipped_line_numbers: Vec<usize>,
    refs_being_parsed: Vec<String>,
}

impl<'a> BlockParser<'a> {
    fn new(
        offset: usize,
        total_number_of_lines: Option<usize>,
        skipped_line_numbers: Vec<usize>,
        refs_being_parsed: Vec<String>,
    ) -> Self {
        Self {
            offset,
            total_number_of_lines,
            lines: Vec::new(),
            current_line_nb: -1,
            current_line: "",
            skipped_line_numbers,
            refs_being_parsed,
        }
    }

    fn do_parse(
        &mut self,
        has_content_on_start_marker_line: bool,
        flags: ParseFlags,
        refs: &mut HashMap<String, YamlValue>,
        state: &mut ParserState<'_>,
    ) -> Result<YamlValue, ParseError> {
        let is_root_node = self.total_number_of_lines.is_none();
        let num_lines = self.lines.len();
        if self.total_number_of_lines.is_none() {
            self.total_number_of_lines = Some(self.offset + num_lines);
        }

        if !self.move_to_next_line() {
            return Ok(YamlValue::Null);
        }

        while self.is_current_line_empty() {
            if !self.move_to_next_line() {
                return Ok(YamlValue::Null);
            }
        }

        // Root block scalar (`|` or `>` optionally tagged)
        let rtrimmed_first = trim_end_php(self.current_line);
        if is_root_node
            && parse_block_scalar_header(rtrimmed_first).is_some()
            && (self.is_next_line_indented() || !self.has_later_content_line())
        {
            return self.parse_root_block_scalar(flags, refs, state);
        }

        // Resolves leading block tag on its own line
        let leading_tag = self.get_line_tag(self.current_line, flags, false, state)?;
        if leading_tag.is_some() {
            loop {
                if !self.move_to_next_line() {
                    if let Some(tag) = leading_tag {
                        return Ok(YamlValue::Tagged(Box::new(TaggedValue::new(
                            tag,
                            YamlValue::String(String::new()),
                        ))));
                    }
                    return Ok(YamlValue::Null);
                }
                if !self.is_current_line_empty() {
                    break;
                }
            }
        }

        let mut context: Option<BlockContext> = None;
        let mut charged = 0;
        let mut seq_data: Vec<YamlValue> = Vec::new();
        let mut map_data = if flags.contains(ParseFlags::OBJECT_FOR_MAP) {
            YamlMapping::new_object()
        } else {
            YamlMapping::new()
        };
        let mut allow_overwrite = false;

        loop {
            if self.is_current_line_empty()
                || (self.current_line.starts_with(' ')
                    && self.current_line.trim_matches([' ', '\t']).is_empty())
            {
                if !self.move_to_next_line() {
                    break;
                }
                continue;
            }

            if self.current_line.starts_with('\t') {
                return Err(ParseError::new(
                    ParseErrorKind::TabIndentation,
                    "A YAML file cannot contain tabs as indentation.",
                    self.real_current_line_nb() + 1,
                    Some(self.current_line.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }

            state.parsed_line_number = self.real_current_line_nb();

            let mut is_ref: Option<String> = None;
            let mut merge_node = false;
            let node_count_before = state.node_count;

            let rtrimmed_line = trim_end_php(self.current_line);
            if let Some(seq_match) = match_sequence_line(rtrimmed_line) {
                if context == Some(BlockContext::Mapping) {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "You cannot define a sequence item when in a mapping.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
                context = Some(BlockContext::Sequence);

                if has_content_on_start_marker_line && self.current_line_nb == 0 {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "A block collection cannot start on the line of the document start marker (---).",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }

                let mut val_opt = seq_match.value;
                if let Some(ref v) = val_opt
                    && v.starts_with('!')
                {
                    val_opt = Some(move_anchor_before_tag(v));
                }

                if let Some(ref v) = val_opt
                    && let Some((anchor, rest)) = match_reference_prefix(v)
                {
                    is_ref = Some(anchor.clone());
                    self.refs_being_parsed.push(anchor);
                    val_opt = Some(rest);
                }

                if let Some(ref v) = val_opt
                    && v.starts_with("? ")
                {
                    return Err(ParseError::new(
                        ParseErrorKind::ComplexMapping,
                        "Complex mappings are not supported.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        None,
                    ));
                }

                let item = if let Some(ref v) = val_opt
                    && v.trim_start_matches(' ').starts_with('-')
                {
                    // Nested sequence starting on the same line: `- - a`
                    let start_line_nb = self.real_current_line_nb() as usize;
                    let seq_indent = seq_match.lead_spaces.len() + 1;
                    let mut seq_yaml = vec![&self.current_line[seq_indent..]];
                    let embed = self.get_next_embed_block(Some(seq_indent), true, state)?;
                    if start_line_nb != self.real_current_line_nb() as usize {
                        seq_yaml.extend(embed);
                    }
                    self.parse_block(start_line_nb, seq_yaml, flags, refs, state)?
                } else if val_opt.is_none()
                    || val_opt.as_deref().is_some_and(|v| {
                        v.trim_matches(' ').is_empty() || v.trim_start_matches(' ').starts_with('#')
                    })
                {
                    let next_offset = (self.real_current_line_nb() + 1) as usize;
                    let embed = self.get_next_embed_block(None, true, state)?;
                    self.parse_block(next_offset, embed, flags, refs, state)?
                } else if let Some(ref v) = val_opt
                    && let Some(sub_tag) = self.get_line_tag(v.trim_start_matches(' '), flags, true, state)?
                {
                    let next_offset = (self.real_current_line_nb() + 1) as usize;
                    let embed = self.get_next_embed_block(None, true, state)?;
                    let inner = self.parse_block(next_offset, embed, flags, refs, state)?;
                    YamlValue::Tagged(Box::new(TaggedValue::new(sub_tag, inner)))
                } else if let Some(ref v) = val_opt
                    && parse_tagged_block_scalar_header(v).is_some()
                {
                    self.parse_value(v, flags, Some(BlockContext::Sequence), refs, state)?
                } else if let Some(ref v) = val_opt {
                    let trimmed_tag = trim_leading_tag(v);
                    let looks_like_mapping = !seq_match.lead_spaces.is_empty()
                        && (v.starts_with('!') || match_compact_mapping_in_seq(trimmed_tag));
                    if looks_like_mapping {
                        let start_line_nb = self.real_current_line_nb() as usize;
                        let mut block = vec![v.as_str()];
                        if self.is_next_line_indented() || self.is_next_line_in_block_scalar(v) {
                            let child_indent =
                                self.current_line_indentation() + seq_match.lead_spaces.len() + 1;
                            let embed = self.get_next_embed_block(Some(child_indent), false, state)?;
                            block.extend(embed);
                        }
                        self.parse_block(start_line_nb, block, flags, refs, state)?
                    } else {
                        self.parse_value(v, flags, Some(BlockContext::Sequence), refs, state)?
                    }
                } else {
                    YamlValue::Null
                };

                seq_data.push(item);

                if let Some(ref_name) = is_ref {
                    if let Some(last) = seq_data.last() {
                        refs.insert(ref_name.clone(), last.clone());
                    }
                    state
                        .anchor_node_counts
                        .insert(ref_name, state.node_count.saturating_sub(node_count_before));
                    self.refs_being_parsed.pop();
                }
            } else if let Some(map_match) = match_mapping_line(rtrimmed_line) {
                if context == Some(BlockContext::Sequence) {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "You cannot define a mapping item when in a sequence.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
                context = Some(BlockContext::Mapping);

                if has_content_on_start_marker_line && self.current_line_nb == 0 {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "A block collection cannot start on the line of the document start marker (---).",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }

                let mut val_opt = map_match.value;
                if let Some(ref v) = val_opt
                    && v.starts_with('!')
                {
                    val_opt = Some(move_anchor_before_tag(v));
                }

                let raw_key_str = map_match.key;
                let parsed_key_val = if raw_key_str.starts_with('*') {
                    self.parse_value(&raw_key_str, flags, Some(BlockContext::Mapping), refs, state)
                } else {
                    let mut i = 0;
                    let mut is_q = false;
                    let key_flags = flags & ParseFlags::DATETIME_AS_STRING;
                    inline::parse_scalar(
                        &raw_key_str,
                        key_flags,
                        None,
                        &mut i,
                        true,
                        refs,
                        &mut is_q,
                        state,
                    )
                }
                .map_err(|mut e| {
                    e.set_parsed_line(self.real_current_line_nb() + 1);
                    e.set_snippet(self.current_line.to_owned());
                    e
                })?;

                let key = inline::value_to_mapping_key(parsed_key_val, self.current_line, state)?;

                if flags.contains(ParseFlags::OBJECT_FOR_MAP)
                    && let YamlKey::String(ref ks) = key
                    && ks.starts_with('\0')
                {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "Mapping keys starting with a NUL byte are not supported with the \"Yaml::PARSE_OBJECT_FOR_MAP\" flag.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }

                let is_merge_key = trim_end_php(&raw_key_str) == "<<";
                let merge_ref_anchor = if is_merge_key {
                    val_opt.as_deref().and_then(match_anchor_name_only)
                } else {
                    None
                };

                if is_merge_key && merge_ref_anchor.is_none() {
                    merge_node = true;
                    allow_overwrite = true;
                    if let Some(ref v) = val_opt
                        && let Some(after_star) = v.strip_prefix('*')
                    {
                        let ref_name = inline::strip_inline_comment(trim_end_php(after_star));
                        let Some(ref_val) = refs.get(ref_name) else {
                            if let Some(pos) = self.refs_being_parsed.iter().position(|r| r == ref_name) {
                                let mut cycle: Vec<&str> =
                                    self.refs_being_parsed[pos..].iter().map(String::as_str).collect();
                                cycle.push(ref_name);
                                return Err(ParseError::new(
                                    ParseErrorKind::CircularReference,
                                    format!(
                                        "Circular reference [{}] detected for reference \"{ref_name}\".",
                                        cycle.join(", ")
                                    ),
                                    self.real_current_line_nb() + 1,
                                    Some(self.current_line.to_owned()),
                                    state.parsed_filename.clone(),
                                ));
                            }
                            return Err(ParseError::new(
                                ParseErrorKind::ReferenceNotFound,
                                format!("Reference \"{ref_name}\" does not exist."),
                                self.real_current_line_nb() + 1,
                                Some(self.current_line.to_owned()),
                                state.parsed_filename.clone(),
                            ));
                        };

                        state.count_alias(
                            ref_name,
                            ref_val,
                            self.real_current_line_nb() + 1,
                            Some(self.current_line.to_owned()),
                        )?;

                        // The merge copies the entries; that copy is what the byte limit measures.
                        match ref_val {
                            YamlValue::Mapping(m) => map_data.merge_missing(m),
                            YamlValue::Sequence(s) if s.is_empty() => {}
                            _ => {
                                return Err(ParseError::new(
                                    ParseErrorKind::MergeError,
                                    "YAML merge keys used with a scalar value instead of an array.",
                                    self.real_current_line_nb() + 1,
                                    Some(self.current_line.to_owned()),
                                    state.parsed_filename.clone(),
                                ));
                            }
                        }
                    } else {
                        let start_line_nb = self.real_current_line_nb() as usize;
                        let merge_src = match val_opt {
                            Some(ref v) if !v.is_empty() => vec![v.as_str()],
                            _ => self.get_next_embed_block(None, false, state)?,
                        };
                        let sequence_merge = starts_with_sequence_marker(&merge_src);
                        let parsed = if val_opt
                            .as_deref()
                            .is_some_and(|v| v.starts_with('{') || v.starts_with('['))
                        {
                            self.parse_value(merge_src[0], flags, Some(BlockContext::Mapping), refs, state)?
                        } else {
                            self.parse_block(start_line_nb + 1, merge_src, flags, refs, state)?
                        };

                        if sequence_merge {
                            match parsed {
                                YamlValue::Sequence(items) => {
                                    for item in items {
                                        match item {
                                            YamlValue::Mapping(m) => map_data.merge_missing(&m),
                                            YamlValue::Sequence(s) if s.is_empty() => {}
                                            _ => {
                                                return Err(ParseError::new(
                                                    ParseErrorKind::MergeError,
                                                    "Merge items must be arrays.",
                                                    self.real_current_line_nb() + 1,
                                                    None,
                                                    state.parsed_filename.clone(),
                                                ));
                                            }
                                        }
                                    }
                                }
                                _ => {
                                    return Err(ParseError::new(
                                        ParseErrorKind::MergeError,
                                        "YAML merge keys used with a scalar value instead of an array.",
                                        self.real_current_line_nb() + 1,
                                        Some(self.current_line.to_owned()),
                                        state.parsed_filename.clone(),
                                    ));
                                }
                            }
                        } else {
                            match parsed {
                                YamlValue::Mapping(m) => map_data.merge_missing(&m),
                                YamlValue::Sequence(s) if s.is_empty() => {}
                                _ => {
                                    return Err(ParseError::new(
                                        ParseErrorKind::MergeError,
                                        "YAML merge keys used with a scalar value instead of an array.",
                                        self.real_current_line_nb() + 1,
                                        Some(self.current_line.to_owned()),
                                        state.parsed_filename.clone(),
                                    ));
                                }
                            }
                        }
                    }
                } else if !is_merge_key
                    && let Some(ref v) = val_opt
                    && let Some((anchor, rest)) = match_reference_prefix(v)
                {
                    is_ref = Some(anchor.clone());
                    self.refs_being_parsed.push(anchor);
                    val_opt = Some(rest);
                }

                let mut sub_tag: Option<String> = None;
                let value_is_block_or_empty = !merge_node
                    && (val_opt.is_none()
                        || val_opt.as_deref() == Some("")
                        || val_opt.as_deref().is_some_and(|v| v.starts_with('#'))
                        || {
                            if let Some(ref v) = val_opt {
                                sub_tag = self.get_line_tag(v, flags, true, state)?;
                                sub_tag.is_some()
                            } else {
                                false
                            }
                        }
                        || is_merge_key);

                if merge_node {
                    // Already merged above.
                } else if value_is_block_or_empty {
                    if !self.is_next_line_indented() && !self.is_next_line_unindented_collection() {
                        if !allow_overwrite && map_data.contains_key(&key) {
                            return Err(ParseError::new(
                                ParseErrorKind::DuplicateKey,
                                format!("Duplicate key \"{key}\" detected."),
                                self.real_current_line_nb() + 1,
                                Some(self.current_line.to_owned()),
                                None,
                            ));
                        }
                        let val = match sub_tag {
                            Some(t) => YamlValue::Tagged(Box::new(TaggedValue::new(
                                t,
                                YamlValue::String(String::new()),
                            ))),
                            None => YamlValue::Null,
                        };
                        map_data.insert(key.clone(), val);
                    } else {
                        let key_line_nb = self.real_current_line_nb();
                        let next_offset = (key_line_nb + 1) as usize;
                        let embed = self.get_next_embed_block(None, false, state)?;
                        let parsed = self.parse_block(next_offset, embed, flags, refs, state)?;
                        if is_merge_key {
                            if let Some(ref anchor) = merge_ref_anchor {
                                refs.insert(anchor.clone(), parsed.clone());
                                state.anchor_node_counts.insert(
                                    anchor.clone(),
                                    state.node_count.saturating_sub(node_count_before),
                                );
                            }
                            match parsed {
                                YamlValue::Mapping(m) => map_data.merge_missing(&m),
                                YamlValue::Sequence(s) if s.is_empty() => {}
                                _ => {
                                    return Err(ParseError::new(
                                        ParseErrorKind::MergeError,
                                        "YAML merge keys used with a scalar value instead of an array.",
                                        key_line_nb + 1,
                                        Some(self.current_line.to_owned()),
                                        state.parsed_filename.clone(),
                                    ));
                                }
                            }
                        } else {
                            if !allow_overwrite && map_data.contains_key(&key) {
                                return Err(ParseError::new(
                                    ParseErrorKind::DuplicateKey,
                                    format!("Duplicate key \"{key}\" detected."),
                                    key_line_nb + 1,
                                    Some(self.current_line.to_owned()),
                                    None,
                                ));
                            }
                            let val = match sub_tag {
                                Some(t) => YamlValue::Tagged(Box::new(TaggedValue::new(t, parsed))),
                                None => parsed,
                            };
                            map_data.insert(key.clone(), val);
                        }
                    }
                } else {
                    let raw_val = val_opt.as_deref().unwrap_or("");
                    let parsed = self.parse_value(
                        trim_end_php(raw_val),
                        flags,
                        Some(BlockContext::Mapping),
                        refs,
                        state,
                    )?;
                    if !allow_overwrite && map_data.contains_key(&key) {
                        return Err(ParseError::new(
                            ParseErrorKind::DuplicateKey,
                            format!("Duplicate key \"{key}\" detected."),
                            self.real_current_line_nb() + 1,
                            Some(self.current_line.to_owned()),
                            None,
                        ));
                    }
                    map_data.insert(key.clone(), parsed);
                }

                if let Some(ref_name) = is_ref {
                    if let Some(stored) = map_data.get(&key) {
                        refs.insert(ref_name.clone(), stored.clone());
                    }
                    state
                        .anchor_node_counts
                        .insert(ref_name, state.node_count.saturating_sub(node_count_before));
                    self.refs_being_parsed.pop();
                }
            } else if self.current_line.starts_with('"') || self.current_line.starts_with('\'') {
                if context.is_some() {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "Unable to parse.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
                let mut cursor = 0;
                let quoted = self
                    .lex_inline_quoted_string(&mut cursor, state)
                    .map_err(|mut e| {
                        e.set_parsed_line(self.real_current_line_nb() + 1);
                        e.set_snippet(self.current_line.to_owned());
                        e
                    })?;
                return inline::parse_inline(&quoted, flags, refs, state).map_err(|mut e| {
                    e.set_parsed_line(self.real_current_line_nb() + 1);
                    e.set_snippet(self.current_line.to_owned());
                    e
                });
            } else if self.current_line.starts_with('{') {
                if context.is_some() {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "Unable to parse.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
                let mut cursor = 0;
                let lexed = self
                    .lex_inline_structure(&mut cursor, b'}', true, state)
                    .map_err(|mut e| {
                        e.set_parsed_line(self.real_current_line_nb() + 1);
                        e.set_snippet(self.current_line.to_owned());
                        e
                    })?;
                let parsed = inline::parse_inline(&lexed, flags, refs, state).map_err(|mut e| {
                    e.set_parsed_line(self.real_current_line_nb() + 1);
                    e.set_snippet(self.current_line.to_owned());
                    e
                })?;
                while self.move_to_next_line() {
                    if !self.is_current_line_empty() {
                        return Err(ParseError::new(
                            ParseErrorKind::Syntax,
                            "Unable to parse.",
                            self.real_current_line_nb() + 1,
                            Some(self.current_line.to_owned()),
                            state.parsed_filename.clone(),
                        ));
                    }
                }
                return Ok(parsed);
            } else if self.current_line.starts_with('[') {
                if context.is_some() {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "Unable to parse.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
                let mut cursor = 0;
                let lexed = self
                    .lex_inline_structure(&mut cursor, b']', true, state)
                    .map_err(|mut e| {
                        e.set_parsed_line(self.real_current_line_nb() + 1);
                        e.set_snippet(self.current_line.to_owned());
                        e
                    })?;
                let parsed = inline::parse_inline(&lexed, flags, refs, state).map_err(|mut e| {
                    e.set_parsed_line(self.real_current_line_nb() + 1);
                    e.set_snippet(self.current_line.to_owned());
                    e
                })?;
                while self.move_to_next_line() {
                    if !self.is_current_line_empty() {
                        return Err(ParseError::new(
                            ParseErrorKind::Syntax,
                            "Unable to parse.",
                            self.real_current_line_nb() + 1,
                            Some(self.current_line.to_owned()),
                            state.parsed_filename.clone(),
                        ));
                    }
                }
                return Ok(parsed);
            } else {
                if self.current_line.starts_with("? ") {
                    return Err(ParseError::new(
                        ParseErrorKind::ComplexMapping,
                        "Complex mappings are not supported.",
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        None,
                    ));
                }

                // 1-liner optionally followed by newline(s)
                if self.lines[0] == inline::trim_php(self.lines[0])
                    && self.lines[1..]
                        .iter()
                        .all(|line| inline::trim_php(line).is_empty())
                {
                    let first = self.lines[0];
                    return inline::parse_inline(first, flags, refs, state).map_err(|mut e| {
                        e.set_parsed_line(self.real_current_line_nb() + 1);
                        e.set_snippet(self.current_line.to_owned());
                        e
                    });
                }

                // Multi-line plain scalar fallback at line 0
                if self.current_line_nb == 0 {
                    let mut prev_newline = false;
                    let mut prev_backslash = false;
                    let mut joined = String::new();
                    for line in &self.lines {
                        let trimmed = inline::trim_php(line);
                        if trimmed.starts_with('#') {
                            continue;
                        }
                        if self.offset == 0 && line.starts_with(' ') {
                            return Err(ParseError::new(
                                ParseErrorKind::Syntax,
                                "Unable to parse.",
                                self.real_current_line_nb() + 1,
                                Some(self.current_line.to_owned()),
                                state.parsed_filename.clone(),
                            ));
                        }
                        if line.contains(": ") {
                            return Err(ParseError::new(
                                ParseErrorKind::Syntax,
                                "Mapping values are not allowed in multi-line blocks.",
                                self.real_current_line_nb() + 1,
                                Some(self.current_line.to_owned()),
                                state.parsed_filename.clone(),
                            ));
                        }
                        if trimmed.is_empty() {
                            joined.push('\n');
                        } else if !prev_newline && !prev_backslash {
                            joined.push(' ');
                        }

                        if !trimmed.is_empty() && line.ends_with('\\') {
                            joined.push_str(line[..line.len() - 1].trim_start());
                            prev_newline = false;
                            prev_backslash = true;
                        } else if !trimmed.is_empty() {
                            joined.push_str(trimmed);
                            prev_newline = false;
                            prev_backslash = false;
                        } else {
                            prev_newline = true;
                            prev_backslash = false;
                        }
                    }
                    if let Ok(val) = inline::parse_inline(inline::trim_php(&joined), flags, refs, state) {
                        return Ok(val);
                    }
                }

                return Err(ParseError::new(
                    ParseErrorKind::Syntax,
                    "Unable to parse.",
                    self.real_current_line_nb() + 1,
                    Some(self.current_line.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }

            let size = seq_data.len() + map_data.len();
            state.add_nodes(size - charged, self.real_current_line_nb() + 1, None)?;
            charged = size;
            if !self.move_to_next_line() {
                break;
            }
        }

        let mut result = match context {
            Some(BlockContext::Sequence) => {
                if seq_data.is_empty() {
                    YamlValue::Null
                } else {
                    YamlValue::Sequence(seq_data)
                }
            }
            Some(BlockContext::Mapping) => {
                if map_data.is_empty() && !flags.contains(ParseFlags::OBJECT_FOR_MAP) {
                    YamlValue::Null
                } else {
                    YamlValue::Mapping(map_data)
                }
            }
            None => YamlValue::Null,
        };

        if let Some(tag) = leading_tag {
            result = YamlValue::Tagged(Box::new(TaggedValue::new(tag, result)));
        }

        Ok(result)
    }

    fn parse_block(
        &self,
        offset: usize,
        mut lines: Vec<&str>,
        flags: ParseFlags,
        refs: &mut HashMap<String, YamlValue>,
        state: &mut ParserState<'_>,
    ) -> Result<YamlValue, ParseError> {
        let line = (offset + 1) as i64;
        state.enter_nesting_level(line, Some(self.current_line))?;
        let size = lines.iter().map(|line| line.len()).sum::<usize>() + lines.len().saturating_sub(1);
        state.add_nested_block(size, lines.len().max(1), line, Some(self.current_line))?;
        // Each entry borrows the original line after its indentation. Strip the same
        // leading comments and optional directive as at the document root.
        let mut skip = 0;
        let mut directive = false;
        while skip + 1 < lines.len() {
            let text = lines[skip].trim_start_matches([' ', '\t']);
            if !text.is_empty() && !text.starts_with('#') {
                if directive || !is_yaml_directive(lines[skip]) {
                    break;
                }
                directive = true;
            }
            skip += 1;
        }
        lines.drain(..skip);
        let mut child = BlockParser::new(
            offset + skip,
            self.total_number_of_lines,
            self.skipped_line_numbers.clone(),
            self.refs_being_parsed.clone(),
        );
        child.lines = lines;
        let result = stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || {
            child.do_parse(false, flags, refs, state)
        });
        state.leave_nesting_level();
        result
    }

    fn real_current_line_nb(&self) -> i64 {
        let mut line = self.current_line_nb as i64 + self.offset as i64;
        for &skipped in &self.skipped_line_numbers {
            if skipped as i64 > line {
                break;
            }
            line += 1;
        }
        line
    }

    fn current_line_indentation(&self) -> usize {
        count_leading_spaces(self.current_line)
    }

    fn get_next_embed_block(
        &mut self,
        indentation: Option<usize>,
        in_sequence: bool,
        state: &ParserState<'_>,
    ) -> Result<Vec<&'a str>, ParseError> {
        let old_line_indent = self.current_line_indentation();
        if !self.move_to_next_line() {
            return Ok(vec![""]);
        }

        let mut next_content_line: Option<&str> = None;
        let new_indent = if let Some(ind) = indentation {
            ind
        } else {
            let ind = if !self.is_current_line_empty() {
                let i = self.current_line_indentation();
                next_content_line = Some(&self.current_line[i..]);
                Some(i)
            } else {
                self.get_next_content_line_indentation().map(|(i, l)| {
                    next_content_line = Some(&l[i..]);
                    i
                })
            };

            if ind == Some(0) && !next_content_line.is_some_and(is_unindented_collection_item) {
                while self.is_current_line_empty() {
                    if !self.move_to_next_line() {
                        break;
                    }
                }
                return Err(ParseError::new(
                    ParseErrorKind::Indentation,
                    "Indentation problem.",
                    self.real_current_line_nb() + 1,
                    Some(self.current_line.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }
            ind.unwrap_or(0)
        };

        let mut data: Vec<&str> = Vec::new();
        if self.current_line_indentation() >= new_indent {
            let slice_start = new_indent.min(self.current_line.len());
            data.push(&self.current_line[slice_start..]);
        } else if self.is_current_line_comment() {
            data.push(self.current_line.trim_start_matches(' '));
        } else if self.is_current_line_empty() {
            data.push(self.current_line);
        } else {
            self.move_to_previous_line();
            return Ok(vec![""]);
        }

        let first_content = next_content_line.unwrap_or(data[0]);
        if in_sequence && old_line_indent == new_indent && first_content.starts_with('-') {
            self.move_to_previous_line();
            return Ok(vec![""]);
        }

        let mut is_unindented_coll = is_unindented_collection_item(self.current_line);
        let mut is_comment = self.is_current_line_empty();

        while self.move_to_next_line() {
            let indent = count_leading_spaces(self.current_line);
            let first_char = self.current_line.as_bytes().get(indent).copied();

            if is_comment && !is_unindented_coll {
                is_unindented_coll = is_unindented_collection_item(self.current_line);
                is_comment = first_char.is_none() || first_char == Some(b'#');
            }

            if is_unindented_coll
                && first_char.is_some()
                && first_char != Some(b'#')
                && new_indent == indent
                && !is_unindented_collection_item(self.current_line)
            {
                self.move_to_previous_line();
                break;
            }

            if first_char.is_none() || indent >= new_indent {
                let start = new_indent.min(self.current_line.len());
                data.push(&self.current_line[start..]);
            } else if first_char == Some(b'#') {
                data.push(&self.current_line[indent..]);
            } else if indent == 0 {
                self.move_to_previous_line();
                break;
            } else {
                return Err(ParseError::new(
                    ParseErrorKind::Indentation,
                    "Indentation problem.",
                    self.real_current_line_nb() + 1,
                    Some(self.current_line.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }
        }

        Ok(data)
    }

    fn parse_value(
        &mut self,
        raw_value: &str,
        flags: ParseFlags,
        context: Option<BlockContext>,
        refs: &mut HashMap<String, YamlValue>,
        state: &mut ParserState<'_>,
    ) -> Result<YamlValue, ParseError> {
        if let Some(after_star) = raw_value.strip_prefix('*') {
            let ref_name = inline::strip_inline_comment(after_star);
            let Some(ref_val) = refs.get(ref_name) else {
                if let Some(pos) = self.refs_being_parsed.iter().position(|r| r == ref_name) {
                    let mut cycle: Vec<&str> =
                        self.refs_being_parsed[pos..].iter().map(String::as_str).collect();
                    cycle.push(ref_name);
                    return Err(ParseError::new(
                        ParseErrorKind::CircularReference,
                        format!(
                            "Circular reference [{}] detected for reference \"{ref_name}\".",
                            cycle.join(", ")
                        ),
                        self.real_current_line_nb() + 1,
                        Some(self.current_line.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
                return Err(ParseError::new(
                    ParseErrorKind::ReferenceNotFound,
                    format!("Reference \"{ref_name}\" does not exist."),
                    self.real_current_line_nb() + 1,
                    Some(self.current_line.to_owned()),
                    state.parsed_filename.clone(),
                ));
            };

            state.count_alias(
                ref_name,
                ref_val,
                self.real_current_line_nb() + 1,
                Some(self.current_line.to_owned()),
            )?;
            return Ok(ref_val.clone());
        }

        if let Some(header) = parse_block_scalar_header(raw_value) {
            self.check_block_scalar_tag(&header.tag, flags, state)?;
            let text = self.parse_block_scalar(header.separator, header.chomping, header.indent);
            return self.resolve_block_scalar_tag(&header.tag, text, state);
        }

        let rtrimmed_curr = trim_end_php(self.current_line);
        let rtrimmed_val = trim_end_php(raw_value);
        let start_cursor = rtrimmed_curr.len().saturating_sub(rtrimmed_val.len());

        let result = match raw_value.as_bytes().first().copied() {
            Some(b'{') => {
                let mut cursor = start_cursor;
                let lexed = self.lex_inline_structure(&mut cursor, b'}', true, state)?;
                inline::parse_inline(&lexed, flags, refs, state)
            }
            Some(b'[') => {
                let mut cursor = start_cursor;
                let lexed = self.lex_inline_structure(&mut cursor, b']', true, state)?;
                inline::parse_inline(&lexed, flags, refs, state)
            }
            Some(b'"' | b'\'') => {
                let mut cursor = start_cursor;
                let lexed = self.lex_inline_quoted_string(&mut cursor, state)?;
                let parsed = inline::parse_inline(&lexed, flags, refs, state)?;
                if cursor < self.current_line.len() {
                    let tail = &self.current_line[cursor..];
                    let trimmed_tail = tail.trim_start();
                    if !trimmed_tail.is_empty() && !trimmed_tail.starts_with('#') {
                        return Err(ParseError::new(
                            ParseErrorKind::Syntax,
                            format!("Unexpected characters near \"{tail}\"."),
                            self.real_current_line_nb() + 1,
                            Some(self.current_line.to_owned()),
                            state.parsed_filename.clone(),
                        ));
                    }
                }
                Ok(parsed)
            }
            _ => {
                let mut value = raw_value.to_owned();
                let mut extra_lines: Vec<String> = Vec::new();
                while self.move_to_next_line() {
                    if self.current_line_indentation() == 0 {
                        self.move_to_previous_line();
                        break;
                    }
                    if self.is_current_line_comment() {
                        break;
                    }
                    if context == Some(BlockContext::Mapping)
                        && self.current_line.contains(": ")
                        && !self.is_current_line_comment()
                    {
                        return Err(ParseError::new(
                            ParseErrorKind::Syntax,
                            "A colon cannot be used in an unquoted mapping value.",
                            self.real_current_line_nb() + 1,
                            Some(self.current_line.to_owned()),
                            state.parsed_filename.clone(),
                        ));
                    }
                    extra_lines.push(inline::trim_php(self.current_line).to_owned());
                }

                let mut prev_blank = false;
                for line in extra_lines {
                    if line.is_empty() {
                        value.push('\n');
                        prev_blank = true;
                    } else if prev_blank {
                        value.push_str(&line);
                        prev_blank = false;
                    } else {
                        value.push(' ');
                        value.push_str(&line);
                        prev_blank = false;
                    }
                }

                state.parsed_line_number = self.real_current_line_nb();
                inline::parse_inline(&value, flags, refs, state).and_then(|parsed| {
                    if context == Some(BlockContext::Mapping)
                        && let YamlValue::String(ref s) = parsed
                        && !matches!(value.as_bytes().first(), Some(b'"' | b'\'' | b'[' | b'{' | b'!'))
                        && s.contains(": ")
                    {
                        return Err(ParseError::new(
                            ParseErrorKind::Syntax,
                            "A colon cannot be used in an unquoted mapping value.",
                            self.real_current_line_nb() + 1,
                            Some(value),
                            state.parsed_filename.clone(),
                        ));
                    }
                    Ok(parsed)
                })
            }
        };

        result.map_err(|mut e| {
            e.set_parsed_line(self.real_current_line_nb() + 1);
            e.set_snippet(self.current_line.to_owned());
            e
        })
    }

    fn parse_root_block_scalar(
        &mut self,
        flags: ParseFlags,
        refs: &mut HashMap<String, YamlValue>,
        state: &mut ParserState<'_>,
    ) -> Result<YamlValue, ParseError> {
        state.parsed_line_number = self.real_current_line_nb();
        let line = trim_end_php(self.current_line).to_owned();
        let data = self.parse_value(&line, flags, None, refs, state)?;
        while self.move_to_next_line() {
            if !self.is_current_line_empty() {
                return Err(ParseError::new(
                    ParseErrorKind::Syntax,
                    "Unable to parse.",
                    self.real_current_line_nb() + 1,
                    Some(self.current_line.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }
        }
        Ok(data)
    }

    fn parse_block_scalar(&mut self, style: u8, chomping: Option<u8>, mut indentation: usize) -> String {
        let mut not_eof = self.move_to_next_line();
        if !not_eof {
            return String::new();
        }

        let mut is_blank = self.is_current_line_blank();
        let mut block_lines: Vec<String> = Vec::new();

        while not_eof && is_blank && (indentation == 0 || self.current_line.len() <= indentation) {
            not_eof = self.move_to_next_line();
            if not_eof {
                block_lines.push(String::new());
                is_blank = self.is_current_line_blank();
            }
        }

        if indentation == 0 {
            indentation = count_leading_spaces(self.current_line);
        }

        if !not_eof || indentation == 0 || count_leading_spaces(self.current_line) < indentation {
            if not_eof {
                self.move_to_previous_line();
            } else if !self.is_current_line_last_line_in_document() {
                block_lines.push(String::new());
            }
            return if chomping == Some(b'+') {
                "\n".repeat(block_lines.len())
            } else {
                String::new()
            };
        }

        while not_eof && (is_blank || count_leading_spaces(self.current_line) >= indentation) {
            if is_blank && self.current_line.len() > indentation {
                block_lines.push(self.current_line[indentation..].to_owned());
            } else if is_blank {
                block_lines.push(String::new());
            } else {
                block_lines.push(self.current_line[indentation..].to_owned());
            }

            not_eof = self.move_to_next_line();
            if not_eof {
                is_blank = self.is_current_line_blank();
            }
        }

        if not_eof {
            block_lines.push(String::new());
            self.move_to_previous_line();
        } else if !self.is_current_line_last_line_in_document() {
            block_lines.push(String::new());
        }

        let mut text = if style == b'>' {
            let mut out = String::new();
            let mut prev_indented: Option<bool> = None;
            let mut prev_blank = false;

            for (idx, line) in block_lines.iter().enumerate() {
                if line.is_empty() {
                    out.push('\n');
                    prev_blank = true;
                } else if line.starts_with(' ') || line.starts_with('\t') {
                    if prev_indented.is_some() {
                        out.push('\n');
                    }
                    out.push_str(line);
                    prev_indented = Some(true);
                    prev_blank = false;
                } else if prev_indented == Some(true) {
                    out.push('\n');
                    out.push_str(line);
                    prev_indented = Some(false);
                    prev_blank = false;
                } else if prev_blank || idx == 0 {
                    out.push_str(line);
                    prev_indented = Some(false);
                    prev_blank = false;
                } else {
                    out.push(' ');
                    out.push_str(line);
                    prev_indented = Some(false);
                    prev_blank = false;
                }
            }
            out
        } else {
            block_lines.join("\n")
        };

        if chomping.is_none() && text.ends_with('\n') {
            while text.ends_with('\n') {
                text.pop();
            }
            text.push('\n');
        } else if chomping == Some(b'-') {
            while text.ends_with('\n') {
                text.pop();
            }
        }

        text
    }

    fn check_block_scalar_tag(
        &self,
        tag: &str,
        flags: ParseFlags,
        state: &ParserState<'_>,
    ) -> Result<(), ParseError> {
        if !tag.is_empty() && !tag.starts_with("!!") && !flags.contains(ParseFlags::CUSTOM_TAGS) {
            return Err(ParseError::new(
                ParseErrorKind::CustomTagsDisabled,
                format!(
                    "Tags support is not enabled. Enable the \"Yaml::PARSE_CUSTOM_TAGS\" flag to use \"{tag}\"."
                ),
                self.real_current_line_nb() + 1,
                Some(self.current_line.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        Ok(())
    }

    fn resolve_block_scalar_tag(
        &self,
        tag: &str,
        data: String,
        state: &ParserState<'_>,
    ) -> Result<YamlValue, ParseError> {
        if !tag.is_empty() && tag != "!" {
            if tag.starts_with("!!") {
                return inline::evaluate_tagged_scalar(tag, &data, state);
            }
            return Ok(YamlValue::Tagged(Box::new(TaggedValue::new(
                tag[1..].to_owned(),
                YamlValue::String(data),
            ))));
        }
        Ok(YamlValue::String(data))
    }

    fn get_line_tag(
        &self,
        value: &str,
        flags: ParseFlags,
        next_line_check: bool,
        state: &ParserState<'_>,
    ) -> Result<Option<String>, ParseError> {
        let Some(raw_tag) = match_standalone_tag_line(value) else {
            return Ok(None);
        };

        if next_line_check
            && !self.is_next_line_indented()
            && (is_unindented_collection_item(self.current_line)
                || !self.is_next_line_unindented_collection())
        {
            return Ok(None);
        }

        let tag = &raw_tag[1..];
        if tag.starts_with('!') {
            if !next_line_check && matches!(tag, "!str" | "!binary") && !self.is_next_line_indented() {
                return Ok(None);
            }
            return Err(ParseError::new(
                ParseErrorKind::UnsupportedTag,
                format!("The built-in tag \"!{tag}\" is not implemented."),
                self.real_current_line_nb() + 1,
                Some(value.to_owned()),
                state.parsed_filename.clone(),
            ));
        }

        if flags.contains(ParseFlags::CUSTOM_TAGS) {
            return Ok(Some(tag.to_owned()));
        }

        Err(ParseError::new(
            ParseErrorKind::CustomTagsDisabled,
            format!(
                "Tags support is not enabled. You must use the flag \"Yaml::PARSE_CUSTOM_TAGS\" to use \"{raw_tag}\"."
            ),
            self.real_current_line_nb() + 1,
            Some(value.to_owned()),
            state.parsed_filename.clone(),
        ))
    }

    fn cleanup(&mut self, raw: &str, state: &ParserState<'_>) -> Result<(String, bool), ParseError> {
        let mut value = raw.replace("\r\n", "\n").replace('\r', "\n");

        if let Some(stripped) = value.strip_prefix('\u{FEFF}') {
            value = stripped.to_owned();
        }

        // Remove leading blank/comment lines and optional %YAML directive header
        value = self.strip_leading_comments_and_yaml_header(&value);

        // Strip leading `---` document start marker
        let (after_marker, had_start_marker) = strip_doc_start_marker(&value);
        let after_anchor = strip_root_anchor(after_marker);

        let offset_before = self.offset;
        let cleaned = self.strip_leading_blank_and_comment_lines(after_anchor);
        let has_content_on_start_marker_line = had_start_marker && offset_before == self.offset;

        // Strip trailing `...` document end marker (only followed by comments/whitespace)
        let cleaned = strip_doc_end_marker(&cleaned);

        // Reject any remaining `---` or `...` document markers (multiple documents)
        if let Some((line_offset, marker_line)) = find_remaining_doc_marker(&cleaned) {
            return Err(ParseError::new(
                ParseErrorKind::MultipleDocuments,
                "Multiple documents are not supported.",
                (self.offset + line_offset + 1) as i64,
                Some(marker_line),
                state.parsed_filename.clone(),
            ));
        }

        Ok((cleaned, has_content_on_start_marker_line))
    }

    fn strip_leading_comments_and_yaml_header(&mut self, value: &str) -> String {
        let mut rest = value;
        loop {
            if let Some(next) = strip_one_blank_or_comment_line(rest) {
                self.offset += 1;
                rest = next;
                continue;
            }
            break;
        }
        if let Some(next) = strip_yaml_directive_line(rest) {
            self.offset += 1;
            rest = next;
            loop {
                if let Some(n) = strip_one_blank_or_comment_line(rest) {
                    self.offset += 1;
                    rest = n;
                    continue;
                }
                break;
            }
        }
        rest.to_owned()
    }

    fn strip_leading_blank_and_comment_lines(&mut self, value: &str) -> String {
        let mut rest = value;
        while let Some(next) = strip_one_blank_or_comment_line(rest) {
            self.offset += 1;
            rest = next;
        }
        rest.to_owned()
    }

    fn lex_inline_quoted_string(
        &mut self,
        cursor: &mut usize,
        state: &ParserState<'_>,
    ) -> Result<String, ParseError> {
        let quotation = self.current_line.as_bytes()[*cursor];
        let mut value = String::new();
        value.push(quotation as char);
        *cursor += 1;

        let mut prev_newline = true;
        let mut prev_backslash = false;
        let mut line_num = 0usize;

        loop {
            line_num += 1;
            if line_num > 1 {
                let bytes = self.current_line.as_bytes();
                while *cursor < bytes.len() && matches!(bytes[*cursor], b' ' | b'\t') {
                    *cursor += 1;
                }
            }

            let is_blank = self.current_line.trim_matches([' ', '\t']).is_empty();
            if is_blank {
                value.push('\n');
            } else if !prev_newline && !prev_backslash {
                value.push(' ');
            }

            let mut line = String::new();
            let mut escaped_len = 0usize;
            let bytes = self.current_line.as_bytes();

            while *cursor < bytes.len() {
                let b = bytes[*cursor];
                if b == b'\\' {
                    if quotation == b'\'' {
                        line.push('\\');
                        *cursor += 1;
                    } else {
                        *cursor += 1;
                        if *cursor < bytes.len() {
                            let next_ch = self.current_line[*cursor..].chars().next().unwrap_or('\0');
                            line.push('\\');
                            line.push(next_ch);
                            escaped_len = line.len();
                            *cursor += next_ch.len_utf8();
                        }
                    }
                } else if b == quotation {
                    *cursor += 1;
                    if quotation == b'\'' && bytes.get(*cursor) == Some(&b'\'') {
                        line.push_str("''");
                        *cursor += 1;
                        continue;
                    }
                    value.push_str(&line);
                    value.push(quotation as char);
                    return Ok(value);
                } else {
                    let ch = self.current_line[*cursor..].chars().next().unwrap_or('\0');
                    line.push(ch);
                    *cursor += ch.len_utf8();
                }
            }

            if is_blank {
                prev_newline = true;
                prev_backslash = false;
            } else if quotation == b'"'
                && (self.current_line.len() - self.current_line.trim_end_matches('\\').len()) % 2 == 1
            {
                prev_newline = false;
                prev_backslash = true;
            } else {
                prev_newline = false;
                prev_backslash = false;
                let prefix = &line[..escaped_len];
                let suffix = line[escaped_len..].trim_end_matches([' ', '\t']);
                line = format!("{prefix}{suffix}");
            }

            value.push_str(&line);

            if !self.has_more_lines() {
                break;
            }
            *cursor = 0;
            if !self.move_to_next_line() {
                break;
            }
        }

        Err(ParseError::new(
            ParseErrorKind::Syntax,
            "Unterminated quoted string. If it spans multiple lines, its continuation lines must be indented at least as deeply as where it starts.",
            self.real_current_line_nb() + 1,
            Some(self.current_line.to_owned()),
            state.parsed_filename.clone(),
        ))
    }

    fn lex_unquoted_string(&self, cursor: &mut usize, state: &ParserState<'_>) -> Result<String, ParseError> {
        let offset = *cursor;
        let bytes = self.current_line.as_bytes();
        while *cursor < bytes.len() {
            let b = bytes[*cursor];
            if matches!(b, b'[' | b']' | b'{' | b'}' | b',' | b':') {
                break;
            }
            if matches!(b, b' ' | b'\t') && bytes.get(*cursor + 1) == Some(&b'#') {
                break;
            }
            *cursor += 1;
        }
        if *cursor == offset {
            return Err(ParseError::new(
                ParseErrorKind::Syntax,
                "Malformed unquoted YAML string.",
                self.real_current_line_nb() + 1,
                Some(self.current_line.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        Ok(self.current_line[offset..*cursor].to_owned())
    }

    fn lex_inline_anchor_or_alias(&self, cursor: &mut usize) -> String {
        let offset = *cursor;
        let bytes = self.current_line.as_bytes();
        *cursor += 1;
        while *cursor < bytes.len()
            && !matches!(bytes[*cursor], b' ' | b'\t' | b',' | b'[' | b']' | b'{' | b'}')
        {
            *cursor += 1;
        }
        self.current_line[offset..*cursor].to_owned()
    }

    fn lex_inline_structure(
        &mut self,
        cursor: &mut usize,
        closing_tag: u8,
        consume_until_eol: bool,
        state: &mut ParserState<'_>,
    ) -> Result<String, ParseError> {
        state.enter_nesting_level(self.real_current_line_nb() + 1, Some(self.current_line))?;
        let res = stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || {
            self.do_lex_inline_structure(cursor, closing_tag, consume_until_eol, state)
        });
        state.leave_nesting_level();
        res
    }

    fn do_lex_inline_structure(
        &mut self,
        cursor: &mut usize,
        closing_tag: u8,
        consume_until_eol: bool,
        state: &mut ParserState<'_>,
    ) -> Result<String, ParseError> {
        let mut value = String::new();
        value.push(self.current_line.as_bytes()[*cursor] as char);
        *cursor += 1;

        loop {
            self.consume_whitespaces(cursor);

            while *cursor < self.current_line.len() {
                let b = self.current_line.as_bytes()[*cursor];
                match b {
                    b'"' | b'\'' => {
                        value.push_str(&self.lex_inline_quoted_string(cursor, state)?);
                    }
                    b':' | b',' => {
                        value.push(b as char);
                        *cursor += 1;
                    }
                    b'{' => {
                        value.push_str(&self.lex_inline_structure(cursor, b'}', false, state)?);
                    }
                    b'[' => {
                        value.push_str(&self.lex_inline_structure(cursor, b']', false, state)?);
                    }
                    b'&' | b'*' => {
                        value.push_str(&self.lex_inline_anchor_or_alias(cursor));
                    }
                    x if x == closing_tag => {
                        value.push(x as char);
                        *cursor += 1;
                        if consume_until_eol && *cursor < self.current_line.len() {
                            let rest = &self.current_line[*cursor..];
                            let non_space = rest.trim_start_matches(' ');
                            if !non_space.is_empty() && !non_space.starts_with('#') {
                                return Err(ParseError::new(
                                    ParseErrorKind::Syntax,
                                    format!("Unexpected token \"{}\".", inline::trim_php(rest)),
                                    self.real_current_line_nb() + 1,
                                    Some(self.current_line.to_owned()),
                                    state.parsed_filename.clone(),
                                ));
                            }
                        }
                        return Ok(value);
                    }
                    b'#' => break,
                    _ => {
                        value.push_str(&self.lex_unquoted_string(cursor, state)?);
                    }
                }

                if self.consume_whitespaces(cursor) {
                    value.push(' ');
                }
            }

            if !self.has_more_lines() {
                break;
            }
            *cursor = 0;
            if !self.move_to_next_line() {
                break;
            }
        }

        Err(ParseError::new(
            ParseErrorKind::Syntax,
            "Malformed inline YAML string.",
            self.real_current_line_nb() + 1,
            Some(self.current_line.to_owned()),
            state.parsed_filename.clone(),
        ))
    }

    fn consume_whitespaces(&mut self, cursor: &mut usize) -> bool {
        let mut consumed = 0usize;
        loop {
            let bytes = self.current_line.as_bytes();
            let start = *cursor;
            while *cursor < bytes.len() && matches!(bytes[*cursor], b' ' | b'\t') {
                *cursor += 1;
            }
            consumed += *cursor - start;
            if *cursor < bytes.len() {
                return consumed > 0;
            }
            if !self.has_more_lines() {
                break;
            }
            *cursor = 0;
            if !self.move_to_next_line() {
                break;
            }
        }
        consumed > 0
    }

    fn has_more_lines(&self) -> bool {
        (self.lines.len() as isize) - 1 > self.current_line_nb
    }

    fn move_to_next_line(&mut self) -> bool {
        if self.current_line_nb >= (self.lines.len() as isize) - 1 {
            return false;
        }
        self.current_line_nb += 1;
        self.current_line = self.lines[self.current_line_nb as usize];
        true
    }

    fn move_to_previous_line(&mut self) -> bool {
        if self.current_line_nb < 1 {
            return false;
        }
        self.current_line_nb -= 1;
        self.current_line = self.lines[self.current_line_nb as usize];
        true
    }

    fn is_current_line_empty(&self) -> bool {
        let indent = count_leading_spaces(self.current_line);
        matches!(self.current_line.as_bytes().get(indent), None | Some(b'#'))
    }

    fn is_current_line_blank(&self) -> bool {
        count_leading_spaces(self.current_line) == self.current_line.len()
    }

    fn is_current_line_comment(&self) -> bool {
        let indent = count_leading_spaces(self.current_line);
        self.current_line.as_bytes().get(indent) == Some(&b'#')
    }

    fn is_current_line_last_line_in_document(&self) -> bool {
        let total = self.total_number_of_lines.unwrap_or(self.lines.len());
        (self.offset as isize + self.current_line_nb) >= (total as isize - 1)
    }

    fn is_next_line_indented(&self) -> bool {
        self.get_next_content_line_indentation()
            .is_some_and(|(ind, _)| ind > self.current_line_indentation())
    }

    fn is_next_line_unindented_collection(&self) -> bool {
        self.get_next_content_line_indentation()
            .is_some_and(|(ind, line)| {
                ind == self.current_line_indentation() && is_unindented_collection_item(line)
            })
    }

    fn is_next_line_in_block_scalar(&self, value: &str) -> bool {
        let next_idx = (self.current_line_nb + 1) as usize;
        if next_idx >= self.lines.len() {
            return false;
        }
        let Some(colon_pos) = value.rfind(':') else {
            return false;
        };
        let after_colon = &value[colon_pos + 1..];
        let trimmed = after_colon.trim_start_matches([' ', '\t']);
        if trimmed.len() == after_colon.len() || parse_block_scalar_header(trimmed).is_none() {
            return false;
        }
        let next_line = &self.lines[next_idx];
        next_line.trim_matches(' ').is_empty()
            || count_leading_spaces(next_line) > self.current_line_indentation()
    }

    fn has_later_content_line(&self) -> bool {
        let start = (self.current_line_nb + 1).max(0) as usize;
        for line in self.lines.iter().skip(start) {
            let trimmed = line.trim_start_matches(' ');
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                return true;
            }
        }
        false
    }

    fn get_next_content_line_indentation(&self) -> Option<(usize, &'a str)> {
        let start = (self.current_line_nb + 1).max(0) as usize;
        for line in self.lines.iter().skip(start) {
            let indent = count_leading_spaces(line);
            if let Some(&b) = line.as_bytes().get(indent)
                && b != b'#'
            {
                return Some((indent, line));
            }
        }
        None
    }
}

struct SequenceLineMatch {
    lead_spaces: String,
    value: Option<String>,
}

fn match_sequence_line(rtrimmed: &str) -> Option<SequenceLineMatch> {
    let rest = rtrimmed.strip_prefix('-')?;
    if rest.is_empty() {
        return Some(SequenceLineMatch {
            lead_spaces: String::new(),
            value: None,
        });
    }
    let bytes = rest.as_bytes();
    let mut ws_end = 0;
    while ws_end < bytes.len() && bytes[ws_end].is_ascii_whitespace() {
        ws_end += 1;
    }
    if ws_end == 0 {
        return None;
    }
    let lead_spaces = rest[..ws_end].to_owned();
    let value = if ws_end < rest.len() {
        Some(rest[ws_end..].to_owned())
    } else {
        None
    };
    Some(SequenceLineMatch { lead_spaces, value })
}

struct MappingLineMatch {
    key: String,
    value: Option<String>,
}

fn match_mapping_line(rtrimmed: &str) -> Option<MappingLineMatch> {
    let bytes = rtrimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let mut pos = 0usize;

    // Optional leading tag before key: `![^\s]+\s+`
    if bytes[0] == b'!' {
        let mut tag_end = 1;
        while tag_end < bytes.len() && !bytes[tag_end].is_ascii_whitespace() {
            tag_end += 1;
        }
        if tag_end == 1 {
            return None;
        }
        // Special case: `![^\s]+(?= +\:)` (tag itself followed by spaces and `:`)
        let mut ws = tag_end;
        while ws < bytes.len() && bytes[ws] == b' ' {
            ws += 1;
        }
        if ws > tag_end && bytes.get(ws) == Some(&b':') {
            return finish_mapping_match(rtrimmed, tag_end, ws);
        }
        // Otherwise tag + whitespace + actual key
        let mut ws2 = tag_end;
        while ws2 < bytes.len() && bytes[ws2].is_ascii_whitespace() {
            ws2 += 1;
        }
        if ws2 == tag_end || ws2 >= bytes.len() {
            return None;
        }
        pos = ws2;
    }

    let key_end = match bytes.get(pos).copied()? {
        b'"' | b'\'' => {
            let end_q = inline::scan_quoted_string_end(rtrimmed, pos)?;
            end_q + 1
        }
        b' ' | b'[' | b'{' | b'!' => return None,
        _ => {
            // Unquoted key: scan until optional spaces + `:` followed by [ \t] or EOL
            let mut scan = pos;
            let mut found_key_end = None;
            while scan < bytes.len() {
                if bytes[scan] == b':' {
                    let next = bytes.get(scan + 1).copied();
                    if next.is_none() || matches!(next, Some(b' ' | b'\t')) {
                        let trimmed_key_end = rtrimmed[..scan].trim_end_matches(' ').len();
                        found_key_end = Some((trimmed_key_end, scan));
                        break;
                    }
                }
                scan += 1;
            }
            let (ke, colon_pos) = found_key_end?;
            let key = &rtrimmed[..ke];
            if key.contains(" #") {
                return None;
            }
            return finish_mapping_match(rtrimmed, ke, colon_pos);
        }
    };

    // Quoted key: optional spaces before `:`
    let mut colon_pos = key_end;
    while colon_pos < bytes.len() && bytes[colon_pos] == b' ' {
        colon_pos += 1;
    }
    if bytes.get(colon_pos) != Some(&b':') {
        return None;
    }

    finish_mapping_match(rtrimmed, key_end, colon_pos)
}

fn finish_mapping_match(rtrimmed: &str, key_end: usize, colon_pos: usize) -> Option<MappingLineMatch> {
    let key = rtrimmed[..key_end].to_owned();
    let after_colon = &rtrimmed[colon_pos + 1..];
    if after_colon.is_empty() {
        return Some(MappingLineMatch { key, value: None });
    }
    let bytes = after_colon.as_bytes();
    let mut ws = 0;
    while ws < bytes.len() && matches!(bytes[ws], b' ' | b'\t') {
        ws += 1;
    }
    if ws == 0 {
        return None;
    }
    let val = if ws < after_colon.len() {
        Some(after_colon[ws..].to_owned())
    } else {
        None
    };
    Some(MappingLineMatch { key, value: val })
}

fn match_compact_mapping_in_seq(s: &str) -> bool {
    match_mapping_line(s).is_some()
}

struct BlockScalarHeader {
    tag: String,
    separator: u8,
    chomping: Option<u8>,
    indent: usize,
}

fn parse_tagged_block_scalar_header(s: &str) -> Option<BlockScalarHeader> {
    let header = parse_block_scalar_header(s)?;
    if header.tag.is_empty() { None } else { Some(header) }
}

fn parse_block_scalar_header(s: &str) -> Option<BlockScalarHeader> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut pos = 0;
    let mut tag = String::new();
    if bytes[0] == b'!' {
        let mut tag_end = 1;
        while tag_end < bytes.len() && is_tag_char(bytes[tag_end]) {
            tag_end += 1;
        }
        if tag_end == 1 {
            return None;
        }
        tag = s[..tag_end].to_owned();
        let ws_start = tag_end;
        while tag_end < bytes.len() && matches!(bytes[tag_end], b' ' | b'\t') {
            tag_end += 1;
        }
        if tag_end == ws_start || tag_end >= bytes.len() {
            return None;
        }
        pos = tag_end;
    }

    let separator = *bytes.get(pos)?;
    if separator != b'|' && separator != b'>' {
        return None;
    }
    pos += 1;

    let mut chomping: Option<u8> = None;
    let mut digits = String::new();
    while pos < bytes.len() {
        let b = bytes[pos];
        if (b == b'+' || b == b'-') && chomping.is_none() {
            chomping = Some(b);
            pos += 1;
        } else if b.is_ascii_digit() && digits.is_empty() {
            while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                digits.push(bytes[pos] as char);
                pos += 1;
            }
        } else {
            break;
        }
    }

    if pos < bytes.len() {
        let rest = &s[pos..];
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if trimmed.len() == rest.len() || !trimmed.starts_with('#') {
            return None;
        }
    }

    let indent = if digits.is_empty() {
        0
    } else {
        digits.parse::<usize>().ok()?
    };

    Some(BlockScalarHeader {
        tag,
        separator,
        chomping,
        indent,
    })
}

fn match_standalone_tag_line(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'!') {
        return None;
    }
    let mut tag_end = 1;
    while tag_end < bytes.len() && is_tag_char(bytes[tag_end]) {
        tag_end += 1;
    }
    if tag_end == 1 {
        return None;
    }
    let rest = &s[tag_end..];
    if rest.is_empty() {
        return Some(&s[..tag_end]);
    }
    let after_spaces = rest.trim_start_matches(' ');
    if after_spaces.len() == rest.len() {
        return None;
    }
    if after_spaces.is_empty() || after_spaces.starts_with('#') {
        Some(&s[..tag_end])
    } else {
        None
    }
}

fn is_tag_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'!' | b'.' | b'/' | b':' | b'-')
}

fn match_reference_prefix(s: &str) -> Option<(String, String)> {
    let rest = s.strip_prefix('&')?;
    let end = rest.find(' ').unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let name = rest[..end].to_owned();
    let tail = rest[end..].trim_start_matches(' ').to_owned();
    Some((name, tail))
}

fn match_anchor_name_only(s: &str) -> Option<String> {
    let rest = s.strip_prefix('&')?;
    let end = rest.find(' ').unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    Some(rest[..end].to_owned())
}

fn move_anchor_before_tag(value: &str) -> String {
    if value.starts_with("!!") || !value.starts_with('!') {
        return value.to_owned();
    }
    let bytes = value.as_bytes();
    let mut tag_end = 1;
    while tag_end < bytes.len() && is_tag_char(bytes[tag_end]) {
        tag_end += 1;
    }
    if tag_end == 1 || tag_end >= bytes.len() || bytes[tag_end] != b' ' {
        return value.to_owned();
    }
    let mut anchor_start = tag_end;
    while anchor_start < bytes.len() && bytes[anchor_start] == b' ' {
        anchor_start += 1;
    }
    if bytes.get(anchor_start) != Some(&b'&') {
        return value.to_owned();
    }
    let mut anchor_end = anchor_start + 1;
    while anchor_end < bytes.len() && bytes[anchor_end] != b' ' {
        anchor_end += 1;
    }
    if anchor_end == anchor_start + 1 {
        return value.to_owned();
    }
    let tag = &value[..tag_end];
    let anchor = &value[anchor_start..anchor_end];
    let tail = &value[anchor_end..];
    format!("{anchor} {tag}{tail}")
}

fn trim_leading_tag(value: &str) -> &str {
    if let Some(rest) = value.strip_prefix('!') {
        let end = rest.find([' ', '\r', '\n']).unwrap_or(rest.len());
        rest[..end].trim_start_matches(' ')
    } else {
        value
    }
}

fn starts_with_sequence_marker(lines: &[&str]) -> bool {
    for line in lines {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        return trimmed.starts_with('[')
            || trimmed == "-"
            || trimmed.starts_with("- ")
            || trimmed.starts_with("-\t");
    }
    false
}

fn is_unindented_collection_item(line: &str) -> bool {
    trim_end_php(line) == "-" || line.starts_with("- ")
}

fn count_leading_spaces(s: &str) -> usize {
    s.bytes().take_while(|&b| b == b' ').count()
}

fn trim_end_php(s: &str) -> &str {
    s.trim_end_matches([' ', '\n', '\r', '\t', '\x0B', '\x00'])
}

fn strip_one_blank_or_comment_line(s: &str) -> Option<&str> {
    let nl = s.find('\n')?;
    let line = &s[..nl];
    let trimmed = line.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() || trimmed.starts_with('#') {
        Some(&s[nl + 1..])
    } else {
        None
    }
}

fn is_yaml_directive(s: &str) -> bool {
    matches!(
        s.strip_prefix("%YAML").map(str::as_bytes),
        Some([b':' | b' ', b'0'..=b'9' | b'.', ..])
    )
}

fn strip_yaml_directive_line(s: &str) -> Option<&str> {
    if !is_yaml_directive(s) {
        return None;
    }
    let nl = s.find('\n')?;
    Some(&s[nl + 1..])
}

fn strip_doc_start_marker(s: &str) -> (&str, bool) {
    let Some(rest) = s.strip_prefix("---") else {
        return (s, false);
    };
    if rest.is_empty() || rest.starts_with('\n') {
        return (rest, true);
    }
    let bytes = rest.as_bytes();
    if !matches!(bytes[0], b' ' | b'\t') {
        return (s, false);
    }
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    // Check if followed by YAML 1.0 `%...` directive or node properties alone on the marker line
    let line_end = rest[i..].find('\n').map_or(rest.len(), |n| i + n);
    let on_line = &rest[i..line_end];
    if on_line.starts_with('%') {
        return (&rest[line_end..], true);
    }
    // Check if on_line is only node properties (`!tag` / `&anchor`) followed optionally by `#comment`
    let mut scan = on_line;
    let mut saw_prop = false;
    while let Some(first) = scan.as_bytes().first().copied() {
        if first == b'!' || first == b'&' {
            saw_prop = true;
            let end = scan.find([' ', '\t']).unwrap_or(scan.len());
            scan = scan[end..].trim_start_matches([' ', '\t']);
        } else {
            break;
        }
    }
    if saw_prop && (scan.is_empty() || scan.starts_with('#')) {
        let stripped_len = on_line.len() - scan.len();
        return (&rest[i + stripped_len..], true);
    }

    (&rest[i..], true)
}

fn strip_root_anchor(s: &str) -> &str {
    // Matches `^((?:![^! \t\n][^ \t\n]*+[ \t]++)?+)&[^ \t\n]++(?:[ \t]++|(?=\n)|\z)`
    let bytes = s.as_bytes();
    let mut pos = 0;
    let mut tag_prefix_end = 0;
    if bytes.first() == Some(&b'!')
        && bytes
            .get(1)
            .is_some_and(|&b| !matches!(b, b'!' | b' ' | b'\t' | b'\n'))
    {
        let mut t = 1;
        while t < bytes.len() && !matches!(bytes[t], b' ' | b'\t' | b'\n') {
            t += 1;
        }
        let ws_start = t;
        while t < bytes.len() && matches!(bytes[t], b' ' | b'\t') {
            t += 1;
        }
        if t > ws_start {
            tag_prefix_end = t;
            pos = t;
        }
    }

    if bytes.get(pos) != Some(&b'&') {
        return s;
    }
    let mut a_end = pos + 1;
    while a_end < bytes.len() && !matches!(bytes[a_end], b' ' | b'\t' | b'\n') {
        a_end += 1;
    }
    if a_end == pos + 1 {
        return s;
    }
    let mut after = a_end;
    while after < bytes.len() && matches!(bytes[after], b' ' | b'\t') {
        after += 1;
    }
    if tag_prefix_end == 0 && (after > a_end || after == bytes.len() || bytes.get(after) == Some(&b'\n')) {
        &s[after..]
    } else {
        s
    }
}

fn strip_doc_end_marker(s: &str) -> String {
    let lines: Vec<&str> = s.split('\n').collect();
    for idx in 0..lines.len() {
        let line = lines[idx];
        if let Some(rest) = line.strip_prefix("...") {
            let valid_marker_tail = rest.is_empty()
                || (matches!(rest.as_bytes()[0], b' ' | b'\t') && {
                    let t = rest.trim_start_matches([' ', '\t']);
                    t.is_empty() || t.starts_with('#')
                });
            if valid_marker_tail {
                let rest_are_comments = lines[idx + 1..].iter().all(|l| {
                    let t = l.trim_start_matches([' ', '\t']);
                    t.is_empty() || t.starts_with('#')
                });
                if rest_are_comments {
                    if idx == 0 {
                        return String::new();
                    }
                    let mut out = lines[..idx].join("\n");
                    out.push('\n');
                    return out;
                }
            }
        }
    }
    s.to_owned()
}

fn find_remaining_doc_marker(s: &str) -> Option<(usize, String)> {
    for (idx, line) in s.split('\n').enumerate() {
        if let Some(rest) = line.strip_prefix("---").or_else(|| line.strip_prefix("..."))
            && (rest.is_empty() || matches!(rest.as_bytes()[0], b' ' | b'\t'))
        {
            return Some((idx, line.to_owned()));
        }
    }
    None
}
