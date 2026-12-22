//! Script parts of the social pages.

pub(super) const STANDINGS_AND_MESSAGES: &str =
    concat!(include_str!("leaderboard.js"), include_str!("messages.js"),);

pub(super) const NOTIFICATIONS_AND_ALLIANCE: &str = concat!(
    include_str!("notifications.js"),
    include_str!("alliance.js"),
);
