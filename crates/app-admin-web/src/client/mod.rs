//! The admin script, assembled from one file per area.
//!
//! All parts share one function scope, which the first one opens and
//! `start.js` closes. The first four parts are those of the player site, so
//! both sites have the same forms, tables, dialogs, messages, tooltips and menu
//! of languages. Where the admin site behaves differently, `session.js`
//! declares the function again; the later declaration counts.
//!
//! To add a script, list it in `SCRIPT` of its area's `mod.rs`. It adds its
//! views with `registerView('name', async (root) => {...})` and calls the API
//! with `staffApi(path, options)`.

mod configuration;
mod people;

const AUTH: &str = include_str!("../../../app-web-frontend/src/client/auth.js");

pub(crate) fn script() -> String {
    [
        include_str!("../../../app-web-frontend/src/client/core.js"),
        include_str!("../../../app-web-frontend/src/client/motion_choice.js"),
        include_str!("../../../app-web-frontend/src/client/motion_setting.js"),
        include_str!("../../../app-web-frontend/src/client/sky_start.js"),
        include_str!("../../../app-web-frontend/src/client/image_effects.js"),
        include_str!("resources.js"),
        // Reuse the player catalogue's tile map, without loading its checkout.
        include_str!("../../../app-web-frontend/src/client/commerce/shared.js")
            .split_once("  const shopLine =")
            .expect("shop artwork section")
            .0,
        include_str!("../../../app-web-frontend/src/client/components.js"),
        include_str!("../../../app-web-frontend/src/client/picker.js"),
        include_str!("../../../app-web-frontend/src/client/tooltip.js"),
        include_str!("../../../app-web-frontend/src/client/social/badge_art.js"),
        include_str!("../../../app-web-frontend/src/client/language_menu.js"),
        challenge_solver(),
        passkey_helpers(),
        include_str!("session.js"),
        include_str!("steps.js"),
        "  function registerStaffViews(page) {\n",
        include_str!("overview.js"),
        include_str!("staff_chat.js"),
        include_str!("security.js"),
        include_str!("rewards.js"),
        "  let openPlayerView, showPlayerBot;\n",
        people::SCRIPT,
        configuration::SCRIPT,
        "  }\n",
        include_str!("review.js"),
        include_str!("live.js"),
        include_str!("navigation.js"),
        "  const staffRoutes = ",
        include_str!("routes.json"),
        ";\n",
        include_str!("routes.js"),
        include_str!("start.js"),
    ]
    .concat()
}

// Use exactly the player site's browser WebAuthn conversion and feature checks.
fn passkey_helpers() -> &'static str {
    let start = AUTH.find("  function supportsPasskeys(").unwrap();
    let end = AUTH.find("  // Share the submit lock").unwrap();
    &AUTH[start..end]
}

/// The part of `auth.js` that solves the challenge the API asks for after
/// failed sign-ins.
fn challenge_solver() -> &'static str {
    let start = AUTH
        .find("  const SHA_CONSTANTS")
        .expect("the start of the challenge in auth.js");
    let end = AUTH
        .find("  const CAPTCHA_SCRIPT")
        .expect("the end of the challenge in auth.js");
    &AUTH[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// Node.js reads the assembled script: the parts are no scripts alone.
    #[test]
    fn the_assembled_script_is_valid_and_keeps_nothing() {
        let script = script();
        for word in ["localStorage", "sessionStorage", "eval(", "/game-api/"] {
            assert!(!script.contains(word), "{word}");
        }
        assert!(challenge_solver().contains("async function solveChallenge"));
        let mut node = Command::new("node")
            .args(["--check", "-"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("this test needs Node.js");
        let mut input = node.stdin.take().unwrap();
        input.write_all(script.as_bytes()).unwrap();
        drop(input);
        let result = node.wait_with_output().unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success(), "{error}");
    }
}
