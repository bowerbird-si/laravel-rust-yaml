//! Conformance test runner executing all 235 PHP-generated fixtures against
//! `laravel-rust-yaml-core`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use laravel_rust_yaml_core::{
    ConstantResolver, DumpFlags, Dumper, FileHeaderSchemaResolver, ParseFlags, Parser, TaggedValue, Yaml,
    YamlDateTime, YamlKey, YamlMapping, YamlValue,
};
use serde_json::Value as JsonValue;

fn fixtures_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fixtures")
}

fn load_fixture_group(name: &str) -> Vec<JsonValue> {
    let path = fixtures_dir().join(format!("{name}.json"));
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()));
    let doc: JsonValue = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("failed to parse JSON {}: {e}", path.display()));
    doc["cases"]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases array in {}", path.display()))
        .clone()
}

fn parse_flags(val: Option<&JsonValue>) -> ParseFlags {
    let mut flags = ParseFlags::NONE;
    if let Some(arr) = val.and_then(JsonValue::as_array) {
        for item in arr {
            match item.as_str().expect("flag name must be string") {
                "PARSE_EXCEPTION_ON_INVALID_TYPE" => flags |= ParseFlags::EXCEPTION_ON_INVALID_TYPE,
                "PARSE_OBJECT" => flags |= ParseFlags::OBJECT,
                "PARSE_OBJECT_FOR_MAP" => flags |= ParseFlags::OBJECT_FOR_MAP,
                "PARSE_DATETIME" => flags |= ParseFlags::DATETIME,
                "PARSE_CONSTANT" => flags |= ParseFlags::CONSTANT,
                "PARSE_CUSTOM_TAGS" => flags |= ParseFlags::CUSTOM_TAGS,
                "PARSE_EXCEPTION_ON_ALIAS" => flags |= ParseFlags::EXCEPTION_ON_ALIAS,
                other => panic!("unknown parse flag: {other}"),
            }
        }
    }
    flags
}

fn dump_flags(val: Option<&JsonValue>) -> DumpFlags {
    let mut flags = DumpFlags::NONE;
    if let Some(arr) = val.and_then(JsonValue::as_array) {
        for item in arr {
            match item.as_str().expect("flag name must be string") {
                "DUMP_OBJECT" => flags |= DumpFlags::OBJECT,
                "DUMP_EXCEPTION_ON_INVALID_TYPE" => flags |= DumpFlags::EXCEPTION_ON_INVALID_TYPE,
                "DUMP_OBJECT_AS_MAP" => flags |= DumpFlags::OBJECT_AS_MAP,
                "DUMP_MULTI_LINE_LITERAL_BLOCK" => flags |= DumpFlags::MULTI_LINE_LITERAL_BLOCK,
                "DUMP_EMPTY_ARRAY_AS_SEQUENCE" => flags |= DumpFlags::EMPTY_ARRAY_AS_SEQUENCE,
                "DUMP_NULL_AS_TILDE" => flags |= DumpFlags::NULL_AS_TILDE,
                "DUMP_NUMERIC_KEY_AS_STRING" => flags |= DumpFlags::NUMERIC_KEY_AS_STRING,
                "DUMP_NULL_AS_EMPTY" => flags |= DumpFlags::NULL_AS_EMPTY,
                "DUMP_COMPACT_NESTED_MAPPING" => flags |= DumpFlags::COMPACT_NESTED_MAPPING,
                "DUMP_FORCE_DOUBLE_QUOTES_ON_VALUES" => flags |= DumpFlags::FORCE_DOUBLE_QUOTES_ON_VALUES,
                other => panic!("unknown dump flag: {other}"),
            }
        }
    }
    flags
}

