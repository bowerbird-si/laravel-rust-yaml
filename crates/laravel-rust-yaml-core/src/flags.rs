//! Bitflag options matching `Symfony\Component\Yaml\Yaml::PARSE_*` and `DUMP_*`.
//!
//! Provenance: ported from `symfony/yaml` v8.2.1 (`MIT`, commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};

/// Bitmask of parser behavior flags.
///
/// Mirrors PHP's `Yaml::PARSE_*` constants with identical bit values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ParseFlags(u32);

impl ParseFlags {
    /// No flags enabled (`0`).
    pub const NONE: Self = Self(0);
    /// Throw `ParseError` on disabled PHP-specific tags (`!php/object`, `!php/const`, `!php/enum`)
    /// instead of returning `YamlValue::Null`.
    ///
    /// PHP equivalent: `Yaml::PARSE_EXCEPTION_ON_INVALID_TYPE` (`2`).
    pub const EXCEPTION_ON_INVALID_TYPE: Self = Self(2);
    /// Enable safe inert handling of `!php/object` tags (returns `TaggedValue("php/object", payload)`
    /// without instantiating arbitrary objects).
    ///
    /// PHP equivalent: `Yaml::PARSE_OBJECT` (`4`).
    pub const OBJECT: Self = Self(4);
    /// Mark parsed YAML mappings as objects so empty `{}` stays distinct from empty `[]`, and
    /// reject mapping keys starting with a NUL byte.
    ///
    /// PHP equivalent: `Yaml::PARSE_OBJECT_FOR_MAP` (`8`).
    pub const OBJECT_FOR_MAP: Self = Self(8);
    /// Parse YAML timestamps as [`crate::YamlDateTime`] instead of Unix timestamps.
    ///
    /// PHP equivalent: `Yaml::PARSE_DATETIME` (`32`).
    pub const DATETIME: Self = Self(32);
    /// Resolve `!php/const` and `!php/enum` tags using the parser's [`crate::ConstantResolver`].
    ///
    /// PHP equivalent: `Yaml::PARSE_CONSTANT` (`256`).
    pub const CONSTANT: Self = Self(256);
    /// Parse custom `!tag` values into [`crate::TaggedValue`] nodes instead of failing.
    ///
    /// PHP equivalent: `Yaml::PARSE_CUSTOM_TAGS` (`512`).
    pub const CUSTOM_TAGS: Self = Self(512);
    /// Reject any YAML alias (`*ref`) with a [`crate::ParseError`].
    ///
    /// PHP equivalent: `Yaml::PARSE_EXCEPTION_ON_ALIAS` (`65536`).
    pub const EXCEPTION_ON_ALIAS: Self = Self(65536);

    /// Internal flag matching `Inline::PARSE_DATETIME_AS_STRING` (`131072`) used by schema linting.
    pub(crate) const DATETIME_AS_STRING: Self = Self(131072);

    /// Creates an empty flag set (`0`).
    #[must_use]
    pub const fn empty() -> Self {
        Self::NONE
    }

    /// Returns the raw bit value matching PHP's `Yaml::PARSE_*` integer constants.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Constructs flags from raw bits, retaining only known public parse flag bits.
    #[must_use]
    pub const fn from_bits_truncate(bits: u32) -> Self {
        let mask: u32 = Self::EXCEPTION_ON_INVALID_TYPE.0
            | Self::OBJECT.0
            | Self::OBJECT_FOR_MAP.0
            | Self::DATETIME.0
            | Self::CONSTANT.0
            | Self::CUSTOM_TAGS.0
            | Self::EXCEPTION_ON_ALIAS.0;
        Self(bits & mask)
    }

