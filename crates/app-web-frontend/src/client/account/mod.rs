//! Script parts of the account pages.

pub(super) const VIEWS: &str = concat!(
    include_str!("privacy.js"),
    include_str!("profile.js"),
    include_str!("sign_in.js"),
    include_str!("email.js"),
    include_str!("assistant.js"),
);
