//! Script parts of the configuration, commerce, platform and access pages.
//!
//! They share one block, so their names cannot clash with those of other areas.

pub(super) const SCRIPT: &str = concat!(
    "  {\n",
    include_str!("common.js"),
    "  const botHandles = ",
    include_str!("../../../../platform-db/src/admin/bot_handles.json"),
    ";\n",
    include_str!("keyboard.js"),
    include_str!("multipliers.js"),
    include_str!("expedition_chances.js"),
    include_str!("branding.js"),
    include_str!("content.js"),
    include_str!("game.js"),
    include_str!("achievements.js"),
    include_str!("player_events.js"),
    include_str!("seasons.js"),
    include_str!("commerce.js"),
    include_str!("support.js"),
    include_str!("platform.js"),
    include_str!("watch.js"),
    include_str!("access.js"),
    "  }\n",
);

#[cfg(test)]
mod tests {
    /// Amounts of a wrong size would be the wrong amounts of money.
    #[test]
    fn the_page_and_the_server_agree_on_the_digits_of_currencies() {
        let server = include_str!("../../../../adapter-provider-payments/src/money.rs");
        for name in ["NO_DECIMALS", "THREE_DECIMALS"] {
            let find = |source: &'static str, quote: char| {
                let line = source.split(name).nth(1).unwrap();
                line.split(quote).nth(1).unwrap()
            };
            assert_eq!(find(server, '"'), find(super::SCRIPT, '\''), "{name}");
        }
    }
}