fn decode_wire_value(node: &JsonValue) -> YamlValue {
    match node["t"].as_str().expect("missing t") {
        "null" => YamlValue::Null,
        "bool" => YamlValue::Bool(node["v"].as_bool().expect("bool")),
        "int" => YamlValue::Int(node["v"].as_i64().expect("int")),
        "float" => {
            if let Some(sp) = node["special"].as_str() {
                match sp {
                    "inf" => YamlValue::Float(f64::INFINITY),
                    "-inf" => YamlValue::Float(f64::NEG_INFINITY),
                    "nan" => YamlValue::Float(f64::NAN),
                    other => panic!("unknown special float: {other}"),
                }
            } else {
                YamlValue::Float(node["v"].as_f64().expect("float"))
            }
        }
        "str" => YamlValue::String(node["v"].as_str().expect("str").to_owned()),
        "bytes" => {
            let bytes = BASE64_STANDARD
                .decode(node["b64"].as_str().expect("b64"))
                .expect("valid b64");
            YamlValue::Binary(bytes)
        }
        "datetime" => {
            let iso = node["iso"].as_str().expect("iso");
            YamlValue::DateTime(YamlDateTime::parse(iso).expect("valid iso datetime"))
        }
        "seq" => {
            let items = node["v"]
                .as_array()
                .expect("seq array")
                .iter()
                .map(decode_wire_value)
                .collect();
            YamlValue::Sequence(items)
        }
        "map" => {
            let is_obj = node["object"].as_bool().unwrap_or(false);
            let mut map = if is_obj {
                YamlMapping::new_object()
            } else {
                YamlMapping::new()
            };
            for entry in node["v"].as_array().expect("map entries") {
                let key = if let Some(n) = entry["k"].as_i64() {
                    YamlKey::Int(n)
                } else {
                    YamlKey::String(entry["k"].as_str().expect("key str").to_owned())
                };
                map.insert(key, decode_wire_value(&entry["v"]));
            }
            YamlValue::Mapping(map)
        }
        "tagged" => {
            let tag = node["tag"].as_str().expect("tag");
            YamlValue::Tagged(Box::new(TaggedValue::new(tag, decode_wire_value(&node["v"]))))
        }
        other => panic!("unexpected wire type: {other}"),
    }
}

