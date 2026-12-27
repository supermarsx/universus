//! Runs the tests of the browser scripts, which are in `tests/client`.

use std::path::Path;
use std::process::Command;

#[test]
fn browser_script_tests_pass() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/client");
    let result = Command::new("node")
        .args([
            "--test",
            "--test-reporter=spec",
            "commands.test.mjs",
            "demolition.test.mjs",
            "production.test.mjs",
            "pictures.test.mjs",
            "realtime.test.mjs",
            "register.test.mjs",
            "challenge.test.mjs",
            "refusals.test.mjs",
            "joint.test.mjs",
            "scouting.test.mjs",
            "privacy.test.mjs",
            "email.test.mjs",
            "account.test.mjs",
            "social.test.mjs",
            "texts.test.mjs",
            "language.test.mjs",
            "ads.test.mjs",
            "view.test.mjs",
            "forms.test.mjs",
            "clock.test.mjs",
            "warnings.test.mjs",
            "status.test.mjs",
            "tooltip.test.mjs",
            "forecast.test.mjs",
            "unit_orders.test.mjs",
            "answers.test.mjs",
            "energy.test.mjs",
            "page_head.test.mjs",
            "motion.test.mjs",
            "homeworld.test.mjs",
            "world_kind.test.mjs",
            "art.test.mjs",
            "details.test.mjs",
            "sky.test.mjs",
        ])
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
