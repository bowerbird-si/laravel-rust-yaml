//! JSON Schema header resolution (`FileHeaderSchemaResolver`), `FileUri`, and local-only
//! JSON Schema validation (`SchemaValidator`).
//!
//! Provenance: header resolution, `FileUri`, and YAML line locator ported from
//! `Symfony\Component\Yaml\Schema\*` in `symfony/yaml` v8.2.1 (`MIT`,
//! commit `2b59d67f959434da4d8bccd575d0d8eab5ffa74c`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value as JsonValue;

use crate::error::SchemaError;
use crate::value::YamlValue;

/// Maximum schema file size in bytes (`4 MiB`).
const MAX_SCHEMA_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum depth of nested schema checks. A schema file cannot nest deeper than 127 levels, so a
/// longer chain only comes from `$ref` hops and stacked `anyOf`, `oneOf`, `allOf` and `not`. A deeper
/// check fails closed instead of being reported as valid. Each level needs about 10 KiB of stack in
/// a debug build and 2 KiB in release.
const MAX_SCHEMA_DEPTH: usize = 128;
/// Maximum number of schema checks for one document. A schema that multiplies its checks through
/// `anyOf`, `oneOf`, `allOf` or `$ref` stops here and the document is reported as invalid.
const MAX_VALIDATION_STEPS: usize = 1_000_000;
/// Maximum number of violations reported for one document, the most PHP's validator returns.
const MAX_VIOLATIONS: usize = 100;
/// Longest quoted value in a violation message.
const MAX_QUOTED_VALUE: usize = 200;
/// Maximum total size of the schema documents loaded through `$ref` for one validation (`64 MiB`).
const MAX_LOADED_SCHEMA_BYTES: u64 = 64 * 1024 * 1024;

/// State carried through the validation of one document: the `$ref` targets being followed, the
/// reference documents loaded so far, and the work done.
struct RefChain<'a> {
    /// The schema as the caller named it, for error messages.
    display_schema: &'a str,
    /// The `$ref` targets on the stack, each as `base file::reference`; one that is already listed closes a cycle.
    active: HashSet<String>,
    /// Documents loaded through `$ref`, by canonical path, so each file is read and parsed once.
    documents: HashMap<PathBuf, Rc<JsonValue>>,
    /// Total size of the documents in `documents`.
    loaded_bytes: u64,
    /// Schema checks made so far.
    steps: usize,
}

impl<'a> RefChain<'a> {
    fn new(display_schema: &'a str) -> Self {
        Self {
            display_schema,
            active: HashSet::new(),
            documents: HashMap::new(),
            loaded_bytes: 0,
            steps: 0,
        }
    }

    /// Starts following a `$ref` target. Returns `false` when it is already being followed.
    fn insert(&mut self, ref_key: String) -> bool {
        self.active.insert(ref_key)
    }

    /// Stops following a `$ref` target.
    fn remove(&mut self, ref_key: &str) {
        self.active.remove(ref_key);
    }

    /// Charges one schema check, and fails closed when a schema has multiplied its checks past the budget.
    fn tick(&mut self) -> Result<(), SchemaError> {
        self.steps += 1;
        if self.steps > MAX_VALIDATION_STEPS {
            return Err(SchemaError::InvalidSchema {
                schema: self.display_schema.to_owned(),
                detail: format!("Maximum number of schema checks ({MAX_VALIDATION_STEPS}) exceeded."),
            });
        }
        Ok(())
    }

    /// Returns the document a `$ref` points to, loading it the first time it is needed.
    fn document(&mut self, path: &Path) -> Result<Rc<JsonValue>, SchemaError> {
        if let Some(document) = self.documents.get(path) {
            return Ok(Rc::clone(document));
        }
        let size = fs::metadata(path).map_or(0, |meta| meta.len());
        if self.loaded_bytes.saturating_add(size) > MAX_LOADED_SCHEMA_BYTES {
            return Err(SchemaError::InvalidSchema {
                schema: self.display_schema.to_owned(),
                detail: format!(
                    "The schema documents loaded through \"$ref\" exceed {MAX_LOADED_SCHEMA_BYTES} bytes in total."
                ),
            });
        }
        let document = Rc::new(load_local_json_schema(path, self.display_schema)?);
        self.loaded_bytes += size;
        self.documents.insert(path.to_path_buf(), Rc::clone(&document));
        Ok(document)
    }
}

/// Quotes a schema value for a violation message, shortened when it is long.
fn quoted(value: &JsonValue) -> String {
    let text = value.to_string();
    if text.chars().count() <= MAX_QUOTED_VALUE {
        return text;
    }
    let mut shortened: String = text.chars().take(MAX_QUOTED_VALUE).collect();
    shortened.push_str("...");
    shortened
}

