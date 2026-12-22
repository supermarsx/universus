//! The fakes accept anybody's money. They must never be in a deployed service.

use std::process::Command;

#[test]
fn no_service_is_built_with_the_fakes() {
    // Without development dependencies, this is what `cargo build --release
    // --workspace --bins` resolves.
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--workspace", "--locked", "--offline"])
        .args([
            "-e",
            "normal,build,features",
            "-i",
            "adapter-provider-payments",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let tree = String::from_utf8_lossy(&output.stdout);
    let problem = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{problem}");
    assert!(tree.contains("adapter-provider-payments"), "{tree}");
    assert!(!tree.contains("fakes"), "{tree}");
}
