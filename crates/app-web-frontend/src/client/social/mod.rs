//! Script parts of the social pages.

pub(super) const STANDINGS_AND_MESSAGES: &str = concat!(
    include_str!("shared.js"),
    include_str!("community.js"),
    include_str!("leaderboard.js"),
    include_str!("badge_art.js"),
    include_str!("review.js"),
    include_str!("relationships.js"),
    include_str!("players.js"),
    include_str!("season_worlds.js"),
    include_str!("lobby.js"),
    include_str!("prizes.js"),
    include_str!("messages.js"),
    include_str!("mentions.js"),
    include_str!("chat_history.js"),
    include_str!("chat_trade.js"),
    include_str!("chat_actions.js"),
    include_str!("chat.js"),
    include_str!("market.js"),
);

pub(super) const NOTIFICATIONS_AND_ALLIANCE: &str = concat!(
    include_str!("browser_alerts.js"),
    include_str!("notifications.js"),
    include_str!("announcements.js"),
    include_str!("support.js"),
    include_str!("alliance.js"),
    include_str!("diplomacy.js"),
    include_str!("manage.js"),
    include_str!("depot.js"),
);
