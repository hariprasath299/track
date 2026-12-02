//! Checks the Phase 0 gate locally: the built binary answers `--version`.

use std::process::Command;

#[test]
fn version_flag_prints_name_and_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_tack"))
        .arg("--version")
        .output()
        .expect("the tack binary should start");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), concat!("tack ", env!("CARGO_PKG_VERSION")));
}
