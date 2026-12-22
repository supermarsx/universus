//! Runs the tests of the page for apps that ask for access.

use std::path::Path;
use std::process::Command;

#[test]
fn the_page_for_apps_asks_and_answers_as_it_should() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/client");
    let result = Command::new("node")
        .args(["--test", "--test-reporter=spec", "assistant.test.mjs"])
        .current_dir(folder)
        .output()
        .expect("this test needs Node.js");
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
