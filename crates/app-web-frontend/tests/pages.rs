//! Every page: status, title, language, landmarks, and who may open it.

use std::collections::BTreeSet;
use std::net::TcpListener;

use app_web_frontend::{build_router_with_state, AppState, NavigationItem};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use platform_auth::AuthConfig;
use tower::ServiceExt;

/// Address and shown title.
const PUBLIC: [(&str, &str); 17] = [
    ("/help", "Help"),
    ("/help/battles", "Battles"),
    ("/", "Space strategy in your browser"),
    ("/index.html", "Space strategy in your browser"),
    ("/login", "Log in"),
    ("/register", "Create your account"),
    ("/forgot-password", "Forgot your password?"),
    ("/reset-password", "Choose a new password"),
    ("/verify-email", "Confirm your email address"),
    ("/confirm-email", "Confirm your new address"),
    ("/undo-email", "Undo the address change"),
    ("/appeal", "Appeal against a ban"),
    ("/terms", "Terms of use"),
    ("/returns", "Returns and refunds"),
    ("/privacy-policy", "Privacy policy"),
    ("/impressum", "Legal notice"),
    ("/status", "Status of the game"),
];

const SIGNED_IN: [(&str, &str); 55] = [
    ("/lobby", "Lobby"),
    ("/overview", "Overview"),
    ("/overview.html", "Overview"),
    ("/buildings", "Buildings"),
    ("/buildings.html", "Buildings"),
    ("/research", "Research"),
    ("/research.html", "Research"),
    ("/shipyard", "Shipyard"),
    ("/shipyard.html", "Shipyard"),
    ("/defences", "Defenses"),
    ("/fleet", "Fleet"),
    ("/fleet.html", "Fleet"),
    ("/galaxy", "Galaxy"),
    ("/galaxy.html", "Galaxy"),
    ("/moons", "Moons"),
    ("/missiles", "Missiles"),
    ("/reports", "Reports"),
    ("/vacation", "Vacation"),
    ("/simulator", "Simulator"),
    ("/leaderboard", "Leaderboard"),
    ("/leaderboard.html", "Leaderboard"),
    ("/messages", "Messages"),
    ("/messages.html", "Messages"),
    ("/notifications", "Notifications"),
    ("/notifications.html", "Notifications"),
    ("/chat", "Chat"),
    ("/chat.html", "Chat"),
    ("/marketplace", "Marketplace"),
    ("/achievements", "Achievements"),
    ("/players", "Player profile"),
    ("/shop", "Shop"),
    ("/shop.html", "Shop"),
    ("/matrix-shop", "Matrix shop"),
    ("/matrix-shop.html", "Matrix shop"),
    ("/alliance", "Alliance"),
    ("/alliance/dashboard", "Alliance"),
    ("/alliance/treasury", "Treasury"),
    ("/alliance/depot", "Alliance depot"),
    ("/alliance/find", "Find alliances"),
    ("/alliance/wars", "Wars"),
    ("/alliance/diplomacy", "Diplomacy"),
    ("/alliance/manage", "Manage alliance"),
    ("/account/settings", "Settings"),
    ("/account/security", "Security"),
    ("/account/2fa", "Two-step login"),
    ("/account/email", "Email address"),
    ("/account/password", "Password"),
    ("/account/privacy", "Privacy and data"),
    ("/support", "Support"),
    ("/funding", "Server funding"),
    ("/announcements", "Announcements"),
    ("/account/notifications", "Notifications"),
    ("/account/appearance", "Appearance"),
    ("/account/phone", "Phone number"),
    ("/account/assistants", "Assistants and apps"),
];

const ADMIN: [&str; 12] = [
    "/admin",
    "/admin.html",
    "/admin/dashboard",
    "/admin/users",
    "/admin/monitoring",
    "/admin/settings",
    "/admin/events",
    "/admin/analytics",
    "/admin/audit",
    "/admin/sms-service",
    "/admin/bots",
    "/admin/bots.html",
];

fn config() -> AuthConfig {
    AuthConfig {
        jwt_secret: "page-test-secret".to_string(),
        ..AuthConfig::default()
    }
}

/// The site with a gateway that knows nothing. Without any, each signed-in page
/// waits a second for its first answers.
fn site() -> Router {
    let gateway = TcpListener::bind("127.0.0.1:0").unwrap();
    gateway.set_nonblocking(true).unwrap();
    let mut state = AppState::new(config());
    state.api_gateway_url = format!("http://{}", gateway.local_addr().unwrap());
    tokio::spawn(
        axum::Server::from_tcp(gateway)
            .unwrap()
            .serve(Router::new().into_make_service()),
    );
    build_router_with_state(state)
}

