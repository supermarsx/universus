//! Places for ads on the player's pages, and which other sites a page may talk
//! to for them (ADS-002, ADS-005, ADS-008, ADS-011). `client/ads.js` fills
//! them after the page has loaded.
//!
//! The gateway says which places of a page have an ad for this player now. A
//! page without one has no place, no script to load and no word about ads, so
//! paying players notice nothing.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Query};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;

use super::RouteEntry;
use crate::i18n::{page_key, Language, Locale};
use crate::layout::escape;
use crate::{session, AppState};

pub(crate) const ROUTES: &[RouteEntry] = &[];

pub(crate) fn body_for(_title: &str) -> Option<String> {
    None
}

/// Longer than this no page waits to learn whether it has ads.
const PATIENCE: Duration = Duration::from_millis(250);
const MOST_FRAME_HOSTS: usize = 10;

/// The name under which campaigns know a page. No other page asks for ads.
pub(crate) fn ad_page(path: &str) -> Option<&'static str> {
    Some(match page_key(path).as_str() {
        "page.overview" => "overview",
        "page.buildings" => "buildings",
        "page.research" => "research",
        "page.shipyard" => "shipyard",
        "page.leaderboard" => "rankings",
        "page.alliance" => "alliance",
        _ => return None,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    placements: Vec<String>,
    frame_hosts: Vec<String>,
    /// There, if the player has to be asked for a consent.
    question: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Answer {
    data: Found,
}

/// The places of one page, as HTML, and the hosts of their frames.
#[derive(Debug, Default)]
pub(crate) struct PageAds {
    before: String,
    after: String,
    /// Stands beside the contents, not in them.
    pub(crate) sidebar: String,
    pub(crate) frames: FrameHosts,
}

/// Hosts from which this one page may show frames. `security.rs` reads it from
/// the response and opens the content security policy for them.
#[derive(Clone, Debug, Default)]
pub(crate) struct FrameHosts(Vec<String>);

impl FrameHosts {
    /// Takes only exact host names that are not this site or a part of it: a
    /// frame from here would not be a separate origin.
    fn checked(hosts: Vec<String>, own: &str) -> Self {
        let own = own.split(':').next().unwrap_or_default();
        let is_name = |host: &str| {
            host.len() <= 253
                && host.contains('.')
                && host.split('.').all(|label| {
                    !label.is_empty()
                        && label.bytes().all(|byte| {
                            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                        })
                })
        };
        let is_related = |host: &str| {
            host == own || host.ends_with(&format!(".{own}")) || own.ends_with(&format!(".{host}"))
        };
        Self(
            hosts
                .into_iter()
                .filter(|host| is_name(host) && !is_related(host))
                .take(MOST_FRAME_HOSTS)
                .collect(),
        )
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The policy with these hosts added, or `None` if there are none.
    pub(crate) fn policy(&self, policy: &str) -> Option<HeaderValue> {
        if self.0.is_empty() {
            return None;
        }
        let hosts: String = self
            .0
            .iter()
            .map(|host| format!(" https://{host}"))
            .collect();
        // `ads.js` asks whether the host answers before it adds the frame.
        let policy = policy.replace("connect-src 'self'", &format!("connect-src 'self'{hosts}"));
        HeaderValue::from_str(&format!("{policy}; frame-src{hosts}")).ok()
    }
}

impl PageAds {
    /// Asks the gateway. Any failure means no ads and nothing else.
    pub(crate) async fn find(
        state: &AppState,
        headers: &HeaderMap,
        path: &str,
        locale: &Locale,
    ) -> Self {
        let (Some(page), Some(token)) = (ad_page(path), session::bearer_value(headers)) else {
            return Self::default();
        };
        let answer = state
            .http_client
            .get(format!("{}/api/ads/page", state.api_gateway_url))
            .query(&[("page", page), ("language", locale.tag)])
            .bearer_auth(token)
            .timeout(PATIENCE)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status);
        let found = match answer {
            Ok(answer) => answer.json::<Answer>().await.map(|answer| answer.data),
            Err(error) => Err(error),
        };
        match found {
            Ok(found) => {
                let own = headers
                    .get(axum::http::header::HOST)
                    .and_then(|host| host.to_str().ok())
                    .unwrap_or_default();
                Self::on(page, found, own, locale)
            }
            Err(error) => {
                tracing::debug!(error = %error.without_url(), "a page is shown without ads");
                Self::default()
            }
        }
    }

    fn on(page: &str, found: Found, own_host: &str, locale: &Locale) -> Self {
        let place = |name: &str| {
            if !found.placements.iter().any(|placement| placement == name) {
                return String::new();
            }
            let label = escape(locale.text("ads.label"));
            // Only the sidebar is a landmark: the others are inside the page.
            let (tag, role) = if name == "sidebar" {
                ("aside", "")
            } else {
                ("div", r#" role="group""#)
            };
            format!(
                r#"<{tag} class="ad-slot ad-{name}"{role} aria-label="{label}" data-ad-slot="{name}" data-ad-page="{page}" data-ad-language="{language}"><p class="ad-label"><span>{label}</span><button type="button" class="link-button" data-ad-choices>{choices}</button></p><div class="ad-box" data-ad-box></div></{tag}>"#,
                language = escape(locale.tag),
                choices = escape(locale.text("ads.choices")),
            )
        };
        let question = if found.question.is_some() {
            format!(
                r#"<section class="panel ad-question" aria-labelledby="ad-question-title"><h2 id="ad-question-title">{}</h2><div data-ad-consent></div></section>"#,
                escape(locale.text("ads.question"))
            )
        } else {
            String::new()
        };
        Self {
            before: place("rankings"),
            after: [place("overview"), place("footer"), question].concat(),
            sidebar: place("sidebar"),
            frames: FrameHosts::checked(found.frame_hosts, own_host),
        }
    }

    /// The contents of the page with the places that belong into them.
    pub(crate) fn around(&self, body: &str) -> String {
        [&self.before, body, &self.after].concat()
    }
}

#[derive(Deserialize)]
pub(crate) struct Wanted {
    #[serde(default)]
    path: String,
}

/// The places of a page that is shown without a new document (UIX-017).
/// `framed`: it needs a content policy of its own, so a document.
pub(crate) async fn places_of_a_page(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    Query(wanted): Query<Wanted>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let ads = PageAds::find(&state, &headers, &wanted.path, locale).await;
    let places = serde_json::json!({
        "before": ads.before,
        "after": ads.after,
        "sidebar": ads.sidebar,
        "framed": !ads.frames.is_empty(),
    });
    ([(CACHE_CONTROL, "no-store")], Json(places))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::CONTENT_POLICY;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::header::CONTENT_SECURITY_POLICY;
    use axum::http::Request;
    use axum::routing::get;
    use axum::Router;
    use serde_json::json;
    use tower::ServiceExt;

    /// The policy and the HTML of a page while the gateway gives this answer.
    async fn page(path: &str, answer: serde_json::Value, wait: u64) -> (String, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", listener.local_addr().unwrap());
        let gateway = Router::new().route(
            "/api/ads/page",
            get(move || async move {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                axum::Json(json!({ "success": true, "data": answer }))
            }),
        );
        let server = tokio::spawn(
            axum::Server::from_tcp(listener)
                .unwrap()
                .serve(gateway.into_make_service()),
        );
        let response = crate::build_router_with_state(state)
            .oneshot(
                Request::get(path)
                    .header("Host", "play.example.com")
                    .header("Authorization", format!("Bearer {}", user_token()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        server.abort();
        let policy = response.headers()[CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .to_string();
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (policy, String::from_utf8(body.to_vec()).unwrap())
    }

    fn everything() -> serde_json::Value {
        json!({
            "placements": ["sidebar", "footer", "overview"],
            "frameHosts": ["ads.example.test"],
            "question": null,
        })
    }

    #[tokio::test]
    async fn the_policy_opens_for_the_hosts_of_this_page_only() {
        let (policy, html) = page("/overview", everything(), 0).await;
        assert!(policy.contains("connect-src 'self' https://ads.example.test;"));
        assert!(policy.ends_with("; frame-src https://ads.example.test"));
        assert!(policy.contains("script-src 'self';") && policy.contains("img-src 'self';"));
        assert_eq!(html.matches("data-ad-slot=").count(), 3);
        assert!(html.contains(r#"<aside class="ad-slot ad-sidebar""#));

        for (path, answer) in [
            // Never asked for there.
            ("/fleet", everything()),
            ("/galaxy", everything()),
            ("/account/privacy", everything()),
            ("/shop", everything()),
            ("/messages", everything()),
            ("/login", everything()),
            // Nothing to show.
            (
                "/overview",
                json!({ "placements": [], "frameHosts": [], "question": null }),
            ),
        ] {
            let (policy, html) = page(path, answer, 0).await;
            assert_eq!(policy, CONTENT_POLICY, "{path}");
            assert!(!html.contains("data-ad-"), "{path}");
        }
    }

    #[tokio::test]
    async fn a_slow_or_broken_gateway_leaves_a_page_without_ads() {
        let started = std::time::Instant::now();
        let (policy, html) = page("/overview", everything(), 5_000).await;
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(policy, CONTENT_POLICY);
        assert!(!html.contains("data-ad-"));
        let (policy, html) = page("/overview", json!("nonsense"), 0).await;
        assert_eq!(policy, CONTENT_POLICY);
        assert!(html.contains("data-view") && !html.contains("data-ad-"));
    }

    /// With one more word a creative could read the site or leave with the page.
    #[test]
    fn frames_get_no_rights_on_this_site() {
        let script = include_str!("../client/ads.js");
        assert!(script
            .contains("'sandbox', 'allow-scripts allow-popups allow-popups-to-escape-sandbox')"));
        assert_eq!(script.matches("createElement('iframe')").count(), 1);
    }

    #[test]
    fn hosts_cannot_change_the_policy_or_be_this_site() {
        let hosts = [
            "ads.example.test",
            "play.example.com",
            "ads.play.example.com",
            "example.com",
            "*",
            "*.example.test",
            "a.test; script-src *",
            "a.test https://b.test",
            "localhost",
            "",
        ];
        let checked =
            FrameHosts::checked(hosts.map(str::to_string).to_vec(), "play.example.com:8443");
        assert_eq!(checked.0, ["ads.example.test"]);
        assert!(FrameHosts::default().policy(CONTENT_POLICY).is_none());
    }
}
