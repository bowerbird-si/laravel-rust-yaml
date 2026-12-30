//! YAML inline syntax parser and dumper.
//!
//! Provenance: ported from `Symfony\Component\Yaml\Inline` in `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;

use crate::datetime::YamlDateTime;
use crate::error::{DumpError, ParseError, ParseErrorKind};
use crate::escaper;
use crate::flags::{DumpFlags, ParseFlags};
use crate::state::ParserState;
use crate::unescaper;
use crate::value::{TaggedValue, YamlKey, YamlMapping, YamlValue};

/// Maximum recursion depth for inline dumping.
const MAX_INLINE_DUMP_DEPTH: usize = 512;

/// Parses a single inline YAML expression into a [`YamlValue`].
pub(crate) fn parse_inline(
    raw: &str,
    flags: ParseFlags,
    references: &mut HashMap<String, YamlValue>,
    state: &mut ParserState<'_>,
) -> Result<YamlValue, ParseError> {
    let value = trim_php(raw);
    if value.is_empty() {
        return Ok(YamlValue::String(String::new()));
    }

    let mut i = 0usize;
    let mut is_quoted = false;
    let tag = parse_tag(value, &mut i, flags, state)?;

    // A tag without value, possibly followed by a comment
    if let Some(ref tag_name) = tag
        && !tag_name.is_empty()
        && (i >= value.len() || value.as_bytes()[i] == b'#')
    {
        if tag_name.starts_with("php/") {
            return Err(ParseError::new(
                ParseErrorKind::Syntax,
                format!("Missing value for tag \"{tag_name}\"."),
                state.parsed_line_number + 1,
                Some(value.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        return Ok(YamlValue::Tagged(Box::new(TaggedValue::new(
            tag_name.clone(),
            YamlValue::String(String::new()),
        ))));
    }

    let result = match value.as_bytes().get(i).copied() {
        Some(b'[') => {
            let seq = parse_sequence(state, value, flags, &mut i, references)?;
            i += 1;
            seq
        }
        Some(b'{') => {
            let map = parse_mapping(state, value, flags, &mut i, references)?;
            i += 1;
            map
        }
        _ => parse_scalar(
            value,
            flags,
            None,
            &mut i,
            true,
            references,
            &mut is_quoted,
            state,
        )?,
    };

    // Trailing comments are allowed; anything else is unexpected.
    if i < value.len() {
        let rest = &value[i..];
        let trimmed_rest = strip_trailing_comment_after_ws(rest);
        if !trimmed_rest.is_empty() {
            return Err(ParseError::new(
                ParseErrorKind::Syntax,
                format!("Unexpected characters near \"{rest}\"."),
                state.parsed_line_number + 1,
                Some(value.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
    }

    if let Some(tag_name) = tag
        && !tag_name.is_empty()
    {
        return Ok(YamlValue::Tagged(Box::new(TaggedValue::new(tag_name, result))));
    }

    Ok(result)
}

/// Dumps a [`YamlValue`] in YAML inline syntax.
///
/// PHP equivalent: `Inline::dump()`.
pub(crate) fn dump_inline(
    value: &YamlValue,
    flags: DumpFlags,
    root_level: bool,
    depth: usize,
) -> Result<String, DumpError> {
    if depth > MAX_INLINE_DUMP_DEPTH {
        return Err(DumpError::MaxDepthExceeded(MAX_INLINE_DUMP_DEPTH));
    }

    match value {
        YamlValue::Opaque(payload) => {
            if flags.contains(DumpFlags::OBJECT) {
                let inner = dump_inline(
                    &YamlValue::String(payload.clone()),
                    DumpFlags::NONE,
                    false,
                    depth + 1,
                )?;
                Ok(format!("!php/object {inner}"))
            } else if flags.contains(DumpFlags::EXCEPTION_ON_INVALID_TYPE) {
                Err(DumpError::UnsupportedType(
                    "Object support when dumping a YAML file has been disabled.".to_owned(),
                ))
            } else {
                Ok(dump_null(flags, root_level).to_owned())
            }
        }
        YamlValue::DateTime(dt) => Ok(dt.to_iso8601()),
        YamlValue::Tagged(tagged) => {
            let inner = dump_inline(tagged.value(), flags, false, depth + 1)?;
            Ok(format!("!{} {inner}", tagged.tag()))
        }
        YamlValue::Sequence(items) => dump_sequence(items, flags, depth + 1),
        YamlValue::Mapping(map) => {
            if map.is_object() {
                if flags.contains(DumpFlags::OBJECT_AS_MAP) {
                    dump_hash_map(map, flags, depth + 1)
                } else if flags.contains(DumpFlags::EXCEPTION_ON_INVALID_TYPE) {
                    Err(DumpError::UnsupportedType(
                        "Object support when dumping a YAML file has been disabled.".to_owned(),
                    ))
                } else {
                    Ok(dump_null(flags, root_level).to_owned())
                }
            } else if !map.is_empty() && !map.is_hash() {
                // Non-empty 0..N sequential mapping dumps as flow sequence like PHP arrays
                let mut out = Vec::with_capacity(map.len());
                for (_, val) in map {
                    let dumped = dump_inline(val, flags, false, depth + 1)?;
                    out.push(if dumped.is_empty() {
                        "null".to_owned()
                    } else {
                        dumped
                    });
                }
                Ok(format!("[{}]", out.join(", ")))
            } else if map.is_empty() && flags.contains(DumpFlags::EMPTY_ARRAY_AS_SEQUENCE) {
                Ok("[]".to_owned())
            } else {
                dump_hash_map(map, flags, depth + 1)
            }
        }
        YamlValue::Null => Ok(dump_null(flags, root_level).to_owned()),
        YamlValue::Bool(true) => Ok("true".to_owned()),
        YamlValue::Bool(false) => Ok("false".to_owned()),
        YamlValue::Int(n) => Ok(n.to_string()),
        YamlValue::Float(f) => {
            if f.is_nan() {
                Ok(".NaN".to_owned())
            } else if f.is_infinite() {
                Ok(if f.is_sign_negative() {
                    "-.Inf".to_owned()
                } else {
                    ".Inf".to_owned()
                })
            } else {
                Ok(format_php_float(*f))
            }
        }
        YamlValue::Binary(bytes) => Ok(format!("!!binary {}", BASE64_STANDARD.encode(bytes))),
        YamlValue::String(s) => Ok(dump_string(s, flags)),
    }
}

/// Formats a finite `f64` matching PHP's `var_export($float, true)` with `LC_NUMERIC=C`.
fn format_php_float(v: f64) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0.0".to_owned()
        } else {
            "0.0".to_owned()
        };
    }
    let s = format!("{v}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        format!("{s}.0")
    } else {
        s
    }
}

fn dump_string(value: &str, flags: DumpFlags) -> String {
    if is_php_numeric_string(value) && !value.contains(['\x0C', '\n', '\r', '\t', '\x0B']) {
        return format!("'{value}'");
    }
    if value.is_empty() {
        return "''".to_owned();
    }
    if is_binary_string(value) {
        return format!("!!binary {}", BASE64_STANDARD.encode(value.as_bytes()));
    }
    if escaper::requires_double_quoting(value) || flags.contains(DumpFlags::FORCE_DOUBLE_QUOTES_ON_VALUES) {
        return escaper::escape_with_double_quotes(value);
    }
    if escaper::requires_single_quoting(value) {
        let single_quoted = escaper::escape_with_single_quotes(value);
        if !value.contains('\'') {
            return single_quoted;
        }
        let double_quoted = escaper::escape_with_double_quotes(value);
        return if double_quoted.len() < single_quoted.len() {
            double_quoted
        } else {
            single_quoted
        };
    }
    if is_underscore_number(value)
        || is_octal_scalar(value)
        || is_hex_scalar(value)
        || YamlDateTime::matches_timestamp_syntax(value)
    {
        return escaper::escape_with_single_quotes(value);
    }
    value.to_owned()
}

fn dump_sequence(items: &[YamlValue], flags: DumpFlags, depth: usize) -> Result<String, DumpError> {
    if items.is_empty() && !flags.contains(DumpFlags::EMPTY_ARRAY_AS_SEQUENCE) {
        return Ok("{}".to_owned());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let dumped = dump_inline(item, flags, false, depth)?;
        out.push(if dumped.is_empty() {
            "null".to_owned()
        } else {
            dumped
        });
    }
    Ok(format!("[{}]", out.join(", ")))
}

fn dump_hash_map(map: &YamlMapping, flags: DumpFlags, depth: usize) -> Result<String, DumpError> {
    if map.is_empty() {
        return Ok("{}".to_owned());
    }
    let key_flags = flags.without(DumpFlags::FORCE_DOUBLE_QUOTES_ON_VALUES);
    let mut out = Vec::with_capacity(map.len());
    for (k, v) in map {
        let key_val = match k {
            YamlKey::Int(n) if flags.contains(DumpFlags::NUMERIC_KEY_AS_STRING) => {
                YamlValue::String(n.to_string())
            }
            YamlKey::Int(n) => YamlValue::Int(*n),
            YamlKey::String(s) => YamlValue::String(s.clone()),
        };
        let dumped_key = dump_inline(&key_val, key_flags, false, depth)?;
        let dumped_val = dump_inline(v, flags, false, depth)?;
        out.push(format!("{dumped_key}: {dumped_val}"));
    }
    Ok(format!("{{ {} }}", out.join(", ")))
}

fn dump_null(flags: DumpFlags, root_level: bool) -> &'static str {
    if flags.contains(DumpFlags::NULL_AS_TILDE) {
        "~"
    } else if flags.contains(DumpFlags::NULL_AS_EMPTY) && !root_level {
        ""
    } else {
        "null"
    }
}

/// Checks PHP's `Inline::isBinaryString()`: non-UTF-8 or control bytes other than
/// `\x00`, `\x07-\x0d`, `\x1B`, `\x20-\xff`.
pub(crate) fn is_binary_string(value: &str) -> bool {
    value
        .bytes()
        .any(|b| b != 0x00 && !(0x07..=0x0d).contains(&b) && b != 0x1B && b < 0x20)
}

/// Parses a YAML scalar starting at byte offset `*i` in `scalar`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_scalar(
    scalar: &str,
    flags: ParseFlags,
    delimiters: Option<&[u8]>,
    i: &mut usize,
    evaluate: bool,
    references: &mut HashMap<String, YamlValue>,
    is_quoted: &mut bool,
    state: &mut ParserState<'_>,
) -> Result<YamlValue, ParseError> {
    if let Some(quoted) = parse_quoted_scalar(scalar, i, is_quoted, state)? {
        if let Some(delims) = delimiters {
            let mut j = *i;
            let bytes = scalar.as_bytes();
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\n') {
                j += 1;
            }
            if j >= bytes.len() {
                let delim_str: String = delims.iter().map(|&b| b as char).collect();
                return Err(ParseError::new(
                    ParseErrorKind::Syntax,
                    format!("Unexpected end of line, expected one of \"{delim_str}\"."),
                    state.parsed_line_number + 1,
                    Some(scalar.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }
            if !delims.contains(&bytes[j]) {
                return Err(ParseError::new(
                    ParseErrorKind::Syntax,
                    format!("Unexpected characters ({}).", &scalar[*i..]),
                    state.parsed_line_number + 1,
                    Some(scalar.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }
        }
        return Ok(YamlValue::String(quoted));
    }

    *is_quoted = false;
    let output: String = if let Some(delims) = delimiters {
        let bytes = scalar.as_bytes();
        let mut len = 0usize;
        while *i + len < bytes.len() {
            let b = bytes[*i + len];
            if b == b'\n' || delims.contains(&b) {
                break;
            }
            len += 1;
        }
        let end = *i + len;
        if end >= bytes.len() || !delims.contains(&bytes[end]) {
            return Err(ParseError::new(
                ParseErrorKind::Syntax,
                format!("Malformed inline YAML string: \"{scalar}\"."),
                state.parsed_line_number + 1,
                None,
                state.parsed_filename.clone(),
            ));
        }
        let slice = trim_php(&scalar[*i..end]).to_owned();
        *i = end;
        slice
    } else {
        let rest = &scalar[*i..];
        *i += rest.len();
        strip_inline_comment(rest).to_owned()
    };

    if let Some(first) = output.as_bytes().first().copied()
        && matches!(first, b'@' | b'`' | b'|' | b'>' | b'%')
    {
        return Err(ParseError::new(
            ParseErrorKind::Syntax,
            format!(
                "The reserved indicator \"{}\" cannot start a plain scalar; you need to quote the scalar.",
                first as char
            ),
            state.parsed_line_number + 1,
            Some(output),
            state.parsed_filename.clone(),
        ));
    }

    if evaluate {
        evaluate_scalar(state, &output, flags, references, is_quoted)
    } else {
        Ok(YamlValue::String(output))
    }
}

/// Parses a single- or double-quoted YAML scalar at `*i`, returning `Ok(None)` if `*i` does not
/// start with a quote.
pub(crate) fn parse_quoted_scalar(
    scalar: &str,
    i: &mut usize,
    is_quoted: &mut bool,
    state: &ParserState<'_>,
) -> Result<Option<String>, ParseError> {
    let bytes = scalar.as_bytes();
    let Some(&quote) = bytes.get(*i) else {
        *is_quoted = false;
        return Ok(None);
    };
    if quote != b'"' && quote != b'\'' {
        *is_quoted = false;
        return Ok(None);
    }

    let Some(end_quote_pos) = scan_quoted_string_end(scalar, *i) else {
        return Err(ParseError::new(
            ParseErrorKind::Syntax,
            format!("Malformed inline YAML string: \"{}\".", &scalar[*i..]),
            state.parsed_line_number + 1,
            Some(scalar.to_owned()),
            state.parsed_filename.clone(),
        ));
    };

    let inner = &scalar[*i + 1..end_quote_pos];
    let unescaped = if quote == b'"' {
        unescaper::unescape_double_quoted_string(inner).map_err(|mut e| {
            e.set_parsed_line(state.parsed_line_number + 1);
            e.set_snippet(scalar.to_owned());
            if let Some(ref f) = state.parsed_filename {
                e.set_parsed_file(f.clone());
            }
            e
        })?
    } else {
        unescaper::unescape_single_quoted_string(inner)
    };

    *i = end_quote_pos + 1;
    *is_quoted = true;
    Ok(Some(unescaped))
}

/// Scans a single- or double-quoted string starting at `start` (which points at `"` or `'`),
/// returning the byte index of the closing quote, or `None` if unterminated.
pub(crate) fn scan_quoted_string_end(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let quote = *bytes.get(start)?;
    let mut pos = start + 1;
    if quote == b'"' {
        while pos < bytes.len() {
            match bytes[pos] {
                b'\\' => {
                    if pos + 1 >= bytes.len() {
                        return None;
                    }
                    // Advance past `\` and one full UTF-8 character
                    let next_slice = &s[pos + 1..];
                    let ch_len = next_slice.chars().next().map_or(1, char::len_utf8);
                    pos += 1 + ch_len;
                }
                b'"' => return Some(pos),
                _ => pos += 1,
            }
        }
        None
    } else if quote == b'\'' {
        while pos < bytes.len() {
            if bytes[pos] == b'\'' {
                if bytes.get(pos + 1) == Some(&b'\'') {
                    pos += 2;
                    continue;
                }
                return Some(pos);
            }
            pos += 1;
        }
        None
    } else {
        None
    }
}

fn parse_sequence(
    state: &mut ParserState<'_>,
    sequence: &str,
    flags: ParseFlags,
    i: &mut usize,
    references: &mut HashMap<String, YamlValue>,
) -> Result<YamlValue, ParseError> {
    state.enter_nesting_level(state.parsed_line_number + 1, None)?;
    let result = stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || {
        parse_sequence_inner(state, sequence, flags, i, references)
    });
    state.leave_nesting_level();
    result
}

fn parse_sequence_inner(
    state: &mut ParserState<'_>,
    sequence: &str,
    flags: ParseFlags,
    i: &mut usize,
    references: &mut HashMap<String, YamlValue>,
) -> Result<YamlValue, ParseError> {
    let mut output: Vec<YamlValue> = Vec::new();
    let bytes = sequence.as_bytes();
    let len = bytes.len();
    *i += 1;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum LastToken {
        None,
        Separator,
        Value,
    }
    let mut last_token = LastToken::None;

    let mut charged = 0;
    while *i < len {
        state.add_nodes(output.len() - charged, state.parsed_line_number + 1, None)?;
        charged = output.len();
        let ch = bytes[*i];
        if ch == b']' {
            return Ok(YamlValue::Sequence(output));
        }
        if ch == b',' || ch == b' ' {
            if ch == b',' && (last_token == LastToken::None || last_token == LastToken::Separator) {
                output.push(YamlValue::Null);
            } else if ch == b',' {
                last_token = LastToken::Separator;
            }
            *i += 1;
            continue;
        }

        let mut tag = parse_tag(sequence, i, flags, state)?;
        let anchor_ref = parse_anchor(sequence, i);
        if anchor_ref.is_some() && tag.is_none() {
            tag = parse_tag(sequence, i, flags, state)?;
        }

        if let Some(ref anchor) = anchor_ref
            && (*i >= len || bytes[*i] == b',' || bytes[*i] == b']')
        {
            let mut val = YamlValue::Null;
            references.insert(anchor.clone(), val.clone());
            state.anchor_node_counts.insert(anchor.clone(), 0);
            if let Some(tag_name) = tag
                && !tag_name.is_empty()
            {
                val = YamlValue::Tagged(Box::new(TaggedValue::new(tag_name, val)));
            }
            output.push(val);
            last_token = LastToken::Value;
            continue;
        }

        if *i >= len {
            break;
        }

        let node_count_before = state.node_count;
        let mut value = match bytes[*i] {
            b'[' => parse_sequence(state, sequence, flags, i, references)?,
            b'{' => parse_mapping(state, sequence, flags, i, references)?,
            _ => {
                let seg_end = find_any_byte(bytes, *i, b",]");
                let seg = &sequence[*i..seg_end];
                let evaluate = tag.is_none() && !is_embedded_php_key_mapping(seg);
                let offset = *i;
                let mut is_quoted = false;
                let mut val = parse_scalar(
                    sequence,
                    flags,
                    Some(b",]"),
                    i,
                    evaluate,
                    references,
                    &mut is_quoted,
                    state,
                )?;

                if let YamlValue::String(ref s) = val
                    && !is_quoted
                    && s.contains(": ")
                {
                    let mut embedded = String::from("{");
                    embedded.push_str(s);
                    let end = find_embedded_mapping_end(sequence, offset);
                    if *i < end {
                        embedded.push_str(&sequence[*i..end]);
                        *i = end;
                    }
                    embedded.push('}');
                    let mut pos = 0;
                    val = parse_mapping(state, &embedded, flags, &mut pos, references)?;
                }

                *i = i.saturating_sub(1);
                val
            }
        };

        if let Some(anchor) = anchor_ref {
            references.insert(anchor.clone(), value.clone());
            state
                .anchor_node_counts
                .insert(anchor, state.node_count.saturating_sub(node_count_before));
        }

        if let Some(tag_name) = tag
            && !tag_name.is_empty()
        {
            value = YamlValue::Tagged(Box::new(TaggedValue::new(tag_name, value)));
        }

        output.push(value);
        last_token = LastToken::Value;
        *i += 1;
    }

    Err(ParseError::new(
        ParseErrorKind::Syntax,
        format!("Malformed inline YAML string: \"{sequence}\"."),
        state.parsed_line_number + 1,
        None,
        state.parsed_filename.clone(),
    ))
}

fn is_embedded_php_key_mapping(seg: &str) -> bool {
    let rest = if let Some(r) = seg.strip_prefix("!php/const ") {
        r
    } else if let Some(r) = seg.strip_prefix("!php/enum ") {
        r
    } else {
        return false;
    };
    let bytes = rest.as_bytes();
    for idx in 1..bytes.len() {
        if bytes[idx] == b':' && bytes[idx - 1] != b':' {
            let mut j = idx + 1;
            if j < bytes.len() && bytes[j] == b' ' {
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
                if j < bytes.len() && !matches!(bytes[j], b' ' | b',' | b']') {
                    return true;
                }
            }
        }
    }
    false
}

fn find_embedded_mapping_end(sequence: &str, mut i: usize) -> usize {
    let bytes = sequence.as_bytes();
    let len = bytes.len();
    let mut closing_tags: Vec<u8> = Vec::new();
    let mut start = i;

    while i < len {
        match bytes[i] {
            b'[' => {
                closing_tags.push(b']');
                i += 1;
                start = i;
            }
            b'{' => {
                closing_tags.push(b'}');
                i += 1;
                start = i;
            }
            b',' => {
                if closing_tags.is_empty() {
                    return i;
                }
                i += 1;
                start = i;
            }
            b']' | b'}' => {
                if closing_tags.pop() != Some(bytes[i]) {
                    return i;
                }
                i += 1;
                start = i;
            }
            b'"' | b'\'' | b'&' | b'*' => {
                let end = i;
                i = start;
                while i <= end && i < len {
                    match bytes[i] {
                        b' ' | b'\t' | b':' => i += 1,
                        b'"' | b'\'' => {
                            let q = bytes[i];
                            i += 1;
                            while i < len && bytes[i] != q {
                                if bytes[i] == b'\\' && q == b'"' {
                                    i += 1;
                                }
                                i += 1;
                            }
                            if i < len {
                                i += 1;
                            }
                        }
                        b'&' | b'*' => {
                            i += 1;
                            while i < len
                                && !matches!(bytes[i], b' ' | b'\t' | b',' | b'[' | b']' | b'{' | b'}')
                            {
                                i += 1;
                            }
                        }
                        _ => {
                            while i < len && !matches!(bytes[i], b',' | b':' | b'[' | b']' | b'{' | b'}') {
                                i += 1;
                            }
                        }
                    }
                    start = i;
                }
            }
            _ => {
                while i < len
                    && !matches!(
                        bytes[i],
                        b',' | b'[' | b']' | b'{' | b'}' | b'"' | b'\'' | b'&' | b'*'
                    )
                {
                    i += 1;
                }
            }
        }
    }
    len
}

fn parse_mapping(
    state: &mut ParserState<'_>,
    mapping: &str,
    flags: ParseFlags,
    i: &mut usize,
    references: &mut HashMap<String, YamlValue>,
) -> Result<YamlValue, ParseError> {
    state.enter_nesting_level(state.parsed_line_number + 1, None)?;
    let result = stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || {
        parse_mapping_inner(state, mapping, flags, i, references)
    });
    state.leave_nesting_level();
    result
}

fn parse_mapping_inner(
    state: &mut ParserState<'_>,
    mapping: &str,
    flags: ParseFlags,
    i: &mut usize,
    references: &mut HashMap<String, YamlValue>,
) -> Result<YamlValue, ParseError> {
    let object_for_map = flags.contains(ParseFlags::OBJECT_FOR_MAP);
    let mut output = if object_for_map {
        YamlMapping::new_object()
    } else {
        YamlMapping::new()
    };
    let bytes = mapping.as_bytes();
    let len = bytes.len();
    *i += 1;
    let mut allow_overwrite = false;

    let mut charged = 0;
    while *i < len {
        state.add_nodes(output.len() - charged, state.parsed_line_number + 1, None)?;
        charged = output.len();
        match bytes[*i] {
            b' ' | b',' | b'\n' => {
                *i += 1;
                continue;
            }
            b'}' => {
                return Ok(YamlValue::Mapping(output));
            }
            _ => {}
        }

        let key_anchor = parse_anchor(mapping, i);
        if *i >= len {
            break;
        }

        // Complex mapping key check: `? ` / `?\t` / `[` / `{`
        if matches!(bytes[*i], b'[' | b'{')
            || (bytes[*i] == b'?' && matches!(bytes.get(*i + 1), Some(b' ' | b'\t')))
        {
            return Err(ParseError::new(
                ParseErrorKind::ComplexMapping,
                "Complex mappings are not supported.",
                state.parsed_line_number + 1,
                Some(mapping.to_owned()),
                None,
            ));
        }

        let offset_before_key = *i;
        let is_key_quoted = matches!(bytes[*i], b'"' | b'\'');
        let starts_php_tag =
            mapping[*i..].starts_with("!php/const ") || mapping[*i..].starts_with("!php/enum ");
        let key_delims: &[u8] = if is_key_quoted || starts_php_tag {
            b": "
        } else {
            b":"
        };
        let mut key_is_quoted_out = false;
        let raw_key_val = parse_scalar(
            mapping,
            flags,
            Some(key_delims),
            i,
            false,
            references,
            &mut key_is_quoted_out,
            state,
        )?;
        let raw_key = match raw_key_val {
            YamlValue::String(s) => s,
            _ => String::new(),
        };

        if offset_before_key == *i {
            return Err(ParseError::new(
                ParseErrorKind::Syntax,
                "Missing mapping key.",
                state.parsed_line_number + 1,
                Some(mapping.to_owned()),
                None,
            ));
        }

        if !is_key_quoted && raw_key.contains(',') {
            return Err(ParseError::new(
                ParseErrorKind::Syntax,
                format!("Malformed inline YAML string: \"{mapping}\"."),
                state.parsed_line_number + 1,
                None,
                state.parsed_filename.clone(),
            ));
        }

        let is_key_evaluated = !is_key_quoted
            && (raw_key == "!php/const"
                || raw_key == "!php/enum"
                || raw_key.starts_with('*')
                || raw_key.starts_with("!!binary "));

        let key: YamlKey = if is_key_evaluated {
            let mut key_expr = raw_key.clone();
            if key_expr.starts_with("!php/") {
                // Match `(?<!:):(?!:)`
                let tail_start = *i;
                let mut colon_pos = None;
                let mut scan = tail_start;
                while scan < len {
                    if bytes[scan] == b':' {
                        let prev_colon = scan > tail_start && bytes[scan - 1] == b':';
                        let next_colon = scan + 1 < len && bytes[scan + 1] == b':';
                        if !prev_colon && !next_colon {
                            colon_pos = Some(scan);
                            break;
                        }
                    }
                    scan += 1;
                }
                let Some(end) = colon_pos else {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        format!("Malformed inline YAML string: \"{mapping}\"."),
                        state.parsed_line_number + 1,
                        None,
                        state.parsed_filename.clone(),
                    ));
                };
                key_expr.push(' ');
                key_expr.push_str(trim_php(&mapping[tail_start..end]));
                *i = end;
            }
            let mut dummy_q = false;
            let evaluated = evaluate_scalar(state, &key_expr, flags, references, &mut dummy_q)?;
            value_to_mapping_key(evaluated, mapping, state)?
        } else {
            YamlKey::String(raw_key.clone())
        };

        if object_for_map
            && let YamlKey::String(ref ks) = key
            && ks.starts_with('\0')
        {
            return Err(ParseError::new(
                ParseErrorKind::Syntax,
                "Mapping keys starting with a NUL byte are not supported with the \"Yaml::PARSE_OBJECT_FOR_MAP\" flag.",
                state.parsed_line_number + 1,
                Some(mapping.to_owned()),
                None,
            ));
        }

        let Some(rel_colon) = mapping[*i..].find(':') else {
            break;
        };
        *i += rel_colon;

        let final_key = if !is_key_quoted && !is_key_evaluated {
            let mut dummy_q = false;
            let evaluated_key = evaluate_scalar(state, &raw_key, flags, references, &mut dummy_q)?;
            match &evaluated_key {
                YamlValue::Int(n) => YamlKey::Int(*n),
                YamlValue::String(s) if !raw_key.starts_with('!') || s == &raw_key => {
                    YamlKey::String(raw_key.clone())
                }
                _ if raw_key.is_empty() => YamlKey::String(String::new()),
                _ => {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "Implicit casting of incompatible mapping keys to strings is not supported. Quote your evaluable mapping keys instead.",
                        state.parsed_line_number + 1,
                        Some(mapping.to_owned()),
                        None,
                    ));
                }
            }
        } else {
            key
        };

        if !is_key_quoted {
            match bytes.get(*i + 1) {
                Some(b' ' | b',' | b'[' | b']' | b'{' | b'}' | b'\n') => {}
                _ => {
                    return Err(ParseError::new(
                        ParseErrorKind::Syntax,
                        "Colons must be followed by a space or an indication character (i.e. \" \", \",\", \"[\", \"]\", \"{\", \"}\").",
                        state.parsed_line_number + 1,
                        Some(mapping.to_owned()),
                        None,
                    ));
                }
            }
        }

        if let Some(anchor) = key_anchor {
            let anchor_val = match &final_key {
                YamlKey::Int(n) => YamlValue::Int(*n),
                YamlKey::String(s) => YamlValue::String(s.clone()),
            };
            references.insert(anchor.clone(), anchor_val);
            state.anchor_node_counts.insert(anchor, 0);
        }

        let is_merge_key = !is_key_quoted && !is_key_evaluated && raw_key == "<<";
        if is_merge_key {
            allow_overwrite = true;
        }

        while *i < len {
            if matches!(bytes[*i], b':' | b' ' | b'\n') {
                *i += 1;
                continue;
            }

            let mut tag = parse_tag(mapping, i, flags, state)?;
            let anchor_ref = parse_anchor(mapping, i);
            if anchor_ref.is_some() && tag.is_none() {
                tag = parse_tag(mapping, i, flags, state)?;
            }

            if let Some(ref anchor) = anchor_ref
                && (*i >= len || matches!(bytes[*i], b',' | b'}' | b'\n'))
            {
                let val = YamlValue::Null;
                references.insert(anchor.clone(), val.clone());
                state.anchor_node_counts.insert(anchor.clone(), 0);
                if !is_merge_key {
                    insert_mapping_entry(
                        &mut output,
                        final_key.clone(),
                        wrap_tag(tag, val),
                        allow_overwrite,
                        mapping,
                        state,
                    )?;
                }
                break;
            }

            if *i >= len {
                break;
            }

            let node_count_before = state.node_count;
            match bytes[*i] {
                b'[' => {
                    let value = parse_sequence(state, mapping, flags, i, references)?;
                    if let Some(anchor) = anchor_ref {
                        references.insert(anchor.clone(), value.clone());
                        state
                            .anchor_node_counts
                            .insert(anchor, state.node_count.saturating_sub(node_count_before));
                    }
                    if is_merge_key {
                        if let YamlValue::Sequence(items) = value {
                            for item in items {
                                match item {
                                    YamlValue::Mapping(m) => output.merge_missing(&m),
                                    YamlValue::Sequence(s) if s.is_empty() => {}
                                    _ => {
                                        return Err(ParseError::new(
                                            ParseErrorKind::MergeError,
                                            "Merge items must be arrays.",
                                            state.parsed_line_number + 1,
                                            Some(mapping.to_owned()),
                                            None,
                                        ));
                                    }
                                }
                            }
                        }
                    } else {
                        insert_mapping_entry(
                            &mut output,
                            final_key.clone(),
                            wrap_tag(tag, value),
                            allow_overwrite,
                            mapping,
                            state,
                        )?;
                    }
                }
                b'{' => {
                    let value = parse_mapping(state, mapping, flags, i, references)?;
                    if let Some(anchor) = anchor_ref {
                        references.insert(anchor.clone(), value.clone());
                        state
                            .anchor_node_counts
                            .insert(anchor, state.node_count.saturating_sub(node_count_before));
                    }
                    if is_merge_key {
                        if let YamlValue::Mapping(m) = value {
                            output.merge_missing(&m);
                        }
                    } else {
                        insert_mapping_entry(
                            &mut output,
                            final_key.clone(),
                            wrap_tag(tag, value),
                            allow_overwrite,
                            mapping,
                            state,
                        )?;
                    }
                }
                _ => {
                    let mut is_value_quoted = false;
                    let value = parse_scalar(
                        mapping,
                        flags,
                        Some(b",}\n"),
                        i,
                        tag.is_none(),
                        references,
                        &mut is_value_quoted,
                        state,
                    )?;
                    if let Some(anchor) = anchor_ref {
                        references.insert(anchor.clone(), value.clone());
                        state
                            .anchor_node_counts
                            .insert(anchor, state.node_count.saturating_sub(node_count_before));
                    }
                    if is_merge_key {
                        match value {
                            YamlValue::Mapping(m) => output.merge_missing(&m),
                            YamlValue::Sequence(s) if s.is_empty() => {}
                            _ => {
                                return Err(ParseError::new(
                                    ParseErrorKind::MergeError,
                                    "YAML merge keys used with a scalar value instead of an array.",
                                    state.parsed_line_number + 1,
                                    Some(mapping.to_owned()),
                                    None,
                                ));
                            }
                        }
                    } else {
                        insert_mapping_entry(
                            &mut output,
                            final_key.clone(),
                            wrap_tag(tag, value),
                            allow_overwrite,
                            mapping,
                            state,
                        )?;
                    }
                    *i = i.saturating_sub(1);
                }
            }
            *i += 1;
            break;
        }
    }

    Err(ParseError::new(
        ParseErrorKind::Syntax,
        format!("Malformed inline YAML string: \"{mapping}\"."),
        state.parsed_line_number + 1,
        None,
        state.parsed_filename.clone(),
    ))
}

fn wrap_tag(tag: Option<String>, value: YamlValue) -> YamlValue {
    match tag {
        Some(t) if !t.is_empty() => YamlValue::Tagged(Box::new(TaggedValue::new(t, value))),
        _ => value,
    }
}

fn insert_mapping_entry(
    output: &mut YamlMapping,
    key: YamlKey,
    value: YamlValue,
    allow_overwrite: bool,
    snippet: &str,
    state: &ParserState<'_>,
) -> Result<(), ParseError> {
    if !allow_overwrite && output.contains_key(&key) {
        return Err(ParseError::new(
            ParseErrorKind::DuplicateKey,
            format!("Duplicate key \"{key}\" detected."),
            state.parsed_line_number + 1,
            Some(snippet.to_owned()),
            None,
        ));
    }
    output.insert(key, value);
    Ok(())
}

pub(crate) fn value_to_mapping_key(
    val: YamlValue,
    snippet: &str,
    state: &ParserState<'_>,
) -> Result<YamlKey, ParseError> {
    match val {
        YamlValue::String(s) => Ok(YamlKey::String(s)),
        YamlValue::Int(n) => Ok(YamlKey::Int(n)),
        YamlValue::Float(_) => Err(ParseError::new(
            ParseErrorKind::Syntax,
            "Numeric keys are not supported. Quote your evaluable mapping keys instead.",
            state.parsed_line_number + 1,
            Some(snippet.to_owned()),
            None,
        )),
        _ => Err(ParseError::new(
            ParseErrorKind::Syntax,
            "Non-string keys are not supported. Quote your evaluable mapping keys instead.",
            state.parsed_line_number + 1,
            Some(snippet.to_owned()),
            None,
        )),
    }
}

/// Evaluates an unquoted scalar string into a typed [`YamlValue`].
pub(crate) fn evaluate_scalar(
    state: &mut ParserState<'_>,
    raw_scalar: &str,
    flags: ParseFlags,
    references: &HashMap<String, YamlValue>,
    is_quoted_string: &mut bool,
) -> Result<YamlValue, ParseError> {
    *is_quoted_string = false;
    let scalar = trim_php(raw_scalar);

    if let Some(after_star) = scalar.strip_prefix('*') {
        let ref_name = strip_inline_comment(after_star);
        if ref_name.is_empty() {
            return Err(ParseError::new(
                ParseErrorKind::ReferenceNotFound,
                "A reference must contain at least one character.",
                state.parsed_line_number + 1,
                Some(ref_name.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        let Some(ref_val) = references.get(ref_name) else {
            return Err(ParseError::new(
                ParseErrorKind::ReferenceNotFound,
                format!("Reference \"{ref_name}\" does not exist."),
                state.parsed_line_number + 1,
                Some(ref_name.to_owned()),
                state.parsed_filename.clone(),
            ));
        };
        // Count the alias before its value is copied, so a copy past the byte limit is never made.
        state.count_alias(ref_name, ref_val, state.parsed_line_number + 1, None)?;
        return Ok(ref_val.clone());
    }

    let lower = scalar.to_ascii_lowercase();
    if scalar.is_empty() || lower == "null" || scalar == "~" {
        return Ok(YamlValue::Null);
    }
    if lower == "true" {
        return Ok(YamlValue::Bool(true));
    }
    if lower == "false" {
        return Ok(YamlValue::Bool(false));
    }

    let first_byte = scalar.as_bytes()[0];
    if first_byte == b'!' {
        return evaluate_bang_scalar(state, scalar, flags, is_quoted_string);
    }

    // Octal: ^(\+|-)?0o[0-7_]+$
    if let Some(oct_val) = parse_octal_scalar(scalar) {
        return Ok(oct_val);
    }

    if matches!(first_byte, b'+' | b'-' | b'.') || first_byte.is_ascii_digit() {
        let mut normalized = scalar.to_owned();
        if is_decimal_int_with_underscores(scalar) {
            normalized = scalar.replace('_', "");
            if let Some(stripped) = normalized.strip_prefix('+') {
                normalized = stripped.to_owned();
            }
        }

        // Pure decimal digits or negative decimal digits
        if is_ascii_digits(&normalized) || (normalized.starts_with('-') && is_ascii_digits(&normalized[1..]))
        {
            if let Ok(parsed) = normalized.parse::<i64>()
                && normalized == parsed.to_string()
            {
                return Ok(YamlValue::Int(parsed));
            }
            return Ok(YamlValue::String(normalized));
        }

        // Hex or PHP numeric float/scientific
        if is_hex_scalar(&normalized) {
            let clean = normalized.replace('_', "");
            return Ok(parse_hex_number(&clean[2..]));
        }
        if is_php_numeric_string(&normalized) {
            let clean = normalized.replace('_', "");
            if let Ok(f) = clean.parse::<f64>() {
                return Ok(YamlValue::Float(f));
            }
        }

        if lower == ".inf" {
            return Ok(YamlValue::Float(f64::INFINITY));
        }
        if lower == ".nan" {
            return Ok(YamlValue::Float(f64::NAN));
        }
        if lower == "-.inf" {
            return Ok(YamlValue::Float(f64::NEG_INFINITY));
        }

        if is_underscore_number(&normalized) {
            let clean = normalized.replace('_', "");
            if let Ok(f) = clean.parse::<f64>() {
                return Ok(YamlValue::Float(f));
            }
        }

        if YamlDateTime::matches_timestamp_syntax(&normalized) {
            if flags.contains(ParseFlags::DATETIME_AS_STRING) {
                return Ok(YamlValue::String(normalized));
            }
            let dt = YamlDateTime::parse(&normalized).map_err(|mut e| {
                e.set_parsed_line(state.parsed_line_number + 1);
                e.set_snippet(normalized.clone());
                if let Some(ref f) = state.parsed_filename {
                    e.set_parsed_file(f.clone());
                }
                e
            })?;
            if flags.contains(ParseFlags::DATETIME) {
                return Ok(YamlValue::DateTime(dt));
            }
            return Ok(dt.to_timestamp_value());
        }
    }

    Ok(YamlValue::String(scalar.to_owned()))
}

fn evaluate_bang_scalar(
    state: &mut ParserState<'_>,
    scalar: &str,
    flags: ParseFlags,
    is_quoted_string: &mut bool,
) -> Result<YamlValue, ParseError> {
    if scalar == "!!str" || scalar == "!!binary" {
        return Ok(YamlValue::String(String::new()));
    }
    if let Some(rest) = scalar.strip_prefix("!!str ") {
        let mut i = 0;
        if let Some(unquoted) = parse_quoted_scalar(rest, &mut i, is_quoted_string, state)? {
            return Ok(YamlValue::String(unquoted));
        }
        return Ok(YamlValue::String(rest.to_owned()));
    }
    if let Some(rest) = scalar.strip_prefix("! ") {
        return Ok(YamlValue::String(rest.to_owned()));
    }
    if scalar.starts_with("!php/object") {
        if flags.contains(ParseFlags::OBJECT) {
            let payload = php_tag_payload(scalar, "!php/object", 12, 12, state)?;
            let mut i = 0;
            let mut q = false;
            let mut empty_refs = HashMap::new();
            let serialized = parse_scalar(
                payload,
                ParseFlags::NONE,
                None,
                &mut i,
                true,
                &mut empty_refs,
                &mut q,
                state,
            )?;
            let payload = match serialized {
                YamlValue::String(s) => s,
                YamlValue::Int(n) => n.to_string(),
                YamlValue::Float(f) => format_php_float(f),
                YamlValue::Bool(b) => if b { "1" } else { "" }.to_owned(),
                YamlValue::Null => String::new(),
                other => {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidType,
                        format!(
                            "The \"!php/object\" tag only supports a string value, got \"{}\".",
                            debug_type_name(&other)
                        ),
                        state.parsed_line_number + 1,
                        Some(scalar.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
            };
            // Documented security divergence: never instantiate PHP objects; preserve payload
            // safely inside an inert TaggedValue("php/object", String).
            return Ok(YamlValue::Tagged(Box::new(TaggedValue::new(
                "php/object",
                YamlValue::String(payload),
            ))));
        }
        if flags.contains(ParseFlags::EXCEPTION_ON_INVALID_TYPE) {
            return Err(ParseError::new(
                ParseErrorKind::InvalidType,
                "Object support when parsing a YAML file has been disabled.",
                state.parsed_line_number + 1,
                Some(scalar.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        return Ok(YamlValue::Null);
    }
    if scalar.starts_with("!php/const") {
        if flags.contains(ParseFlags::CONSTANT) {
            let payload = php_tag_payload(scalar, "!php/const", 11, 11, state)?;
            let mut i = 0;
            let mut q = false;
            let mut empty_refs = HashMap::new();
            let const_val = parse_scalar(
                payload,
                ParseFlags::NONE,
                None,
                &mut i,
                false,
                &mut empty_refs,
                &mut q,
                state,
            )?;
            let const_name = match const_val {
                YamlValue::String(s) => s,
                other => {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidType,
                        format!(
                            "The \"!php/const\" tag only supports a string value, got \"{}\".",
                            debug_type_name(&other)
                        ),
                        state.parsed_line_number + 1,
                        Some(scalar.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
            };
            if let Some(resolved) = state.constants.get_constant(&const_name) {
                return Ok(resolved.clone());
            }
            return Err(ParseError::new(
                ParseErrorKind::InvalidType,
                format!("The constant \"{const_name}\" is not defined."),
                state.parsed_line_number + 1,
                Some(scalar.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        if flags.contains(ParseFlags::EXCEPTION_ON_INVALID_TYPE) {
            return Err(ParseError::new(
                ParseErrorKind::InvalidType,
                format!(
                    "The string \"{scalar}\" could not be parsed as a constant. Did you forget to pass the \"Yaml::PARSE_CONSTANT\" flag to the parser?"
                ),
                state.parsed_line_number + 1,
                Some(scalar.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        return Ok(YamlValue::Null);
    }
    if scalar.starts_with("!php/enum") {
        if flags.contains(ParseFlags::CONSTANT) {
            let payload = php_tag_payload(scalar, "!php/enum", 11, 10, state)?;
            let mut i = 0;
            let mut q = false;
            let mut empty_refs = HashMap::new();
            let enum_val = parse_scalar(
                payload,
                ParseFlags::NONE,
                None,
                &mut i,
                false,
                &mut empty_refs,
                &mut q,
                state,
            )?;
            let mut enum_name = match enum_val {
                YamlValue::String(s) => s,
                other => {
                    return Err(ParseError::new(
                        ParseErrorKind::InvalidType,
                        format!(
                            "The \"!php/enum\" tag only supports a string value, got \"{}\".",
                            debug_type_name(&other)
                        ),
                        state.parsed_line_number + 1,
                        Some(scalar.to_owned()),
                        state.parsed_filename.clone(),
                    ));
                }
            };
            let (enum_type, has_case) = match enum_name.split_once("::") {
                Some((ty, _)) => (ty.to_owned(), true),
                None => (enum_name.clone(), false),
            };
            if !state.constants.has_enum(&enum_type) {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidType,
                    format!("The enum \"{enum_type}\" is not defined."),
                    state.parsed_line_number + 1,
                    Some(scalar.to_owned()),
                    state.parsed_filename.clone(),
                ));
            }
            if !has_case {
                let cases = state
                    .constants
                    .get_enum_cases(&enum_type)
                    .map(<[YamlValue]>::to_vec)
                    .unwrap_or_default();
                return Ok(YamlValue::Sequence(cases));
            }
            let use_value = if let Some(stripped) = enum_name.strip_suffix("->value") {
                enum_name = stripped.to_owned();
                true
            } else {
                false
            };
            let Some(case_val) = state.constants.get_enum_case(&enum_name) else {
                return Err(ParseError::new(
                    ParseErrorKind::InvalidType,
                    format!("The string \"{enum_name}\" is not the name of a valid enum."),
                    state.parsed_line_number + 1,
                    Some(scalar.to_owned()),
                    state.parsed_filename.clone(),
                ));
            };
            if !use_value {
                return Ok(case_val.clone());
            }
            if let Some(backed) = state.constants.get_backed_enum_value(&enum_name) {
                return Ok(backed.clone());
            }
            return Err(ParseError::new(
                ParseErrorKind::InvalidType,
                format!("The enum \"{enum_name}\" defines no value next to its name."),
                state.parsed_line_number + 1,
                Some(scalar.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        if flags.contains(ParseFlags::EXCEPTION_ON_INVALID_TYPE) {
            return Err(ParseError::new(
                ParseErrorKind::InvalidType,
                format!(
                    "The string \"{scalar}\" could not be parsed as an enum. Did you forget to pass the \"Yaml::PARSE_CONSTANT\" flag to the parser?"
                ),
                state.parsed_line_number + 1,
                Some(scalar.to_owned()),
                state.parsed_filename.clone(),
            ));
        }
        return Ok(YamlValue::Null);
    }
    if scalar == "!!null" {
        return Ok(YamlValue::Null);
    }
    if scalar.starts_with("!!null ") {
        let val = parse_tagged_value(scalar, 7, state)?;
        return resolve_tagged_null(&val, state);
    }
    if scalar.starts_with("!!bool ") {
        let val = parse_tagged_value(scalar, 7, state)?;
        return resolve_tagged_bool(&val, state);
    }
    if scalar.starts_with("!!int ") {
        let val = parse_tagged_value(scalar, 6, state)?;
        return resolve_tagged_int(&val, state);
    }
    if scalar.starts_with("!!float ") {
        let val = parse_tagged_value(scalar, 8, state)?;
        return resolve_tagged_float(&val, state);
    }
    if let Some(rest) = scalar.strip_prefix("!!binary ") {
        return evaluate_binary_scalar(rest, state);
    }

    Err(ParseError::new(
        ParseErrorKind::UnsupportedTag,
        format!("The string \"{scalar}\" could not be parsed as it uses an unsupported built-in tag."),
        state.parsed_line_number,
        Some(scalar.to_owned()),
        state.parsed_filename.clone(),
    ))
}

/// Returns the text after a `!php/object`, `!php/const` or `!php/enum` tag.
///
/// PHP equivalent: `substr($scalar, $offset)` behind its `isset($scalar[$min_length])` check, where
/// `$min_length` is the shortest input that still has a value. A character that straddles the byte
/// offset leaves no complete text, and PHP's byte string could never name a constant, an enum or a
/// serialized object, so the tag is reported as missing its value.
fn php_tag_payload<'a>(
    scalar: &'a str,
    tag: &str,
    min_length: usize,
    offset: usize,
    state: &ParserState<'_>,
) -> Result<&'a str, ParseError> {
    let missing = || {
        ParseError::new(
            ParseErrorKind::Syntax,
            format!("Missing value for tag \"{tag}\"."),
            state.parsed_line_number + 1,
            Some(scalar.to_owned()),
            state.parsed_filename.clone(),
        )
    };
    if scalar.len() <= min_length {
        return Err(missing());
    }
    scalar.get(offset..).ok_or_else(missing)
}

/// Evaluates a built-in tag applied to a block scalar value.
pub(crate) fn evaluate_tagged_scalar(
    tag: &str,
    value: &str,
    state: &ParserState<'_>,
) -> Result<YamlValue, ParseError> {
    match tag {
        "!!str" => Ok(YamlValue::String(value.to_owned())),
        "!!binary" => evaluate_binary_scalar(value, state),
        "!!null" => resolve_tagged_null(value, state),
        "!!bool" => resolve_tagged_bool(value, state),
        "!!int" => resolve_tagged_int(value, state),
        "!!float" => resolve_tagged_float(value, state),
        _ => Err(ParseError::new(
            ParseErrorKind::UnsupportedTag,
            format!("The built-in tag \"{tag}\" is not implemented."),
            state.parsed_line_number + 1,
            Some(value.to_owned()),
            state.parsed_filename.clone(),
        )),
    }
}

/// Decodes a `!!binary` base64 scalar, returning `YamlValue::String` if the decoded bytes are
/// valid UTF-8 and `YamlValue::Binary` otherwise (matching PHP's string/binary parity).
pub(crate) fn evaluate_binary_scalar(scalar: &str, state: &ParserState<'_>) -> Result<YamlValue, ParseError> {
    let mut normalized: String = scalar.chars().filter(|c| !c.is_ascii_whitespace()).collect();

    if matches!(normalized.as_bytes().first(), Some(b'"' | b'\'')) {
        let mut i = 0;
        let mut q = false;
        if let Some(unquoted) = parse_quoted_scalar(&normalized, &mut i, &mut q, state)? {
            normalized = unquoted;
        }
    }

    if normalized.is_empty() {
        return Ok(YamlValue::String(String::new()));
    }

    if !normalized.len().is_multiple_of(4) {
        return Err(ParseError::new(
            ParseErrorKind::InvalidTagValue,
            format!(
                "The normalized base64 encoded data (data without whitespace characters) length must be a multiple of four ({} bytes given).",
                normalized.len()
            ),
            state.parsed_line_number + 1,
            Some(scalar.to_owned()),
            state.parsed_filename.clone(),
        ));
    }

    if !is_valid_base64_pattern(&normalized) {
        return Err(ParseError::new(
            ParseErrorKind::InvalidTagValue,
            format!("The base64 encoded data ({normalized}) contains invalid characters."),
            state.parsed_line_number + 1,
            Some(scalar.to_owned()),
            state.parsed_filename.clone(),
        ));
    }

    let decoded = BASE64_STANDARD.decode(&normalized).map_err(|_| {
        ParseError::new(
            ParseErrorKind::InvalidTagValue,
            format!("The base64 encoded data ({normalized}) contains invalid characters."),
            state.parsed_line_number + 1,
            Some(scalar.to_owned()),
            state.parsed_filename.clone(),
        )
    })?;

    match String::from_utf8(decoded) {
        Ok(s) => Ok(YamlValue::String(s)),
        Err(err) => Ok(YamlValue::Binary(err.into_bytes())),
    }
}

fn is_valid_base64_pattern(s: &str) -> bool {
    let trimmed = s.strip_suffix("==").or_else(|| s.strip_suffix('=')).unwrap_or(s);
    !trimmed.is_empty()
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

fn parse_tagged_value(scalar: &str, offset: usize, state: &ParserState<'_>) -> Result<String, ParseError> {
    let value = &scalar[offset..];
    let mut i = 0;
    let mut q = false;
    let Some(unquoted) = parse_quoted_scalar(value, &mut i, &mut q, state)? else {
        return Ok(value.to_owned());
    };
    if i != value.len() {
        return Err(ParseError::new(
            ParseErrorKind::Syntax,
            format!("Unexpected characters near \"{}\".", &value[i..]),
            state.parsed_line_number + 1,
            Some(scalar.to_owned()),
            state.parsed_filename.clone(),
        ));
    }
    Ok(unquoted)
}

fn resolve_tagged_null(value: &str, state: &ParserState<'_>) -> Result<YamlValue, ParseError> {
    if matches!(value, "" | "~" | "null" | "Null" | "NULL") {
        return Ok(YamlValue::Null);
    }
    Err(invalid_tag_value("!!null", value, state))
}

fn resolve_tagged_bool(value: &str, state: &ParserState<'_>) -> Result<YamlValue, ParseError> {
    match value {
        "true" | "True" | "TRUE" => Ok(YamlValue::Bool(true)),
        "false" | "False" | "FALSE" => Ok(YamlValue::Bool(false)),
        _ => Err(invalid_tag_value("!!bool", value, state)),
    }
}

fn resolve_tagged_int(value: &str, state: &ParserState<'_>) -> Result<YamlValue, ParseError> {
    let parsed: Option<Result<i64, ()>> = if let Some(oct) = value.strip_prefix("0o") {
        if !oct.is_empty() && oct.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
            Some(i64::from_str_radix(oct, 8).map_err(|_| ()))
        } else {
            None
        }
    } else if let Some(hex) = value.strip_prefix("0x") {
        if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            Some(i64::from_str_radix(hex, 16).map_err(|_| ()))
        } else {
            None
        }
    } else if is_signed_digits(value) {
        let cleaned = value.strip_prefix('+').unwrap_or(value);
        Some(cleaned.parse::<i64>().map_err(|_| ()))
    } else {
        None
    };

    match parsed {
        Some(Ok(n)) => Ok(YamlValue::Int(n)),
        Some(Err(())) => Err(ParseError::new(
            ParseErrorKind::InvalidTagValue,
            format!("The integer \"{value}\" is out of range."),
            state.parsed_line_number + 1,
            Some(value.to_owned()),
            state.parsed_filename.clone(),
        )),
        None => Err(invalid_tag_value("!!int", value, state)),
    }
}

fn resolve_tagged_float(value: &str, state: &ParserState<'_>) -> Result<YamlValue, ParseError> {
    if is_yaml_tagged_float(value)
        && let Ok(f) = value.parse::<f64>()
    {
        return Ok(YamlValue::Float(f));
    }
    match value {
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => Ok(YamlValue::Float(f64::INFINITY)),
        "-.inf" | "-.Inf" | "-.INF" => Ok(YamlValue::Float(f64::NEG_INFINITY)),
        ".nan" | ".NaN" | ".NAN" => Ok(YamlValue::Float(f64::NAN)),
        _ => Err(invalid_tag_value("!!float", value, state)),
    }
}

fn invalid_tag_value(tag: &str, value: &str, state: &ParserState<'_>) -> ParseError {
    ParseError::new(
        ParseErrorKind::InvalidTagValue,
        format!("The value \"{value}\" is not a valid \"{tag}\" value."),
        state.parsed_line_number + 1,
        Some(value.to_owned()),
        state.parsed_filename.clone(),
    )
}

fn parse_anchor(value: &str, i: &mut usize) -> Option<String> {
    let bytes = value.as_bytes();
    if bytes.get(*i) != Some(&b'&') {
        return None;
    }
    let ref_start = *i + 1;
    let mut ref_end = ref_start;
    while ref_end < bytes.len()
        && !matches!(
            bytes[ref_end],
            b' ' | b'\t' | b',' | b'[' | b']' | b'{' | b'}' | b'\n'
        )
    {
        ref_end += 1;
    }
    if ref_end == ref_start {
        return None;
    }
    let anchor = value[ref_start..ref_end].to_owned();
    let mut next = ref_end;
    while next < bytes.len() && bytes[next].is_ascii_whitespace() {
        next += 1;
    }
    *i = next;
    Some(anchor)
}

fn parse_tag(
    value: &str,
    i: &mut usize,
    flags: ParseFlags,
    state: &ParserState<'_>,
) -> Result<Option<String>, ParseError> {
    let bytes = value.as_bytes();
    if bytes.get(*i) != Some(&b'!') {
        return Ok(None);
    }

    let tag_start = *i + 1;
    let mut tag_end = tag_start;
    while tag_end < bytes.len()
        && !matches!(
            bytes[tag_end],
            b' ' | b'\t' | b'\n' | b'[' | b']' | b'{' | b'}' | b','
        )
    {
        tag_end += 1;
    }
    let tag = &value[tag_start..tag_end];
    let mut next_offset = tag_end;
    while next_offset < bytes.len() && bytes[next_offset] == b' ' {
        next_offset += 1;
    }

    if tag.is_empty() && (next_offset >= bytes.len() || matches!(bytes[next_offset], b']' | b'}' | b',')) {
        return Err(ParseError::new(
            ParseErrorKind::Syntax,
            "Using the unquoted scalar value \"!\" is not supported. You must quote it.",
            state.parsed_line_number + 1,
            Some(value.to_owned()),
            state.parsed_filename.clone(),
        ));
    }

    let followed_by_collection = matches!(bytes.get(next_offset), Some(b'[' | b'{'));
    if !tag.is_empty()
        && !followed_by_collection
        && (tag.starts_with('!') || matches!(tag, "str" | "php/const" | "php/enum" | "php/object"))
    {
        return Ok(None);
    }

    *i = next_offset;

    if tag.starts_with('!') {
        return Err(ParseError::new(
            ParseErrorKind::UnsupportedTag,
            format!("The built-in tag \"!{tag}\" is not implemented."),
            state.parsed_line_number + 1,
            Some(value.to_owned()),
            state.parsed_filename.clone(),
        ));
    }

    if tag.is_empty() || flags.contains(ParseFlags::CUSTOM_TAGS) {
        return Ok(Some(tag.to_owned()));
    }

    Err(ParseError::new(
        ParseErrorKind::CustomTagsDisabled,
        format!(
            "Tags support is not enabled. Enable the \"Yaml::PARSE_CUSTOM_TAGS\" flag to use \"!{tag}\"."
        ),
        state.parsed_line_number + 1,
        Some(value.to_owned()),
        state.parsed_filename.clone(),
    ))
}

fn debug_type_name(val: &YamlValue) -> &'static str {
    match val {
        YamlValue::Null => "null",
        YamlValue::Bool(_) => "bool",
        YamlValue::Int(_) => "int",
        YamlValue::Float(_) => "float",
        YamlValue::String(_) | YamlValue::Binary(_) => "string",
        YamlValue::Sequence(_) | YamlValue::Mapping(_) => "array",
        YamlValue::DateTime(_) => "DateTimeImmutable",
        YamlValue::Tagged(_) => "TaggedValue",
        YamlValue::Opaque(_) => "object",
    }
}

/// Strips inline comments matching `/(?<![ \t])[ \t]++#/`.
pub(crate) fn strip_inline_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b' ' | b'\t') {
            let ws_start = i;
            let preceded_by_ws = ws_start > 0 && matches!(bytes[ws_start - 1], b' ' | b'\t');
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                i += 1;
            }
            if !preceded_by_ws && i < bytes.len() && bytes[i] == b'#' {
                return &s[..ws_start];
            }
        } else {
            i += 1;
        }
    }
    s
}

fn strip_trailing_comment_after_ws(rest: &str) -> &str {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'#' {
        ""
    } else {
        rest
    }
}

/// PHP `trim()` strips `" \n\r\t\v\x00"`.
pub(crate) fn trim_php(s: &str) -> &str {
    s.trim_matches([' ', '\n', '\r', '\t', '\x0B', '\x00'])
}

fn find_any_byte(bytes: &[u8], start: usize, needles: &[u8]) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if needles.contains(&bytes[i]) {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_signed_digits(s: &str) -> bool {
    let rest = s.strip_prefix('+').or_else(|| s.strip_prefix('-')).unwrap_or(s);
    is_ascii_digits(rest)
}

fn is_decimal_int_with_underscores(s: &str) -> bool {
    let rest = s.strip_prefix('+').or_else(|| s.strip_prefix('-')).unwrap_or(s);
    let bytes = rest.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_digit()
        && bytes[1..].iter().all(|b| b.is_ascii_digit() || *b == b'_')
}

fn is_underscore_number(s: &str) -> bool {
    let rest = s.strip_prefix('+').or_else(|| s.strip_prefix('-')).unwrap_or(s);
    let bytes = rest.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return false;
    }
    let mut i = 1;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    if i == bytes.len() {
        return true;
    }
    if bytes[i] != b'.' {
        return false;
    }
    i += 1;
    let frac_start = i;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    i == bytes.len() && i > frac_start
}

fn is_octal_scalar(s: &str) -> bool {
    let rest = s.strip_prefix('+').or_else(|| s.strip_prefix('-')).unwrap_or(s);
    let Some(oct) = rest.strip_prefix("0o") else {
        return false;
    };
    !oct.is_empty() && oct.bytes().all(|b| (b'0'..=b'7').contains(&b) || b == b'_')
}

fn parse_octal_scalar(s: &str) -> Option<YamlValue> {
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let oct = rest.strip_prefix("0o")?;
    if oct.is_empty() || !oct.bytes().all(|b| (b'0'..=b'7').contains(&b) || b == b'_') {
        return None;
    }
    let clean = oct.replace('_', "");
    if clean.is_empty() {
        return Some(YamlValue::Int(0));
    }
    if let Ok(val) = i64::from_str_radix(&clean, 8) {
        Some(YamlValue::Int(if neg { -val } else { val }))
    } else {
        // Matches PHP octdec() returning float on overflow
        let mut acc = 0.0f64;
        for b in clean.bytes() {
            acc = acc * 8.0 + f64::from(b - b'0');
        }
        Some(YamlValue::Float(if neg { -acc } else { acc }))
    }
}

fn is_hex_scalar(s: &str) -> bool {
    let Some(hex) = s.strip_prefix("0x") else {
        return false;
    };
    !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_')
}

fn parse_hex_number(clean_hex: &str) -> YamlValue {
    if clean_hex.is_empty() {
        return YamlValue::Int(0);
    }
    if let Ok(val) = i64::from_str_radix(clean_hex, 16) {
        YamlValue::Int(val)
    } else {
        let mut acc = 0.0f64;
        for b in clean_hex.bytes() {
            let d = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => 0,
            };
            acc = acc * 16.0 + f64::from(d);
        }
        YamlValue::Float(acc)
    }
}

fn is_yaml_tagged_float(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    if i >= bytes.len() {
        return false;
    }
    if bytes[i] == b'.' {
        i += 1;
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return false;
        }
    } else if bytes[i].is_ascii_digit() {
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
    } else {
        return false;
    }

    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }

    i == bytes.len()
}

/// Matches PHP 8.x `is_numeric($string)`.
fn is_php_numeric_string(s: &str) -> bool {
    let trimmed = s.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    if trimmed.is_empty() {
        return false;
    }
    is_yaml_tagged_float(trimmed)
}
