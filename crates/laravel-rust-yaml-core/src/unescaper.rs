//! Unescaping rules for single-quoted and double-quoted YAML strings.
//!
//! Provenance: ported from `Symfony\Component\Yaml\Unescaper` in `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use crate::error::{ParseError, ParseErrorKind};

/// Unescapes a single-quoted YAML string (replacing `''` with `'`).
///
/// PHP equivalent: `Unescaper::unescapeSingleQuotedString()`.
#[must_use]
pub fn unescape_single_quoted_string(value: &str) -> String {
    value.replace("''", "'")
}

/// Unescapes a double-quoted YAML string according to YAML 1.2 escape rules.
///
/// PHP equivalent: `Unescaper::unescapeDoubleQuotedString()`.
///
/// # Errors
///
/// Returns [`ParseError`] when an unknown escape sequence is encountered.
pub fn unescape_double_quoted_string(value: &str) -> Result<String, ParseError> {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }

        let Some((_, next_ch)) = chars.next() else {
            // Trailing lone backslash is left unchanged by PHP's regex `\\(...)`.
            out.push('\\');
            break;
        };

        match next_ch {
            '0' => out.push('\x00'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            't' | '\t' => out.push('\t'),
            'n' => out.push('\n'),
            'v' => out.push('\x0B'),
            'f' => out.push('\x0C'),
            'r' => out.push('\r'),
            'e' => out.push('\x1B'),
            ' ' => out.push(' '),
            '"' => out.push('"'),
            '/' => out.push('/'),
            '\\' => out.push('\\'),
            'N' => out.push('\u{0085}'),
            '_' => out.push('\u{00A0}'),
            'L' => out.push('\u{2028}'),
            'P' => out.push('\u{2029}'),
            'x' => {
                if let Some(code) = take_hex_digits(value, idx + 2, 2) {
                    push_utf8_codepoint(&mut out, code);
                    for _ in 0..2 {
                        chars.next();
                    }
                } else {
                    return Err(unknown_escape(&format!("\\{next_ch}")));
                }
            }
            'u' => {
                if let Some(code) = take_hex_digits(value, idx + 2, 4) {
                    push_utf8_codepoint(&mut out, code);
                    for _ in 0..4 {
                        chars.next();
                    }
                } else {
                    return Err(unknown_escape(&format!("\\{next_ch}")));
                }
            }
            'U' => {
                if let Some(code) = take_hex_digits(value, idx + 2, 8) {
                    push_utf8_codepoint(&mut out, code);
                    for _ in 0..8 {
                        chars.next();
                    }
                } else {
                    return Err(unknown_escape(&format!("\\{next_ch}")));
                }
            }
            other => {
                return Err(unknown_escape(&format!("\\{other}")));
            }
        }
    }

    Ok(out)
}

fn take_hex_digits(s: &str, start: usize, len: usize) -> Option<u32> {
    let slice = s.get(start..start + len)?;
    if !slice.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(slice, 16).ok()
}

fn push_utf8_codepoint(out: &mut String, code: u32) {
    let wrapped = code % 0x20_0000;
    if let Some(ch) = char::from_u32(wrapped) {
        out.push(ch);
    } else {
        out.push(char::REPLACEMENT_CHARACTER);
    }
}

fn unknown_escape(seq: &str) -> ParseError {
    ParseError::new(
        ParseErrorKind::Syntax,
        format!("Found unknown escape character \"{seq}\"."),
        -1,
        None,
        None,
    )
}
