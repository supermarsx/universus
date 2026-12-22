//! Where an AI assistant or another MCP client asks a player for access. The
//! API gateway checks what it asks for; `client/account/assistant.js` shows it.
//!
//! The client sends the browser to [`AUTHORIZE`] with its request in the
//! address. That goes into a cookie for a few minutes, so that signing in
//! first, or confirming who one is, does not lose it. It holds no secret: the
//! player sees all of it, and it is checked again when they agree.

use std::sync::Arc;

use axum::extract::{Extension, OriginalUri};
use axum::http::header::{CACHE_CONTROL, COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{Html, IntoResponse, Redirect, Response};
use platform_auth::Claims;

use crate::i18n::Language;
use crate::layout::escape;
use crate::nav::Shell;
use crate::session::{add_cookies, cookie};
use crate::AppState;

/// The same as `platform_mcp::oauth::AUTHORIZE_PATH`, which clients are told.
pub(crate) const AUTHORIZE: &str = "/assistants/authorize";
pub(crate) const CONNECT: &str = "/assistants/connect";
const REQUEST_COOKIE: &str = "universus_assistant";
const LIFETIME_SECONDS: i64 = 600;
/// Below the 4 KB a browser keeps in a cookie.
const MAX_REQUEST: usize = 3_500;

/// Remembers the request and leads on to the page, with a clean address.
pub(crate) async fn authorize(
    OriginalUri(uri): OriginalUri,
    Extension(state): Extension<Arc<AppState>>,
) -> Response {
    // Written so that they mean the same in a query and nothing in a cookie.
    let request = uri
        .query()
        .map(|query| {
            [(";", "%3B"), (",", "%2C"), ("\"", "%22"), ("\\", "%5C")]
                .iter()
                .fold(query.to_string(), |query, (sign, code)| {
                    query.replace(sign, code)
                })
        })
        .filter(|query| query.len() <= MAX_REQUEST && query.is_ascii());
    let mut response = Redirect::to(CONNECT).into_response();
    let kept = match request {
        Some(request) => cookie(
            REQUEST_COOKIE,
            &request,
            LIFETIME_SECONDS,
            state.secure_cookies,
        ),
        None => cookie(REQUEST_COOKIE, "", 0, state.secure_cookies),
    };
    add_cookies(&mut response, [kept]);
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn request_in(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == REQUEST_COOKIE)
        .map(|(_, value)| value.to_string())
}

pub(crate) async fn connect(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    Extension(claims): Extension<Claims>,
    headers: HeaderMap,
) -> Html<String> {
    let request = request_in(&headers).unwrap_or_default();
    let body = format!(
        r#"<div data-view="assistant" data-request="{}"></div>"#,
        escape(&request)
    );
    Html(
        Shell {
            locale,
            developer: state.developer_pages,
            title: locale.text("assistant.title"),
            view: "Connect an App",
            section: "account",
            path: CONNECT,
            username: &claims.username,
            admin_links: None,
            body: &body,
            sidebar: "",
            script: "site.js",
        }
        .render(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::header::{CONTENT_SECURITY_POLICY, LOCATION, SET_COOKIE, X_FRAME_OPTIONS};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    async fn get(path: &str, headers: &[(&str, &str)]) -> Response {
        let mut request = Request::get(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        test_router()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_request_survives_signing_in() {
        let asked = "client_id=https%3A%2F%2Fapp.example%2Fc.json&state=%22%3E&x=%3B";
        let response = get(&format!("{AUTHORIZE}?{}", asked.replace("%3B", ";")), &[]).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[LOCATION], CONNECT);
        let set = response.headers()[SET_COOKIE].to_str().unwrap().to_string();
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax"));
        let kept = set.split(';').next().unwrap().to_string();

        let anonymous = get(CONNECT, &[("cookie", &kept)]).await;
        assert_eq!(anonymous.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            anonymous.headers()[LOCATION],
            "/login?next=%2Fassistants%2Fconnect"
        );
        let bearer = format!("Bearer {}", user_token());
        let page = get(CONNECT, &[("cookie", &kept), ("authorization", &bearer)]).await;
        assert_eq!(page.status(), StatusCode::OK);
        // Nobody can put the question into a frame of their own.
        assert_eq!(page.headers()[X_FRAME_OPTIONS], "DENY");
        assert!(page.headers()[CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'"));
        assert_eq!(page.headers()[CACHE_CONTROL], "no-store");
        let html = hyper::body::to_bytes(page.into_body()).await.unwrap();
        let html = String::from_utf8(html.to_vec()).unwrap();
        assert!(html.contains(&format!(r#"data-request="{}""#, escape(asked))));
        assert!(html.contains("<title>Connect an app"));
    }

    #[test]
    fn clients_are_sent_to_this_page() {
        let told = include_str!("../../../platform-mcp/src/oauth.rs");
        assert!(told.contains(&format!(r#"AUTHORIZE_PATH: &str = "{AUTHORIZE}";"#)));
    }

    #[tokio::test]
    async fn no_request_or_a_huge_one_is_none() {
        let huge = format!("{AUTHORIZE}?state={}", "x".repeat(MAX_REQUEST));
        for path in [AUTHORIZE, &huge] {
            let response = get(path, &[]).await;
            let set = response.headers()[SET_COOKIE].to_str().unwrap();
            assert!(set.contains("Max-Age=0"), "{set}");
        }
        let bearer = format!("Bearer {}", user_token());
        for cookie in ["", "universus_assistant=", "other=a"] {
            let page = get(CONNECT, &[("cookie", cookie), ("authorization", &bearer)]).await;
            let html = hyper::body::to_bytes(page.into_body()).await.unwrap();
            assert!(String::from_utf8_lossy(&html).contains(r#"data-request="""#));
        }
    }

    /// The consent goes through the same check as every change of this site.
    #[tokio::test]
    async fn no_other_site_can_agree_for_the_player() {
        for origin in ["https://evil.example", "null"] {
            let response = test_router()
                .oneshot(
                    Request::post("/game-api/api/mcp/oauth/approve")
                        .header("host", "universus.test")
                        .header("origin", origin)
                        .header("cookie", format!("universus_token={}", user_token()))
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin}");
        }
    }
}
