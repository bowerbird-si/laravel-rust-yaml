//! Core YAML value types: [`YamlValue`], [`YamlMapping`], [`YamlKey`], and [`TaggedValue`].
//!
//! Provenance: represents the value model of `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use indexmap::{Equivalent, IndexMap};
use std::hash::{Hash, Hasher};

use crate::datetime::YamlDateTime;
use crate::error::SchemaError;

/// A mapping key in a YAML mapping (matching PHP's `int|string` array keys).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YamlKey {
    /// Signed 64-bit integer key.
    Int(i64),
    /// UTF-8 string key.
    String(String),
}

// String lookups borrow the caller's key. Hash string keys exactly like str.
impl Hash for YamlKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::String(s) => s.hash(state),
            Self::Int(n) => n.hash(state),
        }
    }
}
impl Equivalent<YamlKey> for str {
    fn equivalent(&self, key: &YamlKey) -> bool {
        key.as_str() == Some(self)
    }
}
impl YamlKey {
    /// Returns the key as a string slice if it is [`YamlKey::String`].
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            Self::Int(_) => None,
        }
    }

    /// Returns the key as an `i64` if it is [`YamlKey::Int`].
    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::String(_) => None,
        }
    }

    /// Converts the key to its string representation for display or JSON conversion.
    #[must_use]
    pub fn to_key_string(&self) -> String {
        match self {
            Self::Int(n) => n.to_string(),
            Self::String(s) => s.clone(),
        }
    }
}

impl From<&str> for YamlKey {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for YamlKey {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<i64> for YamlKey {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl fmt::Display for YamlKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(n) => write!(f, "{n}"),
            Self::String(s) => f.write_str(s),
        }
    }
}

/// An insertion-ordered YAML mapping.
///
/// Tracks `is_object` so [`crate::ParseFlags::OBJECT_FOR_MAP`] and
/// [`crate::DumpFlags::OBJECT_AS_MAP`] preserve PHP's distinction between `stdClass` mappings and
/// plain PHP arrays (including empty `{}` vs `[]`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct YamlMapping {
    entries: IndexMap<YamlKey, YamlValue>,
    as_object: bool,
}

impl YamlMapping {
    /// Creates an empty plain mapping.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: IndexMap::new(),
            as_object: false,
        }
    }

    /// Creates an empty object-marked mapping (matching PHP's `stdClass` under
    /// `PARSE_OBJECT_FOR_MAP` / `DUMP_OBJECT_AS_MAP`).
    #[must_use]
    pub fn new_object() -> Self {
        Self {
            entries: IndexMap::new(),
            as_object: true,
        }
    }

    /// Returns whether this mapping is marked as an object (`stdClass`).
    #[must_use]
    pub const fn is_object(&self) -> bool {
        self.as_object
    }

    /// Sets whether this mapping is marked as an object.
    pub fn set_object(&mut self, as_object: bool) {
        self.as_object = as_object;
    }

    /// Returns the number of key-value pairs in the mapping.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if the mapping contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Inserts or replaces a key-value pair while preserving insertion order.
    pub fn insert(&mut self, key: impl Into<YamlKey>, value: YamlValue) -> Option<YamlValue> {
        self.entries.insert(key.into(), value)
    }

    /// Returns `true` if the mapping contains the given key.
    #[must_use]
    pub fn contains_key(&self, key: &YamlKey) -> bool {
        self.entries.contains_key(key)
    }

    /// Looks up a value by [`YamlKey`].
    #[must_use]
    pub fn get(&self, key: &YamlKey) -> Option<&YamlValue> {
        self.entries.get(key)
    }

    /// Looks up a value by string key.
    #[must_use]
    pub fn get_str(&self, key: &str) -> Option<&YamlValue> {
        self.entries.get(key)
    }

    /// Looks up a value by integer key.
    #[must_use]
    pub fn get_int(&self, key: i64) -> Option<&YamlValue> {
        self.entries.get(&YamlKey::Int(key))
    }

    /// Inserts all entries from `other` whose keys are not already present (matching PHP's
    /// `$data += $other` union semantics for `<<` merge keys).
    pub fn merge_missing(&mut self, other: &Self) {
        for (k, v) in &other.entries {
            if !self.entries.contains_key(k) {
                self.entries.insert(k.clone(), v.clone());
            }
        }
    }

    /// Returns `true` if this mapping behaves as a hash rather than a 0-based sequential list,
    /// mirroring `Inline::isHash()`.
    #[must_use]
    pub fn is_hash(&self) -> bool {
        if self.as_object {
            return true;
        }
        let mut expected = 0i64;
        for key in self.entries.keys() {
            match key {
                YamlKey::Int(n) if *n == expected => {
                    expected += 1;
                }
                _ => return true,
            }
        }
        false
    }

    /// Iterates over `(&YamlKey, &YamlValue)` pairs in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&YamlKey, &YamlValue)> {
        self.entries.iter()
    }

    /// See [`YamlValue::approx_bytes`].
    pub(crate) fn approx_bytes(&self) -> usize {
        const NODE: usize = 32;
        self.entries
            .iter()
            .map(|(key, value)| {
                let key_bytes = match key {
                    YamlKey::Int(_) => 20,
                    YamlKey::String(text) => text.len(),
                };
                NODE + key_bytes + value.approx_bytes()
            })
            .sum()
    }
}

