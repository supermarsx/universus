//! Quick pages (UIX-017, UIX-018).
//!
//! A signed-in page changes without a new document: `client/visits.js` puts the
//! contents of the next one in place of the last. [`script`] gives it all pages
//! of a language, which are the same for everybody. A whole document brings the
//! first answers of the API with it, so that it needs no second round to the
//! server before it shows something.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use axum::body::Body;
use axum::http::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;

use crate::i18n::Locale;
use crate::layout::escape;
use crate::pages::{self, page_body_for, AccessLevel, RouteEntry};
use crate::proxy::traced;
use crate::{look, nav, session, AppState};

/// No page waits longer for its first answers; its head and body are sent before.
/// The browser asks a second time for what is missing, so giving up early makes
/// a slow server slower.
const PATIENCE: Duration = Duration::from_millis(1000);
/// A longer answer would hold up the page more than a second question does.
const LONGEST_ANSWER: usize = 256 * 1024;

/// What the bar at the top asks for on every page.
const SHELL: [&str; 2] = ["/api/planets", "/api/notifications/unread-count"];

/// What a page asks for first, for the server and for the browser that reads it
/// ahead. A question that is missing here costs time and nothing else.
/// `tests/speed/budgets.mjs` compares the list with what the pages ask.
fn needs(path: &str) -> &'static [&'static str] {
    match path.trim_end_matches(".html") {
        "/overview" => &[
            "/api/acs/settings",
            "/api/marketplace/classes",
            "/api/planets",
            "/api/planets/{planet}/build-queue",
            "/api/research/queue",
            "/api/shipyard/{planet}/queue",
            "/api/fleet",
            "/api/moons",
            "/api/planets/{planet}/space-dock",
            "/api/account/vacation",
            "/api/fleet/incoming",
            "/api/notifications?limit=100",
        ],
        "/buildings" => &[
            "/api/planets/{planet}/production-settings",
            "/api/planets/{planet}/energy",
            "/api/account/vacation",
            "/api/planets",
            "/api/planets/{planet}/buildings",
            "/api/planets/{planet}/build-queue",
            "/api/research/tech-tree?planetId={planet}",
        ],
        "/research" => &[
            "/api/planets",
            "/api/research",
            "/api/research/queue",
            "/api/research/costs",
            "/api/research/tech-tree?planetId={planet}",
        ],
        "/shipyard" | "/defences" => &[
            "/api/planets",
            "/api/planets/{planet}/scrap",
            "/api/shipyard/{planet}/build-options?locked=true",
            "/api/shipyard/{planet}/queue",
            "/api/research/tech-tree?planetId={planet}",
        ],
        "/fleet" => &[
            "/api/planets",
            "/api/moons",
            "/api/fleet",
            "/api/fleet/past?limit=10",
            "/api/fleet/incoming",
            "/api/notifications?limit=100",
            "/api/acs",
            "/api/acs/settings",
            "/api/galaxy/{galaxy}/{system}",
        ],
        "/galaxy" => &[
            "/api/acs/settings",
            "/api/planets",
            "/api/galaxy",
            "/api/moons",
            "/api/galaxy/{galaxy}/{system}",
        ],
        "/moons" => &[
            "/api/moons",
            "/api/planets",
            "/api/fleet",
            "/api/fleet/incoming",
            "/api/notifications?limit=100",
        ],
        "/missiles" => &[
            "/api/planets",
            "/api/planets/{planet}/buildings",
            "/api/shipyard/{planet}/build-options?locked=true",
            "/api/shipyard/{planet}/queue",
            "/api/missiles",
            "/api/research/tech-tree?planetId={planet}",
            "/api/missiles/reports?limit=5",
        ],
        "/reports" => &[
            "/api/reports/combat?limit=20",
            "/api/reports/combat/shared?limit=20",
            "/api/reports/espionage?limit=20",
            "/api/missiles/reports?limit=20",
        ],
        "/simulator" => &["/api/planets", "/api/research"],
        "/vacation" => &["/api/account/vacation", "/api/fleet"],
        "/leaderboard" => &[
            "/api/leaderboard/players?category=total&page=1",
            "/api/leaderboard/history?board=players",
        ],
        "/messages" => &[
            "/api/messages?box=inbox&limit=30",
            "/api/messages/unread-count",
        ],
        "/notifications" => &[
            "/api/notifications?paged=true&limit=30",
            "/api/notifications/preferences",
        ],
        "/chat" => &["/api/chat/channels", "/api/users/me"],
        "/marketplace" => &[
            "/api/planets",
            "/api/users/me",
            "/api/marketplace/listings?page=1&pageSize=20",
            "/api/marketplace/my-listings",
            "/api/marketplace/auction",
            "/api/marketplace/my-history?limit=20",
        ],
        "/achievements" => &[
            "/api/users/me",
            "/api/achievements/ladders",
            "/api/achievements/hall-of-fame",
        ],
        "/players" => &["/api/users/me"],
        "/alliance" | "/alliance/dashboard" => &[
            "/api/alliance",
            "/api/alliance/members",
            "/api/users/me",
            "/api/acs/settings",
        ],
        "/alliance/treasury" => &["/api/alliance", "/api/alliance/treasury?limit=30"],
        "/alliance/depot" => &["/api/planets", "/api/depot/{planet}", "/api/acs/settings"],
        "/alliance/wars" | "/alliance/diplomacy" => &["/api/alliance", "/api/alliance/diplomacy"],
        "/alliance/manage" => &[
            "/api/alliance",
            "/api/alliance/members",
            "/api/alliance/ranks",
        ],
        "/alliance/find" => &["/api/alliances?search=&page=1"],
        "/shop" => &[
            "/api/shop",
            "/api/shop/gifts",
            "/api/shop/dark-matter",
            "/api/users/me",
        ],
        "/matrix-shop" => &[
            "/api/shop-enhanced/cosmetics",
            "/api/shop-enhanced/my-cosmetics",
            "/api/shop-enhanced/promotions",
            "/api/shop-enhanced/flash-sales",
            "/api/shop-enhanced/matrix/progress",
            "/api/account/resources",
        ],
        "/account/settings" => &["/api/account/profile", "/api/account/household"],
        "/account/notifications" => &["/api/notifications/preferences"],
        "/account/appearance" => &[
            "/api/themes/user/preferences",
            "/api/themes/user/custom-css",
        ],
        // Sign-in, consents and tokens are never read ahead.
        _ => &[],
    }
}