/// Special schema value indicating that a YAML file explicitly opts out of schema validation.
///
/// PHP equivalent: `SchemaResolverInterface::NONE`.
pub const SCHEMA_NONE: &str = "none";

/// Converts between local filesystem paths and `file:` URIs.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Schema\FileUri`.
#[derive(Debug, Clone, Copy)]
pub struct FileUri;

impl FileUri {
    /// Builds a `file://` URI from an absolute path using forward slashes and percent-encoding
    /// each path segment.
    ///
    /// PHP equivalent: `FileUri::fromPath()`.
    #[must_use]
    pub fn from_path(path: &str) -> String {
        let normalized = path.replace('\\', "/");
        let encoded = normalized
            .split('/')
            .map(percent_encode_segment)
            .collect::<Vec<_>>()
            .join("/");
        if encoded.starts_with('/') {
            format!("file://{encoded}")
        } else {
            format!("file:///{encoded}")
        }
    }

    /// Returns the decoded local filesystem path of a `file:` URI without its query or fragment,
    /// or `None` when the URI refers to another host.
    ///
    /// PHP equivalent: `FileUri::toPath()`.
    #[must_use]
    pub fn to_path(uri: &str) -> Option<String> {
        let rest = strip_ascii_prefix_ignore_case(uri, "file:")?;
        let path_part = if let Some(after_slashes) = rest.strip_prefix("//") {
            let host_end = after_slashes.find(['/', '?', '#']).unwrap_or(after_slashes.len());
            let host = &after_slashes[..host_end];
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            &after_slashes[host_end..]
        } else {
            rest
        };

        let path_end = path_part.find(['?', '#']).unwrap_or(path_part.len());
        let decoded = percent_decode(&path_part[..path_end]);
        let trimmed = decoded.trim_start_matches('/');
        let mut result = format!("/{trimmed}");

        // `file:///C:/schema.json` normalizes to `c:/schema.json` on every platform, matching PHP.
        let b = result.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
            let drive = (b[1] as char).to_ascii_lowercase();
            result = format!("{drive}{}", &result[2..]);
        }

        Some(result)
    }
}

/// Resolves a JSON Schema location declared in a YAML document's header comments.
///
/// Recognizes `# yaml-language-server: $schema=<location>` and `# $schema: <location>`.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Schema\FileHeaderSchemaResolver`.
#[derive(Debug, Clone, Copy, Default)]
pub struct FileHeaderSchemaResolver;

impl FileHeaderSchemaResolver {
    /// Creates a new header schema resolver.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Resolves the schema declared before the first YAML node in `content`.
    ///
    /// Relative locations are resolved against the parent directory of `file` when provided.
    ///
    /// PHP equivalent: `FileHeaderSchemaResolver::resolve($content, $file = null)`.
    #[must_use]
    pub fn resolve(&self, content: &str, file: Option<&str>) -> Option<String> {
        let raw_schema = match_header(content)?;

        if raw_schema.eq_ignore_ascii_case(SCHEMA_NONE) {
            return Some(SCHEMA_NONE.to_owned());
        }

        if raw_schema.starts_with("http://") || raw_schema.starts_with("https://") {
            return Some(raw_schema);
        }

        if raw_schema.starts_with("file:") {
            let has_fragment = raw_schema
                .split_once('#')
                .is_some_and(|(_, frag)| !frag.is_empty());
            if has_fragment {
                return Some(raw_schema);
            }
            return match FileUri::to_path(&raw_schema) {
                Some(path) => Some(path),
                None => Some(raw_schema),
            };
        }

        let (schema_part, fragment) = match raw_schema.find('#') {
            Some(idx) if idx > 0 => {
                let after = &raw_schema[idx + 1..];
                let frag = after.split('#').next().unwrap_or("");
                (&raw_schema[..idx], frag)
            }
            _ => (raw_schema.as_str(), ""),
        };

        let is_abs = is_absolute_path(schema_part);
        let mut decoded = percent_decode(schema_part);

        if let Some(f) = file
            && !is_abs
        {
            let parent = php_dirname(f);
            decoded = format!("{parent}/{decoded}");
        }

        if fragment.is_empty() {
            return Some(decoded);
        }

        let full_path = if is_absolute_path(&decoded) {
            decoded
        } else {
            let cwd = std::env::current_dir()
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("{cwd}/{decoded}")
        };

        Some(format!("{}#{fragment}", FileUri::from_path(&full_path)))
    }
}

