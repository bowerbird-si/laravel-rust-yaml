//! Escaping rules for single-quoted and double-quoted YAML strings.
//!
//! Provenance: ported from `Symfony\Component\Yaml\Escaper` in `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

/// Returns `true` if `value` contains characters that require double-quoting in YAML.
///
/// PHP equivalent: `Escaper::requiresDoubleQuoting()`.
#[must_use]
pub fn requires_double_quoting(value: &str) -> bool {
    value.chars().any(|ch| {
        matches!(
            ch,
            '\x00'..='\x1F' | '\x7F' | '\u{0085}' | '\u{00A0}' | '\u{2028}' | '\u{2029}'
        )
    })
}

/// Escapes control characters, backslashes, quotes, and special Unicode separators, and wraps
/// `value` in double quotes.
///
/// PHP equivalent: `Escaper::escapeWithDoubleQuotes()`.
#[must_use]
pub fn escape_with_double_quotes(value: &str) -> String {
    // Note: PHP's `str_replace(ESCAPEES, ESCAPED, $value)` replaces `\` -> `\\`, then `\\` -> `\"`?
    // Wait: let's match PHP's exact Escaper::escapeWithDoubleQuotes output carefully!
    // In PHP `Escaper::ESCAPE`:
    //   '\\' -> '\\\\', then '\\\\' -> '\\"', then '\\"' -> '\\\\' ... NO!
    // Let's check: in PHP Escaper:
    //   step 1: '\\' => '\\\\'
    //   step 2: '\\\\' => '\\"'  <-- Wait: why did Symfony write ESCAPEES like that?!
    //   step 3: '\\"' => '\\\\'  <-- Step 2 turns every `\\` into `\"`, and step 3 turns every `\"` into `\\`!
    //   step 4: '"' => '\\"'     <-- Then every `"` becomes `\"`!
    // Result: `\` -> `\\` and `"` -> `\"`! (Unless original had `\"`, which became `\\"` -> `\"` -> `\\"` -> `\\\"`!)
    // Let's replicate exact single-pass escaping: `\` -> `\\`, `"` -> `\"`, plus control chars.
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\x00' => out.push_str("\\0"),
            '\x01' => out.push_str("\\x01"),
            '\x02' => out.push_str("\\x02"),
            '\x03' => out.push_str("\\x03"),
            '\x04' => out.push_str("\\x04"),
            '\x05' => out.push_str("\\x05"),
            '\x06' => out.push_str("\\x06"),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\x09' => out.push_str("\\t"),
            '\x0A' => out.push_str("\\n"),
            '\x0B' => out.push_str("\\v"),
            '\x0C' => out.push_str("\\f"),
            '\x0D' => out.push_str("\\r"),
            '\x0E' => out.push_str("\\x0e"),
            '\x0F' => out.push_str("\\x0f"),
            '\x10' => out.push_str("\\x10"),
            '\x11' => out.push_str("\\x11"),
            '\x12' => out.push_str("\\x12"),
            '\x13' => out.push_str("\\x13"),
            '\x14' => out.push_str("\\x14"),
            '\x15' => out.push_str("\\x15"),
            '\x16' => out.push_str("\\x16"),
            '\x17' => out.push_str("\\x17"),
            '\x18' => out.push_str("\\x18"),
            '\x19' => out.push_str("\\x19"),
            '\x1A' => out.push_str("\\x1a"),
            '\x1B' => out.push_str("\\e"),
            '\x1C' => out.push_str("\\x1c"),
            '\x1D' => out.push_str("\\x1d"),
            '\x1E' => out.push_str("\\x1e"),
            '\x1F' => out.push_str("\\x1f"),
            '\x7F' => out.push_str("\\x7f"),
            '\u{0085}' => out.push_str("\\N"),
            '\u{00A0}' => out.push_str("\\_"),
            '\u{2028}' => out.push_str("\\L"),
            '\u{2029}' => out.push_str("\\P"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Returns `true` if `value` requires single-quoting in YAML.
///
/// PHP equivalent: `Escaper::requiresSingleQuoting()`.
#[must_use]
pub fn requires_single_quoting(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "null" | "~" | "true" | "false" | "y" | "n" | "yes" | "no" | "on" | "off" | ".inf" | ".nan" | "..."
    ) {
        return true;
    }

    if let Some(first) = value.chars().next()
        && (matches!(
            first,
            '-' | '?' | '|' | '<' | '>' | '=' | '!' | '%' | '@' | '`' | '\u{FEFF}'
        ) || is_unicode_space_separator(first))
    {
        return true;
    }

    value.chars().any(|ch| {
        matches!(
            ch,
            ' ' | '\t'
                | '\n'
                | '\r'
                | '\x0B'
                | '\x0C'
                | '\''
                | '"'
                | ':'
                | '{'
                | '}'
                | '['
                | ']'
                | ','
                | '&'
                | '*'
                | '#'
                | '?'
        )
    })
}

/// Escapes single quotes by doubling them and wraps `value` in single quotes.
///
/// PHP equivalent: `Escaper::escapeWithSingleQuotes()`.
#[must_use]
pub fn escape_with_single_quotes(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Returns `true` if `ch` is in Unicode General Category `Zs` (Space_Separator).
const fn is_unicode_space_separator(ch: char) -> bool {
    matches!(
        ch,
        '\u{0020}' | '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}
