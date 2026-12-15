#![no_main]

use laravel_rust_yaml_core::{FileHeaderSchemaResolver, FileUri};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let resolver = FileHeaderSchemaResolver::new();
        let _ = resolver.resolve(s, Some("/workspace/config/app.yaml"));
        let _ = FileUri::to_path(s);
        let _ = FileUri::from_path(s);
    }
});
