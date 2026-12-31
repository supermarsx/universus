//! The style sheet, one file per layer. `styles/tokens.css` has the colours
//! and sizes; `styles/legacy.css` has the pages not rebuilt yet.

/// Page background, also used by the browser's own bars.
pub(crate) const BACKGROUND: &str = "#0b0e1c";

// Shared by the entry pages and the signed-in game. This is also the only
// sheet the service worker needs to precache for the offline page.
const SHARED_PARTS: &[&str] = &[
    include_str!("styles/tokens.css"),
    include_str!("styles/base.css"),
    include_str!("styles/space.css"),
    include_str!("styles/shell.css"),
    include_str!("styles/components.css"),
    include_str!("styles/tooltip.css"),
    include_str!("styles/ads.css"),
    include_str!("styles/legacy.css"),
    include_str!("styles/resource_pictures.css"),
];

const GAME_PARTS: &[&str] = &[
    include_str!("styles/page_head.css"),
    include_str!("styles/gameplay.css"),
    include_str!("styles/portrait_light.css"),
    include_str!("styles/livery.css"),
    include_str!("styles/order_readiness.css"),
    include_str!("styles/homeworld.css"),
    include_str!("styles/account.css"),
    include_str!("styles/quick_start.css"),
    include_str!("styles/shop_art.css"),
    include_str!("styles/social.css"),
    include_str!("styles/funding.css"),
    game_guide::site::STYLE,
];

pub(crate) fn shared_sheet(address: impl Fn(&str) -> String) -> String {
    let licenses = concat!(
        "/*! ",
        include_str!("../static/fonts/OFL.txt"),
        include_str!("../static/fonts/inter-OFL.txt"),
        " */"
    );
    fill_addresses(&[licenses, &SHARED_PARTS.concat()].concat(), address)
}

pub(crate) fn game_sheet(address: impl Fn(&str) -> String) -> String {
    fill_addresses(
        &[GAME_PARTS.concat(), crate::look::swatches()].concat(),
        address,
    )
}

/// Resolve embedded asset URLs once, before the sheet is fingerprinted.
fn fill_addresses(css: &str, address: impl Fn(&str) -> String) -> String {
    let mut pieces = css.split("static:");
    let mut result = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        let end = piece.find(')').expect("static: is used inside url()");
        result.push_str(&address(&piece[..end]));
        result.push_str(&piece[end..]);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_defined_once() {
        assert!(SHARED_PARTS[0].contains(&format!("--void: {BACKGROUND};")));
        for (index, part) in SHARED_PARTS.iter().chain(GAME_PARTS).enumerate().skip(1) {
            let colour = part.split('#').skip(1).find(|rest| {
                let digits = rest.chars().take_while(char::is_ascii_hexdigit).count();
                matches!(digits, 3 | 4 | 6 | 8)
            });
            assert_eq!(colour, None, "use a token in part {index}");
        }
    }

    #[test]
    fn addresses_are_filled_in() {
        let address = |name: &str| format!("/x/{name}");
        let css = shared_sheet(address) + &game_sheet(address);
        assert!(css.contains("url(/x/archivo.woff2)"));
        assert!(css.contains("url(/x/inter.woff2)"));
        assert!(css.contains("The Inter Project Authors"));
        assert!(css.contains("url(/x/button-grain.webp)"));
        assert!(css.contains("url(/x/brushed-metal.webp)"));
        assert!(!css.contains("static:"));
        assert!(!css.contains("icons-core-") && !css.contains("icons-things-"));
    }

    #[test]
    fn public_sheet_skips_the_game_and_keeps_entry_controls() {
        use flate2::{write::GzEncoder, Compression};
        use std::io::Write;
        let size = |text: &str| {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(text.as_bytes()).unwrap();
            encoder.finish().unwrap().len()
        };
        let address = |name: &str| crate::static_files::url(name).to_string();
        let entry = shared_sheet(address);
        let game = game_sheet(address);
        for selector in [
            ".landing-hero",
            "#login-form",
            ".signup-rules",
            ".event-changes",
            ".resource-picture",
        ] {
            assert!(entry.contains(selector), "{selector}");
        }
        for selector in [
            ".order-card {",
            ".chat-lines {",
            ".swatch-command",
            ".page-picture {",
        ] {
            assert!(
                !entry.contains(selector) && game.contains(selector),
                "{selector}"
            );
        }
        let bytes = size(&entry);
        let together = size(&(entry + &game));
        assert!(
            bytes * 2 < together,
            "{bytes} of {together} compressed bytes"
        );
    }

    /// Logical properties let a right-to-left language work without new pages.
    #[test]
    fn layout_has_no_fixed_left_or_right() {
        for part in SHARED_PARTS.iter().chain(GAME_PARTS) {
            for word in [
                "margin-left",
                "margin-right",
                "padding-left",
                "padding-right",
                "border-left",
                "border-right",
                "text-align:left",
                "text-align: left",
                "text-align:right",
                "text-align: right",
            ] {
                assert!(!part.contains(word), "{word}");
            }
        }
    }
}
