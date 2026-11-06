//! On wasm32-wasi `Thread.new` becomes `WasmSlot.spawn`, which runs the
//! block at once. Its handle must still answer what a caller asks of a
//! thread: `Timeout.timeout` joins its worker.

use roundhouse::emit::wasi_concurrency;

fn read(rel: &str) -> String {
    let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

#[test]
fn timeout_returns_the_block_value_and_raises_its_error() {
    let mut files = vec![
        ("runtime/wasm_slot.rb".to_string(), read("runtime/spinel/wasm_slot.rb")),
        ("runtime/timeout.rb".to_string(), read("runtime/ruby/timeout.rb")),
    ];
    wasi_concurrency::apply(&mut files);
    let timeout = &files[1].1;
    assert!(timeout.contains("WasmSlot.spawn"), "the rewrite reached timeout.rb:\n{timeout}");
    let dir = std::env::temp_dir().join(format!("wasi_spawn_handle_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (path, content) in &files {
        std::fs::write(dir.join(path.trim_start_matches("runtime/")), content).unwrap();
    }
    let script = r#"
class NoIPs < StandardError; end
raise "value" unless Timeout.timeout(1) { 42 } == 42
begin
  Timeout.timeout(1) { raise NoIPs }
  raise "no error"
rescue NoIPs
end
puts "ok"
"#;
    let out = std::process::Command::new("ruby")
        .arg("-r")
        .arg(dir.join("wasm_slot.rb"))
        .arg("-r")
        .arg(dir.join("timeout.rb"))
        .arg("-e")
        .arg(script)
        .output()
        .expect("run ruby");
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ok"),
        "Timeout.timeout on the WASI stand-ins:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