#[derive(Serialize)]
struct Page {
    title: &'static str,
    /// Its name in the code.
    view: &'static str,
    section: &'static str,
    /// Its link in the navigation.
    nav: &'static str,
    /// The link to its chapter of the guide, as HTML.
    help: String,
    /// What its header shows, as in `data-head`.
    head: &'static str,
    body: String,
    /// The player's own CSS applies.
    skin: bool,
    /// Campaigns can have a place here.
    ads: bool,
    needs: &'static [&'static str],
}

/// The player shell carries the operator's backup period even on an in-place visit.
fn changes_in_place(entry: &RouteEntry) -> bool {
    entry.access == AccessLevel::Authenticated && !entry.path.ends_with(".html")
}

/// Every page of the game in one language, as a script. It names no player.
pub(crate) fn script(locale: &'static Locale) -> String {
    let pages: BTreeMap<_, _> = pages::routes()
        .iter()
        .filter(|entry| changes_in_place(entry))
        .map(|entry| {
            let section = entry.nav_section.unwrap_or("general");
            let body = locale.render(&page_body_for(entry.title));
            let page = Page {
                title: locale.page_title(entry.path),
                view: entry.title,
                section,
                nav: nav::current_link(entry.path),
                help: pages::help::link(locale, entry.path),
                head: nav::head_of(entry.path),
                body: look::skin(section, &body),
                skin: look::has_skin(section),
                ads: pages::ads::ad_page(entry.path).is_some(),
                needs: needs(entry.path),
            };
            (entry.path, page)
        })
        .collect();
    let own_off = look::own_off_button(locale, "game", "/overview");
    let json = |value| serde_json::to_string(&value).expect("pages are plain data");
    format!(
        "globalThis.universusPages={};globalThis.universusOwnOff={};\n",
        serde_json::to_string(&pages).expect("pages are plain data"),
        json(own_off),
    )
}

/// Answers by path, as the gateway gave them.
type Answers = BTreeMap<String, String>;