struct Answer {
    status: StatusCode,
    location: Option<String>,
    html: String,
}

async fn open(site: &Router, path: &str, role: Option<&str>, language: &str) -> Answer {
    let mut request = Request::get(path).header(header::ACCEPT_LANGUAGE, language);
    if let Some(role) = role {
        let token = platform_auth::generate_token(&config(), "1", "Vale", role, None).unwrap();
        request = request.header(header::COOKIE, format!("universus_token={token}"));
    }
    let response = site
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_string());
    let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
    Answer {
        status,
        location,
        html: String::from_utf8(body.to_vec()).unwrap(),
    }
}

/// Values of an attribute, in order.
fn values<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    html.split(&format!(" {name}=\""))
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .collect()
}

fn check_document(path: &str, title: &str, language: &str, html: &str) {
    assert!(
        html.contains(&format!("<html lang=\"{language}\" dir=\"ltr\">")),
        "{path}: language"
    );
    assert!(
        html.contains(&format!("<title>{title} - Universus</title>")),
        "{path}: title"
    );
    for (part, count) in [
        ("<main", 1),
        ("<h1", 1),
        ("<header", 1),
        ("<footer", 1),
        ("class=\"skip-link\" href=\"#content\"", 1),
    ] {
        assert_eq!(html.matches(part).count(), count, "{path}: {part}");
    }
    assert!(html.contains("<nav"), "{path}: navigation");
    for nav in html.split("<nav").skip(1) {
        let tag = nav.split('>').next().unwrap();
        assert!(tag.contains("aria-label=\""), "{path}: <nav{tag}>");
    }
    assert!(!html.contains("{{"), "{path}: text not filled in");
    assert!(!html.contains("contract-gap"), "{path}: no contents");

    let ids = values(html, "id");
    let unique: BTreeSet<_> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len(), "{path}: an id appears twice");
    assert!(
        unique.contains("content"),
        "{path}: target of the skip link"
    );
    for attribute in [
        "for",
        "aria-controls",
        "aria-describedby",
        "aria-labelledby",
    ] {
        for id in values(html, attribute)
            .into_iter()
            .flat_map(str::split_whitespace)
        {
            assert!(unique.contains(id), "{path}: {attribute}={id}");
        }
    }
}

#[tokio::test]
async fn public_pages_open_for_everyone_and_entry_pages_resume_play() {
    let site = site();
    for (path, title) in PUBLIC {
        for role in [None, Some("player")] {
            let answer = open(&site, path, role, "en-US").await;
            if role.is_some() && matches!(path, "/" | "/index.html" | "/login" | "/register") {
                assert_eq!(answer.status, StatusCode::SEE_OTHER, "{path}");
                assert_eq!(answer.location.as_deref(), Some("/overview"), "{path}");
                continue;
            }
            assert_eq!(answer.status, StatusCode::OK, "{path}");
            check_document(path, title, "en-US", &answer.html);
        }
    }
}

