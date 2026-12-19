#![no_main]

use laravel_rust_yaml_core::{ParseFlags, Parser, ParserLimits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = ParserLimits::new()
        .with_max_input_bytes(64 * 1024)
        .with_max_nesting_level(32)
        .with_max_aliases_for_collections(32)
        .with_max_aliased_nodes(2_048)
        .with_max_aliased_bytes(64 * 1024)
        .with_max_nested_bytes(256 * 1024)
        .with_max_nodes(4_096);

    if let Ok(parser) = Parser::with_limits(limits) {
        let _ = parser.parse_bytes(data, ParseFlags::NONE);
        let _ = parser.parse_bytes(
            data,
            ParseFlags::CUSTOM_TAGS | ParseFlags::DATETIME | ParseFlags::OBJECT_FOR_MAP,
        );
        let _ = parser.parse_bytes(
            data,
            ParseFlags::OBJECT | ParseFlags::CONSTANT | ParseFlags::EXCEPTION_ON_INVALID_TYPE,
        );
        let _ = parser.parse_bytes(data, ParseFlags::EXCEPTION_ON_ALIAS);
    }
});
