use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub fn fake_engine(directory: &Path) -> PathBuf {
    let binary = directory.join("fake_engine.exe");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/fake_engine.rs");
    let compiler = option_env!("RUSTC").unwrap_or("rustc");
    let result = Command::new(compiler)
        .arg("--edition=2021")
        .arg(source)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("compile test-only fixture");
    assert!(
        result.status.success(),
        "cannot compile test-only fixture: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    binary
}
