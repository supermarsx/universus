//! Alliance, message, chat, ranking and notification pages.

use super::errors::contract_gap;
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
];

pub(crate) fn body_for(title: &str) -> Option<String> {
    let body = match title {
        "Leaderboard" => r#"<section data-view="leaderboard"><div id="leaderboard-tabs" class="tabs" role="tablist" aria-label="Leaderboard scope"><button class="tab active" data-scope="players" role="tab" aria-selected="true">Commanders</button><button class="tab" data-scope="alliances" role="tab" aria-selected="false">Alliances</button></div><div id="leaderboard-table" class="panel"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>Loading standings…</div></div></section>"#.to_string(),
        "Messages" => r#"<section data-view="messages" class="messages-layout"><div class="panel"><div id="message-folders" class="panel-heading"><div><span class="eyebrow">Secure channel</span><h2>Inbox</h2></div></div><div id="message-list"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>Receiving messages…</div></div></div><div class="panel"><div id="message-detail" class="empty-state compact">Select a message to read its contents.</div><hr><h2>Compose</h2><form id="compose-form" class="stacked-form"><label>Recipient<input name="to" required></label><label>Subject<input name="subject" required></label><label>Message<textarea name="body" rows="5" required></textarea></label><button type="submit">Queue message</button><p class="form-feedback" role="status" aria-live="polite"></p></form></div></section>"#.to_string(),
        "Notifications" => r#"<section data-view="notifications"><div class="panel-heading"><div><span class="eyebrow">Command alerts</span><h2>Notification center</h2></div><button type="button" id="mark-all-read" class="secondary">Mark all read</button></div><p id="notification-feedback" role="status"></p><div id="notification-list"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>Checking alerts…</div></div></section>"#.to_string(),
        "Alliance Dashboard" | "Alliance Wars" | "Alliance Diplomacy" => r#"<div id="alliance-info" data-view="alliance"><div id="alliance-members" class="loading-state"><span class="spinner" aria-hidden="true"></span>Opening alliance command net…</div><div id="war-list" class="sr-only">War status is represented by diplomatic relations.</div><div id="diplomacy-status" class="sr-only">Diplomacy pending</div></div>"#.to_string(),
        "Alliance Management" => contract_gap("Alliance administration", "The gateway currently publishes alliance, roster, and diplomacy reads but no membership, role, or diplomacy mutation contract.", "/alliance/dashboard", "Return to alliance dashboard"),
        "Chat" => contract_gap("Realtime chat", "Chat rooms and message delivery are owned by the realtime gateway and are not yet exposed through the web frontend bridge.", "/messages", "Open asynchronous messages"),
        _ => return None,
    };
    Some(body)
}

#[cfg(test)]
mod tests {
    use crate::client::CLIENT_JS;
    use crate::pages::page_body_for;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn alliance_dashboard_page() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/alliance/dashboard")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("alliance-info"));
        assert!(html.contains("alliance-members"));
    }

    #[test]
    fn social_views_are_progressive_and_contract_wired() {
        for (title, view) in [
            ("Leaderboard", "leaderboard"),
            ("Messages", "messages"),
            ("Notifications", "notifications"),
            ("Alliance Dashboard", "alliance"),
        ] {
            let body = page_body_for(title);
            assert!(
                body.contains(&format!("data-view=\"{view}\"")),
                "{title} must declare its progressive view"
            );
            assert!(!body.contains("Content for"));
        }

        for endpoint in [
            "/api/leaderboard/",
            "/api/messages/send",
            "/api/notifications/read-all",
            "/api/alliance/diplomacy",
        ] {
            assert!(
                CLIENT_JS.contains(endpoint),
                "missing UI contract {endpoint}"
            );
        }
    }
}
