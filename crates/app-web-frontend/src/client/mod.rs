//! The browser script, assembled from one file per area.
//!
//! All parts share one function scope: `core.js` opens it and `start.js`
//! closes it, so the order below matters and a single part is not a script.
//! Each area lists its own files in its `mod.rs`, and adds its views with
//! `registerView`. The script runs after the document is read (`defer`).

use std::sync::LazyLock;

mod account;
mod commerce;
mod gameplay;
mod social;

fn script(gallery: &str) -> String {
    [
        include_str!("core.js"),
        include_str!("motion_choice.js"),
        include_str!("motion_setting.js"),
        include_str!("answers.js"),
        include_str!("pictures.js"),
        include_str!("image_effects.js"),
        include_str!("components.js"),
        include_str!("picker.js"),
        include_str!("destinations.js"),
        include_str!("tooltip.js"),
        gameplay::SHARED,
        include_str!("realtime.js"),
        include_str!("quick_start.js"),
        include_str!("shell.js"),
        include_str!("page_head.js"),
        include_str!("auth.js"),
        gameplay::VIEWS,
        include_str!("theme_clock.js"),
        social::STANDINGS_AND_MESSAGES,
        commerce::VIEWS,
        social::NOTIFICATIONS_AND_ALLIANCE,
        account::VIEWS,
        include_str!("status.js"),
        include_str!("ads.js"),
        include_str!("staff_view.js"),
        include_str!("language.js"),
        include_str!("language_menu.js"),
        include_str!("cookie_settings.js"),
        include_str!("footer_links.js"),
        include_str!("language_change.js"),
        include_str!("install.js"),
        "  const playerPathRules = ",
        include_str!("player_paths.json"),
        ";\n",
        include_str!("player_paths.js"),
        include_str!("content_blocks.js"),
        include_str!("visits.js"),
        game_guide::site::READER,
        include_str!("views.js"),
        gallery,
        include_str!("start.js"),
    ]
    .concat()
}

pub(crate) static CLIENT_JS: LazyLock<String> = LazyLock::new(|| script(""));

/// What pages without a session need: a quarter of the whole. The rest is
/// loaded once such a page can be used, see `start.js`.
pub(crate) static PUBLIC_JS: LazyLock<String> = LazyLock::new(|| {
    [
        include_str!("core.js"),
        include_str!("motion_choice.js"),
        include_str!("motion_setting.js"),
        include_str!("answers.js"),
        include_str!("pictures.js"),
        include_str!("image_effects.js"),
        include_str!("components.js"),
        include_str!("picker.js"),
        include_str!("destinations.js"),
        include_str!("tooltip.js"),
        gameplay::SHARED,
        include_str!("realtime.js"),
        include_str!("shell.js"),
        include_str!("auth.js"),
        account::PUBLIC,
        include_str!("sky_start.js"),
        include_str!("status.js"),
        include_str!("staff_view.js"),
        include_str!("language.js"),
        include_str!("language_menu.js"),
        include_str!("cookie_settings.js"),
        include_str!("footer_links.js"),
        include_str!("language_change.js"),
        include_str!("install.js"),
        include_str!("content_blocks.js"),
        include_str!("visits.js"),
        include_str!("start.js"),
    ]
    .concat()
});

/// Scripts of their own, outside of the scope above. The first one is put
/// together by `install.rs`, the other belongs to the page without a connection.
pub(crate) const WORKER_JS: &str = include_str!("worker.js");
pub(crate) const OFFLINE_JS: &str = include_str!("offline.js");
/// The living sky behind the pages for signing in, loaded by `sky_start.js`.
pub(crate) const SKY_JS: &str = include_str!("sky.js");

/// The script with the component gallery, for development. Not in a release build.
#[cfg(debug_assertions)]
pub(crate) static GALLERY_JS: LazyLock<String> =
    LazyLock::new(|| script(include_str!("gallery.js")));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_is_limited_to_inventory_device_security_and_saved_addresses() {
        for contract in ["dataset.pending", "escapeHtml", "safeAssetPath"] {
            assert!(
                CLIENT_JS.contains(contract),
                "missing UI behavior {contract}"
            );
        }
        // Only the cookie dialog inventories local key names. It never reads
        // values, writes data or clears the player's storage.
        let inventory = include_str!("cookie_settings.js");
        let device = include_str!("account/device.js");
        let addresses = include_str!("gameplay/addresses.js");
        assert!(CLIENT_JS.contains(addresses));
        assert!(!PUBLIC_JS.contains(addresses));
        assert!(inventory.contains("universus.addresses"));
        assert!(addresses.contains("'universus.addresses.' + universeId + '.' + userId"));
        assert_eq!(addresses.matches("localStorage").count(), 3);
        assert!(CLIENT_JS.contains(device));
        assert!(!PUBLIC_JS.contains(device));
        for key in ["universus.device-security", "universus.last-input"] {
            assert!(inventory.contains(key) && device.contains(key));
        }
        for bundle in [&*CLIENT_JS, &*PUBLIC_JS] {
            assert!(bundle.contains(inventory));
            assert!(!bundle
                .replace(inventory, "")
                .replace(device, "")
                .replace(addresses, "")
                .contains("localStorage"));
        }
        for forbidden in ["getItem", "setItem", "removeItem", ".clear(", "storage["] {
            assert!(!inventory.contains(forbidden), "{forbidden}");
        }
        assert_eq!(inventory.matches("localStorage").count(), 5);
        let accesses: Vec<_> = inventory
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("storage"))
            .collect();
        assert_eq!(
            accesses,
            [
                "const storage = window[area];",
                "const length = storage.length;",
                "const name = storage.key(i);",
            ]
        );
    }

    /// Node.js reads the assembled scripts: the parts are no scripts alone.
    #[test]
    fn the_assembled_scripts_are_valid() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        assert!(PUBLIC_JS.len() * 2 < CLIENT_JS.len());
        for script in [&*CLIENT_JS, &*PUBLIC_JS, &*GALLERY_JS, SKY_JS] {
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
}
