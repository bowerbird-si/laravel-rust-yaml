//! YAML dumper matching `Symfony\Component\Yaml\Dumper`.
//!
//! Provenance: ported from `Symfony\Component\Yaml\Dumper` in `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use crate::error::DumpError;
use crate::flags::DumpFlags;
use crate::inline;
use crate::value::{TaggedValue, YamlKey, YamlMapping, YamlValue};

const MAX_DUMP_DEPTH: usize = 512;

/// Dumps [`YamlValue`] trees to YAML text.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Dumper`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dumper {
    indentation: usize,
}

impl Default for Dumper {
    fn default() -> Self {
        Self { indentation: 4 }
    }
}

impl Dumper {
    /// Creates a new `Dumper` with the given indentation width (spaces per nesting level).
    ///
    /// PHP equivalent: `Dumper::__construct($indentation = 4)`.
    ///
    /// # Errors
    ///
    /// Returns [`DumpError::InvalidIndentation`] if `indentation < 1`.
    pub fn new(indentation: i32) -> Result<Self, DumpError> {
        if indentation < 1 {
            return Err(DumpError::InvalidIndentation);
        }
        Ok(Self {
            indentation: indentation as usize,
        })
    }

    /// Returns the configured indentation width in spaces.
    #[must_use]
    pub const fn indentation(&self) -> usize {
        self.indentation
    }

    /// Dumps `input` to a YAML string.
    ///
    /// - `inline`: the nesting level where the dumper switches to inline YAML (`0` dumps
    ///   everything inline).
    /// - `indent`: initial indentation in spaces.
    /// - `flags`: combination of [`DumpFlags`].
    ///
    /// PHP equivalent: `Dumper::dump($input, $inline = 0, $indent = 0, $flags = 0)`.
    ///
    /// # Errors
    ///
    /// Returns [`DumpError::ConflictingNullFlags`] when both `DUMP_NULL_AS_EMPTY` and
    /// `DUMP_NULL_AS_TILDE` are set, [`DumpError::UnsupportedType`] when an unsupported value is
    /// dumped with `DUMP_EXCEPTION_ON_INVALID_TYPE`, or [`DumpError::MaxDepthExceeded`] when the
    /// value exceeds 512 nesting levels.
    pub fn dump(
        &self,
        input: &YamlValue,
        inline: i32,
        indent: usize,
        flags: DumpFlags,
    ) -> Result<String, DumpError> {
        if flags.contains(DumpFlags::NULL_AS_EMPTY) && flags.contains(DumpFlags::NULL_AS_TILDE) {
            return Err(DumpError::ConflictingNullFlags);
        }
        self.do_dump(input, inline, indent, flags, 0)
    }

    fn do_dump(
        &self,
        input: &YamlValue,
        inline_level: i32,
        indent: usize,
        flags: DumpFlags,
        nesting_level: usize,
    ) -> Result<String, DumpError> {
        if nesting_level > MAX_DUMP_DEPTH {
            return Err(DumpError::MaxDepthExceeded(MAX_DUMP_DEPTH));
        }

        let mut output = String::new();
        let prefix = " ".repeat(indent);
        let mut dump_object_as_inline_map = true;

        if flags.contains(DumpFlags::OBJECT_AS_MAP)
            && let YamlValue::Mapping(map) = input
            && map.is_object()
        {
            dump_object_as_inline_map = map.is_empty();
        }

        let is_plain_collection = match input {
            YamlValue::Sequence(s) => !s.is_empty(),
            YamlValue::Mapping(m) => !m.is_object() && !m.is_empty(),
            _ => false,
        };
        let is_non_empty_object_map = !dump_object_as_inline_map;

        if inline_level <= 0
            || (!is_plain_collection && !matches!(input, YamlValue::Tagged(_)) && !is_non_empty_object_map)
        {
            output.push_str(&prefix);
            output.push_str(&inline::dump_inline(
                input,
                flags,
                nesting_level == 0,
                nesting_level,
            )?);
            return Ok(output);
        }

        if let YamlValue::Tagged(tagged) = input {
            output.push_str(&self.dump_tagged_value(
                tagged,
                inline_level,
                indent,
                flags,
                &prefix,
                nesting_level,
            )?);
            return Ok(output);
        }

        match input {
            YamlValue::Sequence(items) => {
                self.dump_sequence_block(
                    items,
                    inline_level,
                    indent,
                    flags,
                    &prefix,
                    nesting_level,
                    &mut output,
                )?;
            }
            YamlValue::Mapping(map) => {
                self.dump_mapping_block(
                    map,
                    inline_level,
                    indent,
                    flags,
                    &prefix,
                    nesting_level,
                    &mut output,
                )?;
            }
            _ => {}
        }

        Ok(output)
    }

