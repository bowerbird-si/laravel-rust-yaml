//! Quick start example compiled and verified in CI.

use laravel_rust_yaml::{DumpFlags, ParseFlags, Yaml};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = "\
service:
  host: app.example.test
  ports: [80, 443]
  tls: true
";

    let parsed = Yaml::parse(source, ParseFlags::NONE)?;
    let dumped = Yaml::dump(&parsed, 2, 2, DumpFlags::NONE)?;
    assert!(dumped.contains("host: app.example.test"));
    println!("{dumped}");
    Ok(())
}
