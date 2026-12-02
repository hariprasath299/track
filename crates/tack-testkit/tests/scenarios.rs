//! Runs every scenario in `scenarios/` and fails if any does not pass.
//!
//! Run with `cargo test -p tack-testkit -- --nocapture` to see each result.

use std::path::Path;

#[tokio::test]
async fn scenario_suite() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("scenarios");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("the scenarios folder should exist")
        .map(|entry| entry.expect("a folder entry should be readable").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no scenarios found in {}", dir.display());

    // Cargo builds the helper program before this test and tells us where it is.
    let helper = Path::new(env!("CARGO_BIN_EXE_tack-test-helper"));

    let mut failed = Vec::new();
    for path in &paths {
        let file = path.file_name().unwrap().to_string_lossy();
        let problems = match tack_testkit::load(path) {
            Ok(scenario) if !scenario.runs_here() => {
                println!("skip  {file} (written for another platform)");
                continue;
            }
            Ok(scenario) => tack_testkit::run(&scenario, helper).await,
            Err(error) => vec![error.to_string()],
        };
        if problems.is_empty() {
            println!("pass  {file}");
        } else {
            println!("FAIL  {file}");
            for problem in &problems {
                println!("      {problem}");
            }
            failed.push(file.to_string());
        }
    }
    assert!(failed.is_empty(), "failing scenarios: {failed:?}");
}