    #[allow(clippy::too_many_arguments)]
    fn dump_sequence_block(
        &self,
        items: &[YamlValue],
        inline_level: i32,
        indent: usize,
        flags: DumpFlags,
        prefix: &str,
        nesting_level: usize,
        output: &mut String,
    ) -> Result<(), DumpError> {
        let compact_nested_mapping = flags.contains(DumpFlags::COMPACT_NESTED_MAPPING);

        for value in items {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }

            if flags.contains(DumpFlags::MULTI_LINE_LITERAL_BLOCK)
                && let YamlValue::String(s) = value
                && can_be_dumped_as_literal_block(s)
            {
                output.push_str(&format!(
                    "{prefix}- |{}{}",
                    self.get_block_indentation_indicator(s),
                    get_block_chomping_indicator(s)
                ));
                output.push_str(&self.dump_block_scalar_lines(s, prefix));
                continue;
            }

            if let YamlValue::Tagged(tagged) = value {
                output.push_str(&format!("{prefix}- !{}", tagged.tag()));
                if flags.contains(DumpFlags::MULTI_LINE_LITERAL_BLOCK)
                    && let YamlValue::String(s) = tagged.value()
                    && can_be_dumped_as_literal_block(s)
                {
                    output.push_str(&format!(
                        " |{}{}",
                        self.get_block_indentation_indicator(s),
                        get_block_chomping_indicator(s)
                    ));
                    output.push_str(&self.dump_block_scalar_lines(s, prefix));
                    continue;
                }
                if inline_level - 1 <= 0 || tagged.value().is_null() || tagged.value().is_scalar() {
                    let dumped =
                        self.do_dump(tagged.value(), inline_level - 1, 0, flags, nesting_level + 1)?;
                    output.push(' ');
                    output.push_str(&dumped);
                    output.push('\n');
                } else {
                    output.push('\n');
                    let dumped = self.do_dump(
                        tagged.value(),
                        inline_level - 1,
                        indent + 2,
                        flags,
                        nesting_level + 1,
                    )?;
                    output.push_str(&dumped);
                }
                continue;
            }

            let will_be_inlined = will_value_be_inlined(value, inline_level - 1, flags);
            let is_compact_hash = compact_nested_mapping
                && matches!(value, YamlValue::Mapping(m) if !m.is_object() && m.is_hash());

            output.push_str(prefix);
            output.push('-');
            if will_be_inlined || is_compact_hash {
                output.push(' ');
            } else {
                output.push('\n');
            }

            if is_compact_hash {
                let dumped = self.do_dump(value, inline_level - 1, indent + 2, flags, nesting_level + 1)?;
                let skip = (indent + 2).min(dumped.len());
                output.push_str(&dumped[skip..]);
            } else {
                let child_indent = if will_be_inlined {
                    0
                } else {
                    indent + self.indentation
                };
                let dumped = self.do_dump(value, inline_level - 1, child_indent, flags, nesting_level + 1)?;
                output.push_str(&dumped);
            }

            if will_be_inlined {
                output.push('\n');
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn dump_mapping_block(
        &self,
        map: &YamlMapping,
        inline_level: i32,
        indent: usize,
        flags: DumpFlags,
        prefix: &str,
        nesting_level: usize,
        output: &mut String,
    ) -> Result<(), DumpError> {
        let dump_as_map = map.is_hash();
        let compact_nested_mapping = flags.contains(DumpFlags::COMPACT_NESTED_MAPPING) && !dump_as_map;

        for (key, value) in map {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }

            let key_prefix = if dump_as_map {
                let key_val = match key {
                    YamlKey::Int(n) if flags.contains(DumpFlags::NUMERIC_KEY_AS_STRING) => {
                        YamlValue::String(n.to_string())
                    }
                    YamlKey::Int(n) => YamlValue::Int(*n),
                    YamlKey::String(s) => YamlValue::String(s.clone()),
                };
                format!("{}:", inline::dump_inline(&key_val, flags, false, nesting_level)?)
            } else {
                "-".to_owned()
            };

            if flags.contains(DumpFlags::MULTI_LINE_LITERAL_BLOCK)
                && let YamlValue::String(s) = value
                && can_be_dumped_as_literal_block(s)
            {
                output.push_str(&format!(
                    "{prefix}{key_prefix} |{}{}",
                    self.get_block_indentation_indicator(s),
                    get_block_chomping_indicator(s)
                ));
                output.push_str(&self.dump_block_scalar_lines(s, prefix));
                continue;
            }

            if let YamlValue::Tagged(tagged) = value {
                output.push_str(&format!("{prefix}{key_prefix} !{}", tagged.tag()));
                if flags.contains(DumpFlags::MULTI_LINE_LITERAL_BLOCK)
                    && let YamlValue::String(s) = tagged.value()
                    && can_be_dumped_as_literal_block(s)
                {
                    output.push_str(&format!(
                        " |{}{}",
                        self.get_block_indentation_indicator(s),
                        get_block_chomping_indicator(s)
                    ));
                    output.push_str(&self.dump_block_scalar_lines(s, prefix));
                    continue;
                }
                if inline_level - 1 <= 0 || tagged.value().is_null() || tagged.value().is_scalar() {
                    let dumped =
                        self.do_dump(tagged.value(), inline_level - 1, 0, flags, nesting_level + 1)?;
                    output.push(' ');
                    output.push_str(&dumped);
                    output.push('\n');
                } else {
                    output.push('\n');
                    let child_indent = if dump_as_map {
                        indent + self.indentation
                    } else {
                        indent + 2
                    };
                    let dumped = self.do_dump(
                        tagged.value(),
                        inline_level - 1,
                        child_indent,
                        flags,
                        nesting_level + 1,
                    )?;
                    output.push_str(&dumped);
                }
                continue;
            }

            let will_be_inlined = will_value_be_inlined(value, inline_level - 1, flags);
            let is_compact_hash = compact_nested_mapping
                && matches!(value, YamlValue::Mapping(m) if !m.is_object() && m.is_hash());

            output.push_str(prefix);
            output.push_str(&key_prefix);
            if will_be_inlined || is_compact_hash {
                output.push(' ');
            } else {
                output.push('\n');
            }

            if is_compact_hash {
                let dumped = self.do_dump(value, inline_level - 1, indent + 2, flags, nesting_level + 1)?;
                let skip = (indent + 2).min(dumped.len());
                output.push_str(&dumped[skip..]);
            } else {
                let child_indent = if will_be_inlined {
                    0
                } else {
                    indent + self.indentation
                };
                let dumped = self.do_dump(value, inline_level - 1, child_indent, flags, nesting_level + 1)?;
                output.push_str(&dumped);
            }

            if will_be_inlined {
                output.push('\n');
            }
        }
        Ok(())
    }

    fn dump_tagged_value(
        &self,
        tagged: &TaggedValue,
        inline_level: i32,
        indent: usize,
        flags: DumpFlags,
        prefix: &str,
        nesting_level: usize,
    ) -> Result<String, DumpError> {
        let mut output = if prefix.is_empty() {
            format!("!{}", tagged.tag())
        } else {
            format!("{prefix} !{}", tagged.tag())
        };

        if flags.contains(DumpFlags::MULTI_LINE_LITERAL_BLOCK)
            && let YamlValue::String(s) = tagged.value()
            && can_be_dumped_as_literal_block(s)
        {
            output.push_str(&format!(
                " |{}{}",
                self.get_block_indentation_indicator(s),
                get_block_chomping_indicator(s)
            ));
            output.push_str(&self.dump_block_scalar_lines(s, prefix));
            return Ok(output);
        }

        if inline_level - 1 <= 0 || tagged.value().is_null() || tagged.value().is_scalar() {
            let dumped = self.do_dump(tagged.value(), inline_level - 1, 0, flags, nesting_level + 1)?;
            output.push(' ');
            output.push_str(&dumped);
            output.push('\n');
            return Ok(output);
        }

        let dumped = self.do_dump(tagged.value(), inline_level - 1, indent, flags, nesting_level + 1)?;
        output.push('\n');
        output.push_str(&dumped);
        Ok(output)
    }

    fn dump_block_scalar_lines(&self, value: &str, prefix: &str) -> String {
        let indent_spaces = " ".repeat(self.indentation);
        let mut output = String::new();
        for row in value.split('\n') {
            if row.is_empty() {
                output.push('\n');
            } else {
                output.push('\n');
                output.push_str(prefix);
                output.push_str(&indent_spaces);
                output.push_str(row);
            }
        }
        output
    }

    fn get_block_indentation_indicator(&self, value: &str) -> String {
        for line in value.split('\n') {
            if !line.is_empty() {
                return if line.starts_with(' ') {
                    self.indentation.to_string()
                } else {
                    String::new()
                };
            }
        }
        String::new()
    }
}

fn will_value_be_inlined(value: &YamlValue, next_inline: i32, flags: DumpFlags) -> bool {
    if next_inline <= 0 {
        return true;
    }
    match value {
        YamlValue::Sequence(items) => items.is_empty(),
        YamlValue::Mapping(map) => {
            if map.is_object() {
                !(flags.contains(DumpFlags::OBJECT_AS_MAP) && !map.is_empty())
            } else {
                map.is_empty()
            }
        }
        _ => true,
    }
}

fn get_block_chomping_indicator(value: &str) -> &'static str {
    let bytes = value.as_bytes();
    if value == "\n"
        || (bytes.len() >= 2 && bytes[bytes.len() - 2] == b'\n' && bytes[bytes.len() - 1] == b'\n')
    {
        "+"
    } else if value.ends_with('\n') {
        ""
    } else {
        "-"
    }
}

fn can_be_dumped_as_literal_block(value: &str) -> bool {
    value.contains('\n')
        && !value.chars().any(|ch| {
            matches!(
                ch,
                '\x00'..='\x08'
                    | '\x0B'..='\x1F'
                    | '\x7F'
                    | '\u{0085}'
                    | '\u{2028}'
                    | '\u{2029}'
            )
        })
}