fn match_header(content: &str) -> Option<String> {
    let content = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut in_document = false;

    for raw_line in split_unicode_newlines(content) {
        let mut line = raw_line;
        if !in_document {
            if line.starts_with('%') {
                continue;
            }
            if let Some(after) = line.strip_prefix("---")
                && (after.is_empty() || matches!(after.as_bytes()[0], b' ' | b'\t'))
            {
                in_document = true;
                line = after;
            }
        }

        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() {
            continue;
        }
        if !trimmed.starts_with('#') {
            return None;
        }

        if let Some(after_hash) = trimmed.strip_prefix('#') {
            let after_ws = after_hash.trim_start_matches(|c: char| c.is_whitespace());
            if after_ws.len() == after_hash.len() {
                continue;
            }
            let is_yls = after_ws
                .strip_prefix("yaml-language-server")
                .is_some_and(|r| r.trim_start_matches(|c: char| c.is_whitespace()).starts_with(':'));
            let is_short = after_ws.starts_with("$schema:");
            if is_yls || is_short {
                return extract_schema_location(trimmed);
            }
        }
    }

    None
}

fn extract_schema_location(line: &str) -> Option<String> {
    let idx = line.find("$schema")?;
    let after = &line[idx + "$schema".len()..];
    let rest = if let Some(r) = after.strip_prefix('=') {
        r
    } else {
        let r = after.strip_prefix(':')?;
        r.trim_start_matches(|c: char| c.is_whitespace() && c != '\r' && c != '\n')
    };

    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    if end == 0 {
        None
    } else {
        Some(rest[..end].to_owned())
    }
}

fn split_unicode_newlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push(&s[start..i]);
            i += if bytes.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
            start = i;
        } else if bytes[i] == b'\n' {
            out.push(&s[start..i]);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&s[start..]);
    out
}

fn is_absolute_path(path: &str) -> bool {
    path.starts_with('/')
}

fn php_dirname(file: &str) -> String {
    let trimmed = file.trim_end_matches('/');
    match trimmed.rfind('/') {
        None => ".".to_owned(),
        Some(0) => "/".to_owned(),
        Some(pos) => trimmed[..pos].to_owned(),
    }
}

fn percent_encode_segment(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for b in seg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn strip_ascii_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

/// A single JSON Schema validation violation mapped back to a YAML line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaViolation {
    /// Human-readable error message (prefixed by dot-separated property path when nested).
    pub message: String,
    /// Best-effort 1-based YAML line number, or `0` if unavailable.
    pub line: usize,
}

/// Validates parsed YAML values against local JSON Schema files without network access.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Schema\SchemaValidator`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SchemaValidator;

impl SchemaValidator {
    /// Creates a new local JSON Schema validator.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Returns `true` (local JSON Schema validation is built in).
    ///
    /// PHP equivalent: `SchemaValidator::isSupported()`.
    #[must_use]
    pub const fn is_supported(&self) -> bool {
        true
    }

    /// Returns `true` if `schema` points to an existing local file (and not an HTTP/HTTPS URL or
    /// non-local `file:` URI).
    #[must_use]
    pub fn is_local_file(schema: &str) -> bool {
        if schema.starts_with("http://") || schema.starts_with("https://") {
            return false;
        }
        let path_str = if schema.starts_with("file:") {
            let Some(p) = FileUri::to_path(schema) else {
                return false;
            };
            p
        } else {
            schema.to_owned()
        };
        if path_str.contains('\0') {
            return false;
        }
        fs::canonicalize(&path_str).is_ok_and(|p| p.is_file())
    }

