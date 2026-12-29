//! The style sheet: the design system of the player site, and what only the
//! admin site needs in `styles/admin.css`.

/// Page background, also used by the browser's own bars.
pub(crate) const BACKGROUND: &str = "#0b0e1c";

/// `url(static:name)` names a file beside the style sheet.
pub(crate) fn style_sheet() -> String {
    [
        "/*! ",
        include_str!("../../app-web-frontend/static/fonts/OFL.txt"),
        include_str!("../../app-web-frontend/static/fonts/inter-OFL.txt"),
        " */",
        include_str!("../../app-web-frontend/src/styles/tokens.css"),
        include_str!("../../app-web-frontend/src/styles/base.css"),
        include_str!("../../app-web-frontend/src/styles/shell.css"),
        include_str!("../../app-web-frontend/src/styles/components.css"),
        include_str!("../../app-web-frontend/src/styles/tooltip.css"),
        game_guide::site::STYLE,
        include_str!("../../app-web-frontend/src/styles/resource_pictures.css"),
        include_str!("../../app-web-frontend/src/styles/shop_art.css"),
        include_str!("styles/admin.css"),
        include_str!("styles/staff_chat.css"),
        include_str!("styles/players.css"),
    ]
    .concat()
    .replace("static:", "")
}

#[cfg(test)]
mod tests {
    #[test]
    fn admin_keeps_the_shared_outline_icons() {
        let css = super::style_sheet();
        assert!(!css.contains("icons-core-") && !css.contains("icons-things-"));
        let base = "/test";
        assert!(crate::layout::icon(base, "account").contains("/test/assets/icons.svg#account"));
    }
}
