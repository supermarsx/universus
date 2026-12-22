//! The browser script, assembled from one file per area.
//!
//! All parts share one function scope: `core.js` opens it and `start.js`
//! closes it, so the order below matters and a single part is not a script.
//! Each area lists its own files in its `mod.rs`.

use std::sync::LazyLock;

mod account;
mod commerce;
mod gameplay;
mod social;

pub(crate) static CLIENT_JS: LazyLock<String> = LazyLock::new(|| {
    [
        "\n",
        include_str!("core.js"),
        gameplay::SHARED,
        include_str!("auth.js"),
        include_str!("realtime.js"),
        gameplay::VIEWS,
        social::STANDINGS_AND_MESSAGES,
        commerce::VIEWS,
        social::NOTIFICATIONS_AND_ALLIANCE,
        account::VIEWS,
        include_str!("ads.js"),
        include_str!("start.js"),
    ]
    .concat()
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_keeps_its_safety_helpers_and_stores_nothing() {
        for contract in ["dataset.pending", "escapeHtml", "safeAssetPath"] {
            assert!(
                CLIENT_JS.contains(contract),
                "missing UI behavior {contract}"
            );
        }
        assert!(!CLIENT_JS.contains("localStorage"));
    }
}