impl IntoIterator for YamlMapping {
    type Item = (YamlKey, YamlValue);
    type IntoIter = indexmap::map::IntoIter<YamlKey, YamlValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a> IntoIterator for &'a YamlMapping {
    type Item = (&'a YamlKey, &'a YamlValue);
    type IntoIter = indexmap::map::Iter<'a, YamlKey, YamlValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

/// A YAML value carrying a custom tag (such as `!service`).
///
/// Mirrors PHP's `Symfony\Component\Yaml\Tag\TaggedValue`.
#[derive(Debug, Clone, PartialEq)]
pub struct TaggedValue {
    tag: String,
    value: YamlValue,
}

impl TaggedValue {
    /// Creates a new tagged value.
    #[must_use]
    pub fn new(tag: impl Into<String>, value: YamlValue) -> Self {
        Self {
            tag: tag.into(),
            value,
        }
    }

    /// Returns the tag name without the leading `!`.
    ///
    /// PHP equivalent: `TaggedValue::getTag()`.
    #[must_use]
    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// Returns the underlying YAML value.
    ///
    /// PHP equivalent: `TaggedValue::getValue()`.
    #[must_use]
    pub const fn value(&self) -> &YamlValue {
        &self.value
    }

    /// Consumes the wrapper and returns `(tag, value)`.
    #[must_use]
    pub fn into_parts(self) -> (String, YamlValue) {
        (self.tag, self.value)
    }
}

/// A parsed or dumpable YAML value.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum YamlValue {
    /// YAML null (`null`, `~`, or empty value).
    Null,
    /// YAML boolean (`true` or `false`).
    Bool(bool),
    /// Signed 64-bit integer.
    Int(i64),
    /// 64-bit floating-point number (including `f64::INFINITY`, `f64::NEG_INFINITY`, `f64::NAN`).
    Float(f64),
    /// Valid UTF-8 string.
    String(String),
    /// Arbitrary byte string (for example non-UTF-8 `!!binary` payloads).
    Binary(Vec<u8>),
    /// Parsed date/time value (when [`crate::ParseFlags::DATETIME`] is set).
    DateTime(YamlDateTime),
    /// Ordered sequence (`[...]`).
    Sequence(Vec<YamlValue>),
    /// Insertion-ordered mapping (`{...}`).
    Mapping(YamlMapping),
    /// Custom tagged value (`!tag value`).
    Tagged(Box<TaggedValue>),
    /// Opaque external payload (for example a serialized object string or unsupported handle when
    /// testing `DUMP_OBJECT` / `DUMP_EXCEPTION_ON_INVALID_TYPE`).
    Opaque(String),
}

impl YamlValue {
    /// Returns `true` if the value is [`YamlValue::Null`].
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Returns `true` if the value is a scalar (bool, int, float, string, binary, datetime).
    #[must_use]
    pub const fn is_scalar(&self) -> bool {
        matches!(
            self,
            Self::Bool(_)
                | Self::Int(_)
                | Self::Float(_)
                | Self::String(_)
                | Self::Binary(_)
                | Self::DateTime(_)
        )
    }

    /// Returns `true` if the value is a collection (sequence or mapping).
    #[must_use]
    pub const fn is_collection(&self) -> bool {
        matches!(self, Self::Sequence(_) | Self::Mapping(_))
    }

    /// Returns `true` if the value is considered empty in PHP (`null`, `false`, `0`, `0.0`, `""`,
    /// `"0"`, empty sequence, or empty plain mapping).
    #[must_use]
    pub fn is_php_falsy(&self) -> bool {
        match self {
            Self::Null => true,
            Self::Bool(b) => !*b,
            Self::Int(n) => *n == 0,
            Self::Float(f) => *f == 0.0,
            Self::String(s) => s.is_empty() || s == "0",
            Self::Binary(b) => b.is_empty() || b == b"0",
            Self::Sequence(s) => s.is_empty(),
            Self::Mapping(m) => !m.is_object() && m.is_empty(),
            Self::DateTime(_) | Self::Tagged(_) | Self::Opaque(_) => false,
        }
    }