    /// Returns `true` if all bits in `other` are set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns a copy with the bits of `other` set.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns a copy with the bits of `other` cleared.
    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl BitOr for ParseFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for ParseFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for ParseFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for ParseFlags {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

/// Bitmask of dumper behavior flags.
///
/// Mirrors PHP's `Yaml::DUMP_*` constants with identical bit values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DumpFlags(u32);

impl DumpFlags {
    /// No flags enabled (`0`).
    pub const NONE: Self = Self(0);
    /// Dump [`crate::YamlValue::Opaque`] payloads with a `!php/object` tag instead of `null`.
    ///
    /// PHP equivalent: `Yaml::DUMP_OBJECT` (`1`).
    pub const OBJECT: Self = Self(1);
    /// Return [`crate::DumpError::UnsupportedType`] when encountering an unsupported value instead
    /// of dumping `null`.
    ///
    /// PHP equivalent: `Yaml::DUMP_EXCEPTION_ON_INVALID_TYPE` (`16`).
    pub const EXCEPTION_ON_INVALID_TYPE: Self = Self(16);
    /// Dump object-marked mappings as YAML maps (including empty `{}`).
    ///
    /// PHP equivalent: `Yaml::DUMP_OBJECT_AS_MAP` (`64`).
    pub const OBJECT_AS_MAP: Self = Self(64);
    /// Dump multi-line strings containing `\n` as YAML literal block scalars (`|`).
    ///
    /// PHP equivalent: `Yaml::DUMP_MULTI_LINE_LITERAL_BLOCK` (`128`).
    pub const MULTI_LINE_LITERAL_BLOCK: Self = Self(128);
    /// Dump empty sequences as `[]` instead of `{}`.
    ///
    /// PHP equivalent: `Yaml::DUMP_EMPTY_ARRAY_AS_SEQUENCE` (`1024`).
    pub const EMPTY_ARRAY_AS_SEQUENCE: Self = Self(1024);
    /// Dump `null` values as `~` instead of `null`.
    ///
    /// PHP equivalent: `Yaml::DUMP_NULL_AS_TILDE` (`2048`).
    pub const NULL_AS_TILDE: Self = Self(2048);
    /// Dump integer mapping keys as quoted strings (`'200'`).
    ///
    /// PHP equivalent: `Yaml::DUMP_NUMERIC_KEY_AS_STRING` (`4096`).
    pub const NUMERIC_KEY_AS_STRING: Self = Self(4096);
    /// Dump nested `null` values as empty strings (root `null` remains `null`).
    ///
    /// PHP equivalent: `Yaml::DUMP_NULL_AS_EMPTY` (`8192`).
    pub const NULL_AS_EMPTY: Self = Self(8192);
    /// Dump mappings nested inside sequences on the same line as `- `.
    ///
    /// PHP equivalent: `Yaml::DUMP_COMPACT_NESTED_MAPPING` (`16384`).
    pub const COMPACT_NESTED_MAPPING: Self = Self(16384);
    /// Always double-quote string values (mapping keys keep normal quoting rules).
    ///
    /// PHP equivalent: `Yaml::DUMP_FORCE_DOUBLE_QUOTES_ON_VALUES` (`32768`).
    pub const FORCE_DOUBLE_QUOTES_ON_VALUES: Self = Self(32768);

    /// Creates an empty flag set (`0`).
    #[must_use]
    pub const fn empty() -> Self {
        Self::NONE
    }

    /// Returns the raw bit value matching PHP's `Yaml::DUMP_*` integer constants.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Constructs flags from raw bits, retaining only known public dump flag bits.
    #[must_use]
    pub const fn from_bits_truncate(bits: u32) -> Self {
        let mask: u32 = Self::OBJECT.0
            | Self::EXCEPTION_ON_INVALID_TYPE.0
            | Self::OBJECT_AS_MAP.0
            | Self::MULTI_LINE_LITERAL_BLOCK.0
            | Self::EMPTY_ARRAY_AS_SEQUENCE.0
            | Self::NULL_AS_TILDE.0
            | Self::NUMERIC_KEY_AS_STRING.0
            | Self::NULL_AS_EMPTY.0
            | Self::COMPACT_NESTED_MAPPING.0
            | Self::FORCE_DOUBLE_QUOTES_ON_VALUES.0;
        Self(bits & mask)
    }

    /// Returns `true` if all bits in `other` are set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns a copy with the bits of `other` set.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns a copy with the bits of `other` cleared.
    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl BitOr for DumpFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for DumpFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for DumpFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for DumpFlags {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}