    /// Validates `data` against the local JSON Schema at `schema`.
    ///
    /// When `content` is supplied, each violation's `line` is resolved to the best-effort 1-based
    /// YAML line number matching Symfony's `SchemaValidator::locateLine()`.
    ///
    /// PHP equivalent: `SchemaValidator::validate($data, $schema, $content = null)`.
    ///
    /// # Errors
    ///
    /// Returns [`SchemaError`] if `schema` is remote (`http://`/`https://`), cannot be read or
    /// parsed as JSON, contains an unresolved or non-local `$ref`, or if `data` cannot be encoded
    /// as JSON.
    pub fn validate(
        &self,
        data: &YamlValue,
        schema: &str,
        content: Option<&str>,
    ) -> Result<Vec<SchemaViolation>, SchemaError> {
        if schema.starts_with("http://") || schema.starts_with("https://") {
            return Err(SchemaError::RemoteSchemaUnsupported(schema.to_owned()));
        }

        let json_data = data.to_json_value(schema)?;
        let (schema_path, fragment) = resolve_schema_entry_point(schema)?;
        let root_doc = load_local_json_schema(&schema_path, schema)?;
        let target_schema = if fragment.is_empty() {
            &root_doc
        } else {
            resolve_json_pointer(&root_doc, &fragment).ok_or_else(|| SchemaError::UnresolvedReference {
                schema: schema.to_owned(),
                reference: format!("#{fragment}"),
            })?
        };

        let mut raw_errors: Vec<(String, String)> = Vec::new();
        let mut active_refs = RefChain::new(schema);
        validate_node(
            &json_data,
            target_schema,
            &root_doc,
            &schema_path,
            schema,
            "",
            0,
            &mut active_refs,
            &mut raw_errors,
        )?;

        // The document's lines are split once: locating a violation must not copy the content again.
        let mut lines: Vec<String> =
            content.map_or_else(Vec::new, |c| c.split('\n').map(str::to_owned).collect());
        let mut violations: Vec<SchemaViolation> = raw_errors
            .into_iter()
            .map(|(pointer, msg)| {
                let property = pointer.trim_matches('/');
                let formatted = if property.is_empty() {
                    msg
                } else {
                    format!("{}: {msg}", property.replace('/', "."))
                };
                let line = if content.is_some() {
                    locate_line_in(&mut lines, &pointer)
                } else {
                    0
                };
                SchemaViolation {
                    message: formatted,
                    line,
                }
            })
            .collect();
        violations.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.message.cmp(&b.message)));
        Ok(violations)
    }
}

fn resolve_schema_entry_point(schema: &str) -> Result<(PathBuf, String), SchemaError> {
    if schema.contains('\0') {
        return Err(SchemaError::InvalidSchema {
            schema: schema.to_owned(),
            detail: "Schema path contains a NUL byte.".to_owned(),
        });
    }

    let (base, fragment) = match schema.split_once('#') {
        Some((b, f)) if schema.starts_with("file:") => (b, f.to_owned()),
        _ => (schema, String::new()),
    };

    let local_path = if base.starts_with("file:") {
        FileUri::to_path(base).ok_or_else(|| SchemaError::UnresolvedReference {
            schema: schema.to_owned(),
            reference: schema.to_owned(),
        })?
    } else {
        base.to_owned()
    };

    let canonical = fs::canonicalize(&local_path).map_err(|e| SchemaError::InvalidSchema {
        schema: schema.to_owned(),
        detail: e.to_string(),
    })?;

    Ok((canonical, fragment))
}

fn load_local_json_schema(path: &Path, display_schema: &str) -> Result<JsonValue, SchemaError> {
    let meta = fs::metadata(path).map_err(|e| SchemaError::InvalidSchema {
        schema: display_schema.to_owned(),
        detail: e.to_string(),
    })?;
    if !meta.is_file() {
        return Err(SchemaError::InvalidSchema {
            schema: display_schema.to_owned(),
            detail: "Schema path is not a regular file.".to_owned(),
        });
    }
    if meta.len() > MAX_SCHEMA_BYTES {
        return Err(SchemaError::InvalidSchema {
            schema: display_schema.to_owned(),
            detail: format!("Schema exceeds maximum size of {MAX_SCHEMA_BYTES} bytes."),
        });
    }
    let text = fs::read_to_string(path).map_err(|e| SchemaError::InvalidSchema {
        schema: display_schema.to_owned(),
        detail: e.to_string(),
    })?;
    serde_json::from_str(&text).map_err(|e| SchemaError::InvalidSchema {
        schema: display_schema.to_owned(),
        detail: e.to_string(),
    })
}