    /// Returns the boolean value if this is [`YamlValue::Bool`].
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Returns the integer value if this is [`YamlValue::Int`].
    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    /// Returns the float value if this is [`YamlValue::Float`].
    #[must_use]
    pub const fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(n) => Some(*n),
            _ => None,
        }
    }

    /// Returns the string slice if this is [`YamlValue::String`].
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    /// Returns the byte slice if this is [`YamlValue::Binary`] or [`YamlValue::String`].
    #[must_use]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Binary(b) => Some(b),
            Self::String(s) => Some(s.as_bytes()),
            _ => None,
        }
    }

    /// Returns the datetime if this is [`YamlValue::DateTime`].
    #[must_use]
    pub const fn as_datetime(&self) -> Option<&YamlDateTime> {
        match self {
            Self::DateTime(dt) => Some(dt),
            _ => None,
        }
    }

    /// Returns the sequence slice if this is [`YamlValue::Sequence`].
    #[must_use]
    pub fn as_sequence(&self) -> Option<&[Self]> {
        match self {
            Self::Sequence(seq) => Some(seq),
            _ => None,
        }
    }

    /// Returns the mapping reference if this is [`YamlValue::Mapping`].
    #[must_use]
    pub const fn as_mapping(&self) -> Option<&YamlMapping> {
        match self {
            Self::Mapping(map) => Some(map),
            _ => None,
        }
    }

    /// Returns the tagged value reference if this is [`YamlValue::Tagged`].
    #[must_use]
    pub fn as_tagged(&self) -> Option<&TaggedValue> {
        match self {
            Self::Tagged(t) => Some(t),
            _ => None,
        }
    }

    /// Estimates the heap memory a clone of this value needs: the text of every node, and 32 bytes
    /// for every node and entry.
    pub(crate) fn approx_bytes(&self) -> usize {
        const NODE: usize = 32;
        match self {
            Self::Null | Self::Bool(_) | Self::Int(_) | Self::Float(_) | Self::DateTime(_) => NODE,
            Self::String(s) | Self::Opaque(s) => NODE + s.len(),
            Self::Binary(b) => NODE + b.len(),
            Self::Sequence(items) => items.iter().map(Self::approx_bytes).sum(),
            Self::Mapping(map) => map.approx_bytes(),
            Self::Tagged(tagged) => NODE + tagged.tag().len() + tagged.value().approx_bytes(),
        }
    }

    /// Converts this YAML value into a [`serde_json::Value`] for JSON Schema validation,
    /// unwrapping [`TaggedValue`] nodes and base64-encoding binary payloads as `SchemaValidator`
    /// does in PHP.
    ///
    /// # Errors
    ///
    /// Returns [`SchemaError::JsonConversion`] if the value contains non-finite floats (`NaN`,
    /// `Infinity`).
    pub fn to_json_value(&self, schema_name: &str) -> Result<serde_json::Value, SchemaError> {
        match self {
            Self::Null => Ok(serde_json::Value::Null),
            Self::Bool(b) => Ok(serde_json::Value::Bool(*b)),
            Self::Int(n) => Ok(serde_json::Value::Number((*n).into())),
            Self::Float(f) => serde_json::Number::from_f64(*f)
                .map(serde_json::Value::Number)
                .ok_or_else(|| SchemaError::JsonConversion {
                    schema: schema_name.to_owned(),
                    detail: "Inf and NaN cannot be JSON encoded".to_owned(),
                }),
            Self::String(s) | Self::Opaque(s) => Ok(serde_json::Value::String(s.clone())),
            Self::Binary(b) => Ok(serde_json::Value::String(BASE64_STANDARD.encode(b))),
            Self::DateTime(dt) => Ok(serde_json::Value::String(dt.to_iso8601())),
            Self::Tagged(t) => t.value().to_json_value(schema_name),
            Self::Sequence(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(item.to_json_value(schema_name)?);
                }
                Ok(serde_json::Value::Array(out))
            }
            Self::Mapping(map) => {
                let mut obj = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    obj.insert(k.to_key_string(), v.to_json_value(schema_name)?);
                }
                Ok(serde_json::Value::Object(obj))
            }
        }
    }
}

impl From<bool> for YamlValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for YamlValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for YamlValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<String> for YamlValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for YamlValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}