/// Asks the gateway for what a page is about to ask, in the player's name.
pub(crate) fn first_answers(
    state: &AppState,
    headers: &HeaderMap,
    client: Option<IpAddr>,
    page: &str,
    planet: Option<String>,
) -> JoinHandle<Answers> {
    let token = session::bearer_value(headers).map(str::to_string);
    let mut paths = [&SHELL, needs(page)].concat();
    paths.sort_unstable();
    paths.dedup();
    let (state, end) = (state.clone(), Instant::now() + PATIENCE);
    tokio::spawn(async move {
        let mut found = Answers::new();
        let Some(token) = token else {
            return found;
        };
        let (later, now): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| path.contains('{'));
        let mut running = JoinSet::new();
        let ask = |running: &mut JoinSet<_>, path: String| {
            let mut request = state
                .http_client
                .get(format!("{}{path}", state.api_gateway_url))
                .bearer_auth(&token)
                .header(reqwest::header::ACCEPT, "application/json")
                .timeout(PATIENCE);
            if let Some(client) = client {
                request = request.header(platform_auth::FORWARDED_FOR_HEADER, client.to_string());
            }
            let request = traced(request);
            running.spawn(async move { Some((path, answer(request).await?)) });
        };
        for path in now {
            ask(&mut running, path.to_string());
        }
        while let Ok(Some(done)) = tokio::time::timeout_at(end, running.join_next()).await {
            let Ok(Some((path, text))) = done else {
                continue;
            };
            if path == "/api/planets" {
                for path in &later {
                    if let Some(path) = for_colony(path, &text, planet.as_deref()) {
                        ask(&mut running, path);
                    }
                }
            }
            found.insert(path, text);
        }
        found
    })
}

