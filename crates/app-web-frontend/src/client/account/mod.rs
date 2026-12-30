//! Script parts of the account pages.

/// What a page without a session needs.
pub(super) const PUBLIC: &str = concat!(include_str!("fields.js"), include_str!("appeal.js"));

pub(super) const VIEWS: &str = concat!(
    include_str!("fields.js"),
    include_str!("search.js"),
    include_str!("device.js"),
    include_str!("sign_in.js"),
    include_str!("two_step.js"),
    include_str!("contact.js"),
    include_str!("sidebar.js"),
    include_str!("keyboard.js"),
    include_str!("profile.js"),
    include_str!("look.js"),
    include_str!("tokens.js"),
    include_str!("privacy.js"),
    include_str!("appeal.js"),
    include_str!("assistant.js"),
);