#[allow(clippy::too_many_arguments)]
fn validate_node(
    data: &JsonValue,
    schema: &JsonValue,
    root_doc: &JsonValue,
    base_file: &Path,
    display_schema: &str,
    pointer: &str,
    depth: usize,
    active_refs: &mut RefChain<'_>,
    errors: &mut Vec<(String, String)>,
) -> Result<(), SchemaError> {
    active_refs.tick()?;
    if depth > MAX_SCHEMA_DEPTH {
        return Err(SchemaError::InvalidSchema {
            schema: display_schema.to_owned(),
            detail: format!("Maximum schema validation depth of {MAX_SCHEMA_DEPTH} exceeded."),
        });
    }
    // Enough violations are reported: a linter stops here instead of walking the rest of the document.
    if errors.len() >= MAX_VIOLATIONS {
        return Ok(());
    }

    match schema {
        JsonValue::Bool(true) => return Ok(()),
        JsonValue::Bool(false) => {
            errors.push((pointer.to_owned(), "Value is not allowed by schema.".to_owned()));
            return Ok(());
        }
        JsonValue::Object(_) => {}
        _ => return Ok(()),
    }

    let Some(obj) = schema.as_object() else {
        return Ok(());
    };

    if let Some(JsonValue::String(ref_str)) = obj.get("$ref") {
        let ref_key = format!("{}::{ref_str}", base_file.display());
        if active_refs.insert(ref_key.clone()) {
            let res = resolve_and_validate_ref(
                data,
                ref_str,
                root_doc,
                base_file,
                display_schema,
                pointer,
                depth + 1,
                active_refs,
                errors,
            );
            active_refs.remove(&ref_key);
            res?;
        }
        return Ok(());
    }

    // type
    if let Some(type_val) = obj.get("type") {
        let matches = match type_val {
            JsonValue::String(t) => matches_json_type(data, t),
            JsonValue::Array(arr) => arr
                .iter()
                .filter_map(JsonValue::as_str)
                .any(|t| matches_json_type(data, t)),
            _ => true,
        };
        if !matches {
            errors.push((
                pointer.to_owned(),
                format!(
                    "The data ({}) must match the type: {}",
                    json_type_name(data),
                    format_expected_types(type_val)
                ),
            ));
        }
    }

    // const
    if let Some(expected) = obj.get("const")
        && data != expected
    {
        errors.push((
            pointer.to_owned(),
            format!("The data must match constant value {}.", quoted(expected)),
        ));
    }

    // enum
    if let Some(JsonValue::Array(allowed)) = obj.get("enum")
        && !allowed.contains(data)
    {
        errors.push((
            pointer.to_owned(),
            "The data should match one item from enum.".to_owned(),
        ));
    }

    // String keywords
    if let JsonValue::String(s) = data {
        let char_len = s.chars().count();
        if let Some(min_len) = obj.get("minLength").and_then(JsonValue::as_u64)
            && (char_len as u64) < min_len
        {
            errors.push((
                pointer.to_owned(),
                format!("Minimum string length is {min_len}, found {char_len}."),
            ));
        }
        if let Some(max_len) = obj.get("maxLength").and_then(JsonValue::as_u64)
            && (char_len as u64) > max_len
        {
            errors.push((
                pointer.to_owned(),
                format!("Maximum string length is {max_len}, found {char_len}."),
            ));
        }
    }

    // Numeric keywords
    if let Some(num) = data.as_f64() {
        if let Some(min) = obj.get("minimum").and_then(JsonValue::as_f64)
            && num < min
        {
            errors.push((
                pointer.to_owned(),
                format!("Number must be greater than or equal to {min}."),
            ));
        }
        if let Some(max) = obj.get("maximum").and_then(JsonValue::as_f64)
            && num > max
        {
            errors.push((
                pointer.to_owned(),
                format!("Number must be lower than or equal to {max}."),
            ));
        }
        if let Some(ex_min) = obj.get("exclusiveMinimum").and_then(JsonValue::as_f64)
            && num <= ex_min
        {
            errors.push((
                pointer.to_owned(),
                format!("Number must be strictly greater than {ex_min}."),
            ));
        }
        if let Some(ex_max) = obj.get("exclusiveMaximum").and_then(JsonValue::as_f64)
            && num >= ex_max
        {
            errors.push((
                pointer.to_owned(),
                format!("Number must be strictly lower than {ex_max}."),
            ));
        }
    }

    // Object keywords
    if let JsonValue::Object(map) = data {
        if let Some(JsonValue::Array(req)) = obj.get("required") {
            for r in req.iter().filter_map(JsonValue::as_str) {
                if !map.contains_key(r) {
                    errors.push((
                        pointer.to_owned(),
                        format!("The required properties ({r}) are missing."),
                    ));
                }
            }
        }
        if let Some(min_p) = obj.get("minProperties").and_then(JsonValue::as_u64)
            && (map.len() as u64) < min_p
        {
            errors.push((
                pointer.to_owned(),
                format!("Minimum object properties count is {min_p}."),
            ));
        }
        if let Some(max_p) = obj.get("maxProperties").and_then(JsonValue::as_u64)
            && (map.len() as u64) > max_p
        {
            errors.push((
                pointer.to_owned(),
                format!("Maximum object properties count is {max_p}."),
            ));
        }

        let props = obj.get("properties").and_then(JsonValue::as_object);
        let additional = obj.get("additionalProperties");

        for (k, v) in map {
            let child_ptr = append_pointer(pointer, k);
            if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                validate_node(
                    v,
                    prop_schema,
                    root_doc,
                    base_file,
                    display_schema,
                    &child_ptr,
                    depth + 1,
                    active_refs,
                    errors,
                )?;
            } else if let Some(add_schema) = additional {
                if add_schema == &JsonValue::Bool(false) {
                    errors.push((
                        child_ptr,
                        format!("Additional object properties are not allowed: {k}."),
                    ));
                } else {
                    validate_node(
                        v,
                        add_schema,
                        root_doc,
                        base_file,
                        display_schema,
                        &child_ptr,
                        depth + 1,
                        active_refs,
                        errors,
                    )?;
                }
            }
        }
    }

    // Array keywords
    if let JsonValue::Array(arr) = data {
        if let Some(min_i) = obj.get("minItems").and_then(JsonValue::as_u64)
            && (arr.len() as u64) < min_i
        {
            errors.push((
                pointer.to_owned(),
                format!("Array should have at least {min_i} items."),
            ));
        }
        if let Some(max_i) = obj.get("maxItems").and_then(JsonValue::as_u64)
            && (arr.len() as u64) > max_i
        {
            errors.push((
                pointer.to_owned(),
                format!("Array should have at most {max_i} items."),
            ));
        }
        if obj.get("uniqueItems") == Some(&JsonValue::Bool(true)) {
            for i in 0..arr.len() {
                if arr[i + 1..].contains(&arr[i]) {
                    errors.push((pointer.to_owned(), "Array must have unique items.".to_owned()));
                    break;
                }
            }
        }
        if let Some(item_schema) = obj.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                let child_ptr = append_pointer(pointer, &idx.to_string());
                validate_node(
                    item,
                    item_schema,
                    root_doc,
                    base_file,
                    display_schema,
                    &child_ptr,
                    depth + 1,
                    active_refs,
                    errors,
                )?;
            }
        }
    }

    // Combinators: allOf, anyOf, oneOf, not
    if let Some(JsonValue::Array(all_of)) = obj.get("allOf") {
        for sub in all_of {
            validate_node(
                data,
                sub,
                root_doc,
                base_file,
                display_schema,
                pointer,
                depth + 1,
                active_refs,
                errors,
            )?;
        }
    }
    if let Some(JsonValue::Array(any_of)) = obj.get("anyOf") {
        let mut matched = false;
        for sub in any_of {
            let mut sub_errs = Vec::new();
            validate_node(
                data,
                sub,
                root_doc,
                base_file,
                display_schema,
                pointer,
                depth + 1,
                active_refs,
                &mut sub_errs,
            )?;
            if sub_errs.is_empty() {
                matched = true;
                break;
            }
        }
        if !matched {
            errors.push((
                pointer.to_owned(),
                "The data should match at least one schema in anyOf.".to_owned(),
            ));
        }
    }
    if let Some(JsonValue::Array(one_of)) = obj.get("oneOf") {
        let mut count = 0usize;
        for sub in one_of {
            let mut sub_errs = Vec::new();
            validate_node(
                data,
                sub,
                root_doc,
                base_file,
                display_schema,
                pointer,
                depth + 1,
                active_refs,
                &mut sub_errs,
            )?;
            if sub_errs.is_empty() {
                count += 1;
            }
        }
        if count != 1 {
            errors.push((
                pointer.to_owned(),
                "The data should match exactly one schema in oneOf.".to_owned(),
            ));
        }
    }
    if let Some(not_schema) = obj.get("not") {
        let mut sub_errs = Vec::new();
        validate_node(
            data,
            not_schema,
            root_doc,
            base_file,
            display_schema,
            pointer,
            depth + 1,
            active_refs,
            &mut sub_errs,
        )?;
        if sub_errs.is_empty() {
            errors.push((
                pointer.to_owned(),
                "The data should not match the schema in not.".to_owned(),
            ));
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn resolve_and_validate_ref(
    data: &JsonValue,
    ref_str: &str,
    root_doc: &JsonValue,
    base_file: &Path,
    display_schema: &str,
    pointer: &str,
    depth: usize,
    active_refs: &mut RefChain<'_>,
    errors: &mut Vec<(String, String)>,
) -> Result<(), SchemaError> {
    if let Some(frag) = ref_str.strip_prefix('#') {
        let target =
            resolve_json_pointer(root_doc, frag).ok_or_else(|| SchemaError::UnresolvedReference {
                schema: display_schema.to_owned(),
                reference: ref_str.to_owned(),
            })?;
        return validate_node(
            data,
            target,
            root_doc,
            base_file,
            display_schema,
            pointer,
            depth,
            active_refs,
            errors,
        );
    }

    if ref_str.starts_with("http://") || ref_str.starts_with("https://") {
        return Err(SchemaError::UnresolvedReference {
            schema: display_schema.to_owned(),
            reference: ref_str.to_owned(),
        });
    }

    let (file_part, frag) = match ref_str.split_once('#') {
        Some((f, p)) => (f, p),
        None => (ref_str, ""),
    };

    let target_path = if file_part.starts_with("file:") {
        let Some(decoded_path) = FileUri::to_path(file_part) else {
            return Err(SchemaError::UnresolvedReference {
                schema: display_schema.to_owned(),
                reference: ref_str.to_owned(),
            });
        };
        if decoded_path.starts_with("/file:") || decoded_path.contains('\0') {
            return Err(SchemaError::UnresolvedReference {
                schema: display_schema.to_owned(),
                reference: ref_str.to_owned(),
            });
        }
        PathBuf::from(decoded_path)
    } else if file_part.contains("://") {
        return Err(SchemaError::UnresolvedReference {
            schema: display_schema.to_owned(),
            reference: ref_str.to_owned(),
        });
    } else {
        let decoded = percent_decode(file_part);
        if decoded.contains('\0') {
            return Err(SchemaError::UnresolvedReference {
                schema: display_schema.to_owned(),
                reference: ref_str.to_owned(),
            });
        }
        let parent = base_file.parent().unwrap_or_else(|| Path::new("."));
        parent.join(decoded)
    };

    let canonical = fs::canonicalize(&target_path).map_err(|_| SchemaError::UnresolvedReference {
        schema: display_schema.to_owned(),
        reference: ref_str.to_owned(),
    })?;
    let ref_doc = active_refs.document(&canonical)?;
    let target = if frag.is_empty() {
        &ref_doc
    } else {
        resolve_json_pointer(&ref_doc, frag).ok_or_else(|| SchemaError::UnresolvedReference {
            schema: display_schema.to_owned(),
            reference: ref_str.to_owned(),
        })?
    };

    validate_node(
        data,
        target,
        &ref_doc,
        &canonical,
        display_schema,
        pointer,
        depth,
        active_refs,
        errors,
    )
}

fn resolve_json_pointer<'a>(doc: &'a JsonValue, pointer: &str) -> Option<&'a JsonValue> {
    if pointer.is_empty() || pointer == "/" {
        return Some(doc);
    }
    let mut current = doc;
    for raw_seg in pointer.trim_start_matches('/').split('/') {
        let seg = raw_seg.replace("~1", "/").replace("~0", "~");
        match current {
            JsonValue::Object(map) => current = map.get(&seg)?,
            JsonValue::Array(arr) => {
                let idx = seg.parse::<usize>().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

fn append_pointer(parent: &str, segment: &str) -> String {
    let escaped = segment.replace('~', "~0").replace('/', "~1");
    format!("{parent}/{escaped}")
}

fn matches_json_type(data: &JsonValue, expected: &str) -> bool {
    match expected {
        "null" => data.is_null(),
        "boolean" => data.is_boolean(),
        "integer" => data.is_i64() || data.is_u64(),
        "number" => data.is_number(),
        "string" => data.is_string(),
        "array" => data.is_array(),
        "object" => data.is_object(),
        _ => true,
    }
}

fn json_type_name(data: &JsonValue) -> &'static str {
    match data {
        JsonValue::Null => "null",
        JsonValue::Bool(_) => "boolean",
        JsonValue::Number(n) if n.is_i64() || n.is_u64() => "integer",
        JsonValue::Number(_) => "number",
        JsonValue::String(_) => "string",
        JsonValue::Array(_) => "array",
        JsonValue::Object(_) => "object",
    }
}

fn format_expected_types(val: &JsonValue) -> String {
    match val {
        JsonValue::String(s) => s.clone(),
        JsonValue::Array(arr) => arr
            .iter()
            .filter_map(JsonValue::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// Best-effort resolution of a 1-based YAML line number from a JSON Pointer path.
///
/// Mirrors PHP's `Symfony\Component\Yaml\Schema\SchemaValidator::locateLine()`.
#[must_use]
pub fn locate_line(content: &str, pointer: &str) -> usize {
    let mut lines: Vec<String> = content.split('\n').map(str::to_owned).collect();
    locate_line_in(&mut lines, pointer)
}

/// Locates the line of a JSON Pointer in lines split from the content, and leaves the lines as it
/// found them.
fn locate_line_in(lines: &mut [String], pointer: &str) -> usize {
    // The lines a sequence dash was blanked out on, with the position of the dash.
    let mut blanked: Vec<(usize, usize)> = Vec::new();
    let located = locate_line_with(lines, pointer, &mut blanked);
    for (line_number, dash_pos) in blanked {
        lines[line_number].replace_range(dash_pos..dash_pos + 1, "-");
    }
    located
}

fn locate_line_with(lines: &mut [String], pointer: &str, blanked: &mut Vec<(usize, usize)>) -> usize {
    let segments: Vec<String> = pointer
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| s.replace("~1", "/").replace("~0", "~"))
        .collect();

    let mut line = 0usize;
    let mut start = 0usize;
    let mut end = lines.len();
    let mut indent: isize = -1;

    for segment in &segments {
        let mut located = if segment.bytes().all(|b| b.is_ascii_digit()) {
            segment
                .parse::<usize>()
                .ok()
                .and_then(|idx| locate_item(lines, idx, start, end, indent, blanked))
        } else {
            None
        };
        if located.is_none() {
            located = locate_key(lines, segment, start, end, indent);
        }
        let Some((l, s, e, ind)) = located else {
            break;
        };
        line = l;
        start = s;
        end = e;
        indent = ind;
    }

    line
}

fn locate_key(
    lines: &[String],
    key: &str,
    start: usize,
    end: usize,
    indent: isize,
) -> Option<(usize, usize, usize, isize)> {
    let mut child_indent: Option<isize> = None;
    for (i, line_indent) in significant_lines(lines, start, end) {
        if line_indent <= indent {
            break;
        }
        let ci = *child_indent.get_or_insert(line_indent);
        if line_indent == ci && line_matches_key(&lines[i], key) {
            let node_end = end_of_node(lines, i + 1, end, line_indent, true);
            return Some((i + 1, i + 1, node_end, line_indent));
        }
    }
    None
}

fn locate_item(
    lines: &mut [String],
    index: usize,
    start: usize,
    end: usize,
    indent: isize,
    blanked: &mut Vec<(usize, usize)>,
) -> Option<(usize, usize, usize, isize)> {
    let mut item_indent: Option<isize> = None;
    let mut found = 0usize;

    let sig: Vec<(usize, isize)> = significant_lines(lines, start, end);
    for (i, line_indent) in sig {
        let is_item = is_sequence_item(&lines[i]);
        if line_indent < indent || (line_indent == indent && !is_item) {
            break;
        }
        let ii = *item_indent.get_or_insert(line_indent);
        if line_indent != ii || !is_item {
            continue;
        }
        if found != index {
            found += 1;
            continue;
        }
        let children_end = end_of_node(lines, i + 1, end, line_indent, false);
        // Blank out the dash so a key written on the item line ("- name: a") is seen as a child of
        // the item, indented past it.
        if let Some(dash_pos) = lines[i].find('-') {
            lines[i].replace_range(dash_pos..dash_pos + 1, " ");
            blanked.push((i, dash_pos));
        }
        return Some((i + 1, i, children_end, line_indent));
    }
    None
}

fn end_of_node(
    lines: &[String],
    start: usize,
    end: usize,
    indent: isize,
    flush_sequence_continues: bool,
) -> usize {
    for (i, line_indent) in significant_lines(lines, start, end) {
        if line_indent > indent {
            continue;
        }
        if line_indent == indent && flush_sequence_continues && is_sequence_item(&lines[i]) {
            continue;
        }
        return i;
    }
    end
}

fn significant_lines(lines: &[String], start: usize, end: usize) -> Vec<(usize, isize)> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate().take(end.min(lines.len())).skip(start) {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let ind = (line.len() - trimmed.len()) as isize;
        out.push((i, ind));
    }
    out
}

fn is_sequence_item(line: &str) -> bool {
    let trimmed = line.trim_start_matches(|c: char| c.is_whitespace());
    trimmed == "-"
        || trimmed
            .strip_prefix('-')
            .is_some_and(|r| r.starts_with(|c: char| c.is_whitespace()))
}

fn line_matches_key(line: &str, key: &str) -> bool {
    let trimmed = line.trim_start_matches(|c: char| c.is_whitespace());
    let rest = if let Some(r) = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_prefix(key))
        .and_then(|s| s.strip_prefix('"'))
    {
        r
    } else if let Some(r) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_prefix(key))
        .and_then(|s| s.strip_prefix('\''))
    {
        r
    } else if let Some(r) = trimmed.strip_prefix(key) {
        r
    } else {
        return false;
    };

    let after_ws = rest.trim_start_matches(|c: char| c.is_whitespace());
    let Some(after_colon) = after_ws.strip_prefix(':') else {
        return false;
    };
    after_colon.is_empty() || after_colon.starts_with(|c: char| c.is_whitespace())
}