fn assert_value_matches_wire(case_id: &str, actual: &YamlValue, expected_wire: &JsonValue) {
    let expected_type = expected_wire["t"].as_str().expect("wire type");
    match expected_type {
        "null" => assert!(
            matches!(actual, YamlValue::Null),
            "case {case_id}: expected null, got {actual:?}"
        ),
        "bool" => assert_eq!(
            actual,
            &YamlValue::Bool(expected_wire["v"].as_bool().expect("bool")),
            "case {case_id}"
        ),
        "int" => assert_eq!(
            actual,
            &YamlValue::Int(expected_wire["v"].as_i64().expect("int")),
            "case {case_id}"
        ),
        "float" => {
            let YamlValue::Float(actual_f) = actual else {
                panic!("case {case_id}: expected float, got {actual:?}");
            };
            if let Some(sp) = expected_wire["special"].as_str() {
                match sp {
                    "inf" => assert!(
                        actual_f.is_infinite() && actual_f.is_sign_positive(),
                        "case {case_id}: expected +inf, got {actual_f}"
                    ),
                    "-inf" => assert!(
                        actual_f.is_infinite() && actual_f.is_sign_negative(),
                        "case {case_id}: expected -inf, got {actual_f}"
                    ),
                    "nan" => assert!(actual_f.is_nan(), "case {case_id}: expected NaN, got {actual_f}"),
                    other => panic!("unknown special {other}"),
                }
            } else {
                let exp_f = expected_wire["v"].as_f64().expect("float");
                assert!(
                    (*actual_f - exp_f).abs() < 1e-9,
                    "case {case_id}: expected float {exp_f}, got {actual_f}"
                );
            }
        }
        "str" => {
            let exp_s = expected_wire["v"].as_str().expect("str");
            assert_eq!(actual, &YamlValue::String(exp_s.to_owned()), "case {case_id}");
        }
        "bytes" => {
            let exp_b = BASE64_STANDARD
                .decode(expected_wire["b64"].as_str().expect("b64"))
                .expect("valid b64");
            assert_eq!(actual, &YamlValue::Binary(exp_b), "case {case_id}");
        }
        "datetime" => {
            let YamlValue::DateTime(dt) = actual else {
                panic!("case {case_id}: expected datetime, got {actual:?}");
            };
            assert_eq!(
                dt.to_iso8601(),
                expected_wire["iso"].as_str().expect("iso"),
                "case {case_id} iso"
            );
            assert_eq!(
                dt.unix_timestamp(),
                expected_wire["epoch"].as_i64().expect("epoch"),
                "case {case_id} epoch"
            );
            assert_eq!(
                i64::from(dt.microsecond()),
                expected_wire["micros"].as_i64().expect("micros"),
                "case {case_id} micros"
            );
            assert_eq!(
                i64::from(dt.offset_seconds()),
                expected_wire["offset"].as_i64().expect("offset"),
                "case {case_id} offset"
            );
        }
        "seq" => {
            let exp_items = expected_wire["v"].as_array().expect("seq array");
            match actual {
                YamlValue::Sequence(items) => {
                    assert_eq!(
                        items.len(),
                        exp_items.len(),
                        "case {case_id}: sequence length mismatch: actual={items:?}"
                    );
                    for (idx, (a, e)) in items.iter().zip(exp_items.iter()).enumerate() {
                        assert_value_matches_wire(&format!("{case_id}[{idx}]"), a, e);
                    }
                }
                YamlValue::Mapping(m) if !m.is_object() && m.is_empty() && exp_items.is_empty() => {
                    // PHP represents both empty [] and empty {} as `[]` when PARSE_OBJECT_FOR_MAP is off.
                }
                other => panic!("case {case_id}: expected seq, got {other:?}"),
            }
        }
        "map" => {
            let exp_obj = expected_wire["object"].as_bool().unwrap_or(false);
            let exp_entries = expected_wire["v"].as_array().expect("map entries");
            let YamlValue::Mapping(map) = actual else {
                panic!("case {case_id}: expected map, got {actual:?}");
            };
            assert_eq!(
                map.is_object(),
                exp_obj,
                "case {case_id}: mapping object flag mismatch"
            );
            assert_eq!(
                map.len(),
                exp_entries.len(),
                "case {case_id}: map len mismatch: actual={map:?}"
            );
            for ((ak, av), exp_entry) in map.iter().zip(exp_entries.iter()) {
                let exp_key = if let Some(n) = exp_entry["k"].as_i64() {
                    YamlKey::Int(n)
                } else {
                    YamlKey::String(exp_entry["k"].as_str().expect("key").to_owned())
                };
                assert_eq!(ak, &exp_key, "case {case_id}: key order/type mismatch");
                assert_value_matches_wire(&format!("{case_id}.{ak}"), av, &exp_entry["v"]);
            }
        }
        "tagged" => {
            let YamlValue::Tagged(t) = actual else {
                panic!("case {case_id}: expected tagged, got {actual:?}");
            };
            assert_eq!(
                t.tag(),
                expected_wire["tag"].as_str().expect("tag"),
                "case {case_id} tag"
            );
            assert_value_matches_wire(&format!("{case_id}!{}", t.tag()), t.value(), &expected_wire["v"]);
        }
        "php_object" => {
            // Documented security divergence: Rust never instantiates PHP objects; it returns an
            // inert TaggedValue("php/object", String(payload)) instead.
            let YamlValue::Tagged(t) = actual else {
                panic!("case {case_id}: expected safe inert TaggedValue(php/object), got {actual:?}");
            };
            assert_eq!(t.tag(), "php/object", "case {case_id}");
            assert_eq!(
                t.value().as_str(),
                expected_wire["serialized"].as_str(),
                "case {case_id} payload"
            );
        }
        other => panic!("case {case_id}: unhandled wire type {other}"),
    }
}