#[tokio::test]
async fn player_aliases_keep_the_same_document_and_access_checks() {
    let site = site();
    for (alias, path) in [
        ("/galaxy/1/2/3", "/galaxy"),
        ("/player/83", "/players"),
        ("/alliance/83", "/alliance"),
        ("/alliance/manage/members", "/alliance/manage"),
        ("/research/tree/laser_technology", "/research"),
        ("/research/tree", "/research"),
        ("/shop/buy", "/shop"),
        ("/moons/3/gate?planet=12", "/moons"),
        ("/reports/spy/43", "/reports"),
    ] {
        let answer = open(&site, alias, Some("player"), "en-US").await;
        assert_eq!(answer.status, StatusCode::OK, "{alias}");
        assert!(
            answer.html.contains(&format!("data-route=\"{path}\"")),
            "{alias}"
        );
        let guest = open(&site, alias, None, "en-US").await;
        assert_eq!(guest.status, StatusCode::SEE_OTHER, "{alias}");
        assert!(guest.location.unwrap().starts_with("/login?next="));
    }
    // Encoded separators are rejected before the route lookup.
    assert_eq!(
        open(&site, "/research/tree/a%2Fb", Some("player"), "en-US")
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    for alias in ["/galaxy/0/1/2", "/shop/unknown", "/player/text"] {
        assert_eq!(
            open(&site, alias, Some("player"), "en-US").await.status,
            StatusCode::NOT_FOUND,
            "{alias}"
        );
    }
}

#[tokio::test]
async fn game_pages_open_after_signing_in() {
    let site = site();
    for (path, title) in SIGNED_IN {
        let answer = open(&site, path, Some("player"), "en-US").await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        check_document(path, title, "en-US", &answer.html);
        assert!(answer.html.contains(&format!(">{title}</h1>")), "{path}");
        assert!(answer.html.contains("aria-current=\"page\""), "{path}");
        assert!(answer.html.contains("Vale"), "{path}");
    }
}

#[tokio::test]
async fn player_sidebar_has_a_visible_lobby_link() {
    let site = site();
    for path in ["/overview", "/lobby"] {
        let answer = open(&site, path, Some("player"), "en-US").await;
        let rail = answer
            .html
            .split_once(r#"<nav class="rail""#)
            .unwrap()
            .1
            .split_once("</nav>")
            .unwrap()
            .0;
        let expected = if path == "/lobby" {
            r#"<li><a href="/lobby" class="nav-link active" aria-current="page">"#
        } else {
            r#"<li><a href="/lobby" class="nav-link">"#
        };
        assert!(rail.contains(expected), "{path}");
        assert!(rail.contains("<span>Lobby</span></a></li>"));
        assert_eq!(rail.matches(r#"href="/lobby""#).count(), 1);
    }
}

#[tokio::test]
async fn game_pages_lead_signed_out_people_to_the_login_and_back() {
    let site = site();
    for (path, _) in SIGNED_IN {
        let answer = open(&site, path, None, "en-US").await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{path}");
        let location = answer.location.unwrap();
        assert_eq!(
            location,
            format!("/login?next={}", path.replace('/', "%2F"))
        );
        let login = open(&site, &location, None, "en-US").await;
        assert_eq!(login.status, StatusCode::OK);
        assert!(login.html.contains(&format!("data-next=\"{path}\"")));
    }
}

#[tokio::test]
async fn every_page_follows_the_language_of_the_browser() {
    let site = site();
    for language in ["pt-PT", "es-ES", "fr-FR", "de-DE", "it-IT"] {
        for (path, role) in PUBLIC
            .iter()
            .map(|(path, _)| (path, None))
            .chain(SIGNED_IN.iter().map(|(path, _)| (path, Some("player"))))
        {
            let html = open(&site, path, role, language).await.html;
            assert!(
                html.contains(&format!("<html lang=\"{language}\"")),
                "{path}"
            );
            assert!(
                html.contains(&format!("/static/text-{language}.")),
                "{path}"
            );
        }
    }
}

/// Catches a page that is missing from the lists above.
#[tokio::test]
async fn the_navigation_lists_known_pages() {
    let answer = open(&site(), "/api/nav", Some("player"), "en-US").await;
    let items: Vec<NavigationItem> = serde_json::from_str(&answer.html).unwrap();
    assert!(items.len() > 20);
    for item in items {
        assert!(
            SIGNED_IN.contains(&(item.path.as_str(), item.title.as_str())),
            "{} is not tested here",
            item.path
        );
    }
}

#[tokio::test]
async fn unknown_pages_are_404_with_the_site_around_them() {
    let answer = open(&site(), "/nowhere", None, "de").await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(answer.html.contains("<html lang=\"de-DE\""));
    for part in ["<header", "<main", "<h1", "<footer"] {
        assert_eq!(answer.html.matches(part).count(), 1, "{part}");
    }
}

/// The admin site is at a secret address or nowhere: `tests/admin-security`.
#[tokio::test]
async fn admin_probes_are_throttled_and_other_old_addresses_are_unknown() {
    let site = site();
    // The time of the answer is all that may differ.
    let without_time = |mut html: String| {
        for (before, after) in [
            (r#"name="server-time" content=""#, "\""),
            ("<time data-server-clock>", "</time>"),
        ] {
            let from = html.find(before).expect("a time") + before.len();
            let to = from + html[from..].find(after).unwrap();
            html.replace_range(from..to, "");
        }
        html
    };
    let unknown = without_time(open(&site, "/nowhere", None, "en-US").await.html);
    for path in ADMIN {
        if path == "/admin" || path.starts_with("/admin/") {
            for role in [None, Some("player"), Some("admin"), Some("superadmin")] {
                let answer = open(&site, path, role, "en-US").await;
                assert_eq!(
                    answer.status,
                    StatusCode::TOO_MANY_REQUESTS,
                    "{path} {role:?}"
                );
            }
            continue;
        }
        for role in [None, Some("player"), Some("admin"), Some("superadmin")] {
            let answer = open(&site, path, role, "en-US").await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path} {role:?}");
        }
        let answer = open(&site, path, None, "en-US").await;
        assert_eq!(
            without_time(answer.html.replace(path, "/nowhere")),
            unknown,
            "{path}"
        );
    }
}
