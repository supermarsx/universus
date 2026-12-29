//! The style sheet, one file per layer. `styles/tokens.css` has the colours
//! and sizes; `styles/legacy.css` has the pages not rebuilt yet.

/// Page background, also used by the browser's own bars.
pub(crate) const BACKGROUND: &str = "#0b0e1c";

const PARTS: [&str; 21] = [
    include_str!("styles/tokens.css"),
    include_str!("styles/base.css"),
    include_str!("styles/space.css"),
    include_str!("styles/shell.css"),
    include_str!("styles/page_head.css"),
    include_str!("styles/components.css"),
    include_str!("styles/tooltip.css"),
    include_str!("styles/ads.css"),
    include_str!("styles/legacy.css"),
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
    include_str!("styles/resource_pictures.css"),
    game_guide::site::STYLE,
];

/// The complete style sheet. `url(static:name)` becomes the address of an
/// embedded file.
pub(crate) fn style_sheet(address: impl Fn(&str) -> String) -> String {
    let licenses = concat!(
        "/*! ",
        include_str!("../static/fonts/OFL.txt"),
        include_str!("../static/fonts/inter-OFL.txt"),
        " */"
    );
    let css = [licenses, &PARTS.concat(), &crate::look::swatches()].concat();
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
        assert!(PARTS[0].contains(&format!("--void: {BACKGROUND};")));
        for (index, part) in PARTS.iter().enumerate().skip(1) {
            let colour = part.split('#').skip(1).find(|rest| {
                let digits = rest.chars().take_while(char::is_ascii_hexdigit).count();
                matches!(digits, 3 | 4 | 6 | 8)
            });
            assert_eq!(colour, None, "use a token in part {index}");
        }
    }

    #[test]
    fn addresses_are_filled_in() {
        let css = style_sheet(|name| format!("/x/{name}"));
        assert!(css.contains("url(/x/archivo.woff2)"));
        assert!(css.contains("url(/x/inter.woff2)"));
        assert!(css.contains("The Inter Project Authors"));
        assert!(css.contains("url(/x/button-grain.webp)"));
        assert!(css.contains("url(/x/brushed-metal.webp)"));
        assert!(!css.contains("static:"));
        assert!(!css.contains("icons-core-") && !css.contains("icons-things-"));
    }

    /// Logical properties let a right-to-left language work without new pages.
    #[test]
    fn layout_has_no_fixed_left_or_right() {
        for part in PARTS {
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