fn run_parse_group(group: &str) {
    let cases = load_fixture_group(group);
    let mut constants = ConstantResolver::new();
    constants.define_constant(
        "CONFORMANCE_TEST_STRING",
        YamlValue::String("hello-const".to_owned()),
    );
    constants.define_constant("CONFORMANCE_TEST_INT", YamlValue::Int(42));

    for case in &cases {
        let id = case["id"].as_str().expect("id");
        let flags = parse_flags(case.get("flags"));
        let max_nesting = case
            .get("max_nesting")
            .and_then(JsonValue::as_i64)
            .unwrap_or(Parser::DEFAULT_MAX_NESTING_LEVEL as i64) as i32;
        let max_aliases = case
            .get("max_aliases")
            .and_then(JsonValue::as_i64)
            .unwrap_or(Parser::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS as i64) as i32;

        let parser_res = Parser::with_symfony_limits(max_nesting, max_aliases)
            .map(|p| p.with_constants(constants.clone()));

        let actual = parser_res.and_then(|parser| {
            if let Some(b64) = case.get("input_b64").and_then(JsonValue::as_str) {
                let bytes = BASE64_STANDARD.decode(b64).expect("valid input_b64");
                parser.parse_bytes(&bytes, flags)
            } else {
                let input = case["input"].as_str().expect("input string");
                parser.parse(input, flags)
            }
        });

        let out = &case["out"];
        if id == "flag-php-object-enabled-php-oracle" {
            // Documented security divergence (parse.php_object): PHP unserializes stdClass; Rust
            // never instantiates PHP objects and returns a safe inert TaggedValue("php/object").
            let val = actual.unwrap_or_else(|e| panic!("case {id}: expected inert TaggedValue, got {e}"));
            let tagged = val.as_tagged().expect("expected TaggedValue");
            assert_eq!(tagged.tag(), "php/object");
            assert_eq!(
                tagged.value().as_str(),
                Some("O:8:\"stdClass\":1:{s:1:\"a\";i:1;}")
            );
            continue;
        }
        if out["ok"].as_bool().expect("ok bool") {
            let val = actual.unwrap_or_else(|e| {
                panic!("case {id} ({group}): expected Ok, got Err: {e}");
            });
            assert_value_matches_wire(id, &val, &out["value"]);
        } else {
            let err = actual.expect_err(&format!(
                "case {id} ({group}): expected error {:?}, got Ok",
                out["error"]
            ));
            let expected_msg = out["error"]["message"].as_str().expect("error message");
            assert_eq!(
                err.to_string(),
                expected_msg,
                "case {id} ({group}): error message mismatch"
            );
        }
    }
}

#[test]
fn conformance_parse_scalars() {
    run_parse_group("parse_scalars");
}

#[test]
fn conformance_parse_block() {
    run_parse_group("parse_block");
}

#[test]
fn conformance_parse_inline() {
    run_parse_group("parse_inline");
}

#[test]
fn conformance_parse_block_scalars() {
    run_parse_group("parse_block_scalars");
}

#[test]
fn conformance_parse_anchors_aliases() {
    run_parse_group("parse_anchors_aliases");
}

#[test]
fn conformance_parse_dates_tags() {
    run_parse_group("parse_dates_tags");
}

#[test]
fn conformance_dump_scalars_collections() {
    let cases = load_fixture_group("dump_scalars_collections");
    for case in &cases {
        let id = case["id"].as_str().expect("id");
        let input = decode_wire_value(&case["input"]);
        let inline = case.get("inline").and_then(JsonValue::as_i64).unwrap_or(2) as i32;
        let indent = case.get("indent").and_then(JsonValue::as_i64).unwrap_or(4) as i32;
        let flags = dump_flags(case.get("flags"));
        let use_dumper = case
            .get("use_dumper")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);

        let actual = if use_dumper {
            let init_indent = case
                .get("initial_indent")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as usize;
            Dumper::new(indent).and_then(|d| d.dump(&input, inline, init_indent, flags))
        } else {
            Yaml::dump(&input, inline, indent, flags)
        };

        let out = &case["out"];
        if out["ok"].as_bool().expect("ok") {
            let yaml = actual.unwrap_or_else(|e| {
                panic!("case {id}: expected Ok yaml, got Err: {e}");
            });
            assert_eq!(
                yaml,
                out["yaml"].as_str().expect("yaml"),
                "case {id}: dumped YAML mismatch"
            );
        } else {
            let err = actual.expect_err(&format!("case {id}: expected error, got Ok"));
            assert_eq!(
                err.to_string(),
                out["error"]["message"].as_str().expect("error msg"),
                "case {id}: dump error mismatch"
            );
        }
    }
}

#[test]
fn conformance_schema_header_resolver() {
    let cases = load_fixture_group("schema_header");
    let resolver = FileHeaderSchemaResolver::new();
    for case in &cases {
        let id = case["id"].as_str().expect("id");
        let input = case["input"].as_str().expect("input");
        let file = case.get("file").and_then(JsonValue::as_str);
        let actual = resolver.resolve(input, file);
        let expected = case["out"]["schema"].as_str().map(str::to_owned);
        assert_eq!(actual, expected, "case {id}: schema header mismatch");
    }
}