/// Only what the browser would keep too: a whole answer that is no refusal.
async fn answer(request: reqwest::RequestBuilder) -> Option<String> {
    let response = request.send().await.ok()?;
    let is_json = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    if response.status() != reqwest::StatusCode::OK || !is_json {
        return None;
    }
    let text = response.text().await.ok()?;
    let refused = !text.contains(r#""success":true"#);
    (!refused && text.len() <= LONGEST_ANSWER).then_some(text)
}

/// The path for the colony that the page will show: the one in its address, or
/// the first.
fn for_colony(path: &str, planets: &str, wanted: Option<&str>) -> Option<String> {
    let answer: serde_json::Value = serde_json::from_str(planets).ok()?;
    let planets = answer.pointer("/data")?.as_array()?;
    let text = |value: &serde_json::Value| match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let planet = planets
        .iter()
        .find(|planet| Some(text(&planet["id"]).as_str()) == wanted)
        .or(planets.first())?;
    let mut path = path.to_string();
    for (name, field) in [
        ("{planet}", "id"),
        ("{galaxy}", "galaxy"),
        ("{system}", "system"),
    ] {
        let value = text(&planet[field]);
        // It becomes a part of an address.
        if !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        path = path.replace(name, &value);
    }
    Some(path)
}

/// Inert text: nothing in it is read as HTML or run.
fn template(answers: &Answers) -> String {
    if answers.is_empty() {
        return String::new();
    }
    let json = serde_json::to_string(answers).expect("texts are plain data");
    format!(
        r#"<template id="first-answers">{}</template>"#,
        escape(&json)
    )
}

/// Sends the page at once, so that it can be drawn, and the answers after it.
/// Scripts run when both are there.
///
/// It is packed. There is no secret in it that a length could tell to somebody:
/// tokens are in cookies that no page shows, and a page repeats nothing of its
/// address but a known path.
pub(crate) fn document(
    headers: &HeaderMap,
    html: String,
    answers: JoinHandle<Answers>,
) -> Response {
    let (mut sender, body) = Body::channel();
    let packs = app_admin_web::takes_gzip(headers);
    tokio::spawn(async move {
        let mut packer = packs.then(Packer::new);
        let mut pack = |text: &str, last: bool| match &mut packer {
            Some(packer) => packer.add(text, last),
            None => text.as_bytes().to_vec(),
        };
        let (start, end) = html.split_at(html.rfind("</body>").unwrap_or(html.len()));
        // The browser may be gone. Nothing else depends on it.
        if sender.send_data(pack(start, false).into()).await.is_err() {
            return;
        }
        let rest = [&template(&answers.await.unwrap_or_default()), end].concat();
        let _ = sender.send_data(pack(&rest, true).into()).await;
    });
    let mut response = Response::new(axum::body::boxed(body));
    let sent = response.headers_mut();
    sent.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    sent.insert(VARY, HeaderValue::from_static("accept-encoding"));
    if packs {
        sent.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    response
}

struct Packer(Option<flate2::write::GzEncoder<Vec<u8>>>);

impl Packer {
    fn new() -> Self {
        Self(Some(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        )))
    }

    /// What can be sent now. Everything so far can be read from it.
    fn add(&mut self, text: &str, last: bool) -> Vec<u8> {
        use std::io::Write;
        let mut encoder = self.0.take().expect("nothing follows the last part");
        encoder.write_all(text.as_bytes()).expect("into memory");
        if last {
            return encoder.finish().expect("into memory");
        }
        encoder.flush().expect("into memory");
        let ready = std::mem::take(encoder.get_mut());
        self.0 = Some(encoder);
        ready
    }
}

/// Packs an answer of the API for a browser that takes it. Never one about
/// signing in, privacy, tokens or payments: somebody who can see lengths and
/// choose a part of the text could guess what else is in it.
pub(crate) fn pack_answer(
    path: &str,
    asked: &HeaderMap,
    is_json: bool,
    bytes: &[u8],
) -> Option<Vec<u8>> {
    const SENSITIVE: [&str; 7] = [
        "api/auth/",
        "api/privacy/",
        "api/mcp/",
        "api/payments/",
        "api/funding",
        "api/support/",
        "api/account/",
    ];
    let sensitive = SENSITIVE.iter().any(|start| path.starts_with(start));
    if sensitive
        || !is_json
        || bytes.len() < 1024
        || asked.contains_key(AUTHORIZATION)
        || !app_admin_web::takes_gzip(asked)
    {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    Some(Packer::new().add(text, true))
}

/// For answers that are no stream.
pub(crate) fn packed(bytes: Vec<u8>) -> Response {
    let headers = [(CONTENT_ENCODING, "gzip"), (VARY, "accept-encoding")];
    (headers, bytes).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;
    use crate::test_support::*;
    use axum::http::Request;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::json;
    use std::io::Read;
    use tower::ServiceExt;

    fn pages_of(locale: &'static Locale) -> serde_json::Value {
        let script = script(locale);
        let (_, rest) = script.split_once("universusPages=").unwrap();
        let (pages, _) = rest.split_once(";globalThis").unwrap();
        serde_json::from_str(pages).unwrap()
    }

    /// A page that changed in place must be the page that a reload gives.
    #[tokio::test]
    async fn a_page_in_place_is_the_page_of_the_server() {
        let pages = pages_of(i18n::default_locale());
        let pages = pages.as_object().unwrap();
        assert!(pages.len() > 30);
        assert!(pages.contains_key("/account/privacy") && !pages.contains_key("/login"));
        assert!(needs("/account/privacy").is_empty());
        let site = test_router();
        for (path, page) in pages {
            let request = Request::get(path)
                .header("Authorization", format!("Bearer {}", user_token()))
                .body(Body::empty())
                .unwrap();
            let response = site.clone().oneshot(request).await.unwrap();
            let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let html = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(
                html.contains(r#"<main id="main" data-backup-days=""#),
                "{path}"
            );
            let text = |name: &str| page[name].as_str().unwrap();
            for part in [
                format!("<title>{} - Universus</title>", escape(text("title"))),
                format!("<h1>{}</h1>", escape(text("title"))),
                format!(r#"<span id="page-help">{}</span>"#, text("help")),
                format!(r#"<div class="page-head" data-head="{}">"#, text("head")),
                format!(r#"name="route-title" content="{}""#, text("view")),
                format!(r#"name="nav-section" content="{}""#, text("section")),
                format!(
                    r#"href="{}" class="nav-link active" aria-current="page""#,
                    text("nav")
                ),
                text("body").to_string(),
            ] {
                assert!(html.contains(&part), "{path}: {part}");
            }
            assert_eq!(
                page["skin"].as_bool().unwrap(),
                html.contains("/look/game.css"),
                "{path}"
            );
        }
    }

    #[test]
    fn nothing_about_signing_in_or_consents_is_read_ahead() {
        for entry in pages::routes() {
            for path in needs(entry.path) {
                assert!(
                    !["auth", "privacy", "mcp", "payments"]
                        .iter()
                        .any(|area| path.starts_with(&format!("/api/{area}"))),
                    "{path}"
                );
            }
        }
    }

    #[test]
    fn shell_reuses_the_owner_projection_in_the_planet_list() {
        for page in ["/overview", "/buildings", "/research"] {
            let paths = [&SHELL, needs(page)].concat();
            assert!(paths.contains(&"/api/planets"));
            assert!(!paths.iter().any(|path| path.ends_with("/resources")));
        }
    }

    async fn site_with(planets: serde_json::Value) -> Router {
        let gateway = Router::new()
            .route(
                "/api/planets",
                get(|headers: HeaderMap| async move {
                    assert!(headers.contains_key("authorization"));
                    Json(json!({ "success": true, "data": planets }))
                }),
            )
            .route(
                "/api/planets/:id/buildings",
                get(
                    |axum::extract::Path(id): axum::extract::Path<String>| async move {
                        Json(json!({ "success": true, "data": id }))
                    },
                ),
            )
            .route(
                "/api/notifications/unread-count",
                get(|| async { Json(json!({ "success": false, "code": "universe_closed" })) }),
            );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(
            axum::Server::from_tcp(listener)
                .unwrap()
                .serve(gateway.into_make_service()),
        );
        crate::build_router_with_state(state)
    }

    async fn load(site: Router, path: &str, coding: &str) -> (HeaderMap, Vec<u8>) {
        let request = Request::get(path)
            .header("Authorization", format!("Bearer {}", user_token()))
            .header("Accept-Encoding", coding)
            .body(Body::empty())
            .unwrap();
        let response = site.oneshot(request).await.unwrap();
        let headers = response.headers().clone();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (headers, bytes.to_vec())
    }

    #[tokio::test]
    async fn a_document_brings_the_first_answers_as_text() {
        let name = "</template><script>alert(1)</script>";
        let planets = json!([{ "id": 7, "name": name }, { "id": 8, "name": "b" }]);
        let site = site_with(planets).await;
        let (headers, bytes) = load(site.clone(), "/buildings?planet=8", "identity").await;
        assert_eq!(headers["cache-control"], "no-store");
        let html = String::from_utf8(bytes).unwrap();
        assert!(!html.contains(name));
        let (_, rest) = html.split_once(r#"<template id="first-answers">"#).unwrap();
        let (text, end) = rest.split_once("</template>").unwrap();
        assert!(!text.contains('<'));
        assert!(end.trim_end().ends_with("</html>"));
        assert!(text.contains("/api/planets/8/buildings") && !text.contains("/api/planets/7/"));
        // A refusal is for the script, which asks again and says so.
        assert!(!text.contains("universe_closed"));

        let (headers, bytes) = load(site, "/buildings?planet=8", "gzip").await;
        assert_eq!(headers["content-encoding"], "gzip");
        let mut plain = String::new();
        flate2::read::GzDecoder::new(&bytes[..])
            .read_to_string(&mut plain)
            .unwrap();
        assert!(
            plain.contains("/api/planets/8/buildings") && plain.trim_end().ends_with("</html>")
        );
    }

    #[test]
    fn a_colony_cannot_change_the_address() {
        let planets = json!({ "data": [{ "id": "7/../../x", "galaxy": 1, "system": 2 }] });
        assert_eq!(for_colony("/a/{planet}", &planets.to_string(), None), None);
        let planets = json!({ "data": [{ "id": 7, "galaxy": 1, "system": 2 }] }).to_string();
        assert_eq!(
            for_colony("/a/{galaxy}/{system}/{planet}", &planets, Some("9")).as_deref(),
            Some("/a/1/2/7")
        );
        assert_eq!(for_colony("/a/{planet}", r#"{"data":[]}"#, None), None);
    }

    #[test]
    fn sensitive_answers_are_never_packed() {
        let mut asked = HeaderMap::new();
        asked.insert("accept-encoding", HeaderValue::from_static("gzip, br"));
        let long = vec![b'a'; 5000];
        assert!(
            pack_answer("api/planets", &asked, true, &long)
                .unwrap()
                .len()
                < 200
        );
        for path in [
            "api/auth/login",
            "api/privacy/requests",
            "api/mcp/tokens",
            "api/payments/orders",
            "api/support/cases",
            "api/account/profile",
        ] {
            assert!(pack_answer(path, &asked, true, &long).is_none(), "{path}");
        }
        assert!(pack_answer("api/planets", &asked, false, &long).is_none());
        assert!(pack_answer("api/planets", &asked, true, b"short").is_none());
        assert!(pack_answer("api/planets", &HeaderMap::new(), true, &long).is_none());
    }
}
