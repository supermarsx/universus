//! The style sheet: the design system of the player site, and what only the
//! admin site needs in `styles/admin.css`.

/// Page background, also used by the browser's own bars.
pub(crate) const BACKGROUND: &str = "#08080f";

/// `url(static:name)` names a file beside the style sheet.
pub(crate) fn style_sheet() -> String {
    [
        include_str!("../../app-web-frontend/src/styles/tokens.css"),
        include_str!("../../app-web-frontend/src/styles/base.css"),
        include_str!("../../app-web-frontend/src/styles/shell.css"),
        include_str!("../../app-web-frontend/src/styles/components.css"),
        include_str!("../../app-web-frontend/src/styles/tooltip.css"),
        game_guide::site::STYLE,
        include_str!("../../app-web-frontend/static/icons/icons.css"),
        include_str!("styles/admin.css"),
    ]
    .concat()
    .replace("static:", "")
}
