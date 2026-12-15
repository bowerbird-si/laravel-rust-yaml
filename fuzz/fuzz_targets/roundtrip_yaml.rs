#![no_main]

use laravel_rust_yaml_core::{DumpFlags, ParseFlags, Parser, ParserLimits, Yaml};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = ParserLimits::new()
        .with_max_input_bytes(32 * 1024)
        .with_max_nesting_level(24)
        .with_max_aliases_for_collections(16)
        .with_max_aliased_nodes(1_024)
        .with_max_nodes(2_048);

    if let Ok(parser) = Parser::with_limits(limits)
        && let Ok(parsed) = parser.parse_bytes(data, ParseFlags::CUSTOM_TAGS | ParseFlags::DATETIME)
    {
        if let Ok(dumped) = Yaml::dump(&parsed, 3, 2, DumpFlags::MULTI_LINE_LITERAL_BLOCK) {
            let _ = parser.parse(&dumped, ParseFlags::CUSTOM_TAGS | ParseFlags::DATETIME);
        }
    }
});
