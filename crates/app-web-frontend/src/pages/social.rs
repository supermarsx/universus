//! Alliance, message, chat, market, ranking and notification pages.

use super::{AccessLevel, RouteEntry};

pub(crate) const ROUTES: &[RouteEntry] = &[
    RouteEntry {
        path: "/leaderboard",
        title: "Leaderboard",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 70,
    },
    RouteEntry {
        path: "/leaderboard.html",
        title: "Leaderboard",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 70,
    },
    RouteEntry {
        path: "/messages",
        title: "Messages",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 80,
    },
    RouteEntry {
        path: "/messages.html",
        title: "Messages",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 80,
    },
    RouteEntry {
        path: "/notifications",
        title: "Notifications",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 100,
    },
    RouteEntry {
        path: "/notifications.html",
        title: "Notifications",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 100,
    },
    RouteEntry {
        path: "/chat",
        title: "Chat",
        access: AccessLevel::Authenticated,
        nav_section: Some("social"),
        nav_order: 120,
    },
    RouteEntry {
        path: "/chat.html",
        title: "Chat",
        access: AccessLevel::Authenticated,
        nav_section: Some("social"),
        nav_order: 120,
    },
    RouteEntry {
        path: "/marketplace",
        title: "Marketplace",
        access: AccessLevel::Authenticated,
        nav_section: Some("social"),
        nav_order: 130,
    },
    RouteEntry {
        path: "/achievements",
        title: "Achievements",
        access: AccessLevel::Authenticated,
        nav_section: Some("social"),
        nav_order: 140,
    },
    RouteEntry {
        path: "/players",
        title: "Player Profile",
        access: AccessLevel::Authenticated,
        nav_section: Some("social"),
        nav_order: 150,
    },
    RouteEntry {
        path: "/alliance",
        title: "Alliance Dashboard",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 200,
    },
    RouteEntry {
        path: "/alliance/dashboard",
        title: "Alliance Dashboard",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 210,
    },
    RouteEntry {
        path: "/alliance/treasury",
        title: "Alliance Treasury",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 212,
    },
    RouteEntry {
        path: "/alliance/depot",
        title: "Alliance Depot",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 214,
    },
    RouteEntry {
        path: "/alliance/wars",
        title: "Alliance Wars",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 220,
    },
    RouteEntry {
        path: "/alliance/diplomacy",
        title: "Alliance Diplomacy",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 230,
    },
    RouteEntry {
        path: "/alliance/manage",
        title: "Alliance Management",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 240,
    },
    RouteEntry {
        path: "/alliance/find",
        title: "Find Alliances",
        access: AccessLevel::Authenticated,
        nav_section: Some("alliance"),
        nav_order: 250,
    },
];

/// The scripts in `client/social` fill these pages. `data-view` names the view.
pub(crate) fn body_for(title: &str) -> Option<String> {
    let view = match title {
        "Leaderboard" => "leaderboard",
        "Messages" => "messages",
        "Notifications" => "notifications",
        "Chat" => "chat",
        "Marketplace" => "marketplace",
        "Achievements" => "achievements",
        "Player Profile" => "player",
        "Alliance Dashboard" => "alliance",
        "Alliance Treasury" => "alliance-treasury",
        "Alliance Depot" => "alliance-depot",
        "Alliance Wars" => "alliance-wars",
        "Alliance Diplomacy" => "alliance-diplomacy",
        "Alliance Management" => "alliance-manage",
        "Find Alliances" => "alliance-find",
        _ => return None,
    };
    Some(super::view(view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::CLIENT_JS;

    /// A page without a view of its own would stay at its loading sign.
    #[test]
    fn every_page_has_a_registered_view() {
        for entry in ROUTES {
            let body = body_for(entry.title).unwrap_or_else(|| panic!("{} is empty", entry.path));
            let view = body.split('"').nth(1).unwrap();
            assert!(
                CLIENT_JS.contains(&format!("registerView('{view}'")),
                "{view} has no loader"
            );
        }
    }

    #[test]
    fn the_scripts_call_the_routes_of_the_gateway() {
        for endpoint in [
            "/api/leaderboard/",
            "/api/messages/send",
            "/api/notifications/read-all",
            "/api/alliance/diplomacy",
            "/api/alliance/treasury",
            "/api/chat/channels",
            "/api/marketplace/listings/quote",
            "/api/player-blocks",
            "/api/depot/",
        ] {
            assert!(CLIENT_JS.contains(endpoint), "{endpoint} is not used");
        }
    }
}
