#![no_main]

use laravel_rust_yaml_core::{LintOptions, Linter, ParserLimits};
use libfuzzer_sys::fuzz_target;
use std::sync::atomic::{AtomicU64, Ordering};

/// The schema is written to its own file for every input: `$ref` targets outside that directory
/// do not exist.
fuzz_target!(|data: &[u8]| {
    let Some(split) = data.iter().position(|&byte| byte == b'\n') else {
        return;
    };
    let (schema, yaml) = data.split_at(split);
    let yaml = &yaml[1..];
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = format!(
        "{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let dir = std::env::temp_dir().join(format!("laravel-rust-yaml-fuzz-{unique}"));
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("schema.json");
    if std::fs::write(&path, schema).is_ok() {
        let mut options = LintOptions::default();
        options.limits = ParserLimits::new()
            .with_max_input_bytes(64 * 1024)
            .with_max_nesting_level(32)
            .with_max_aliases_for_collections(32)
            .with_max_aliased_nodes(2_048)
            .with_max_aliased_bytes(64 * 1024)
            .with_max_nested_bytes(256 * 1024)
            .with_max_nodes(4_096);
        options.schema = path.to_str().map(str::to_owned);
        let linter = Linter::new(options);
        if let Ok(yaml) = std::str::from_utf8(yaml) {
            let _ = linter.lint_str(yaml, Some("document.yaml"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
});
