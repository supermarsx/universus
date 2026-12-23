//! The way back from a provider such as authentik or Google.
//!
//! A cookie ties a sign-in to the browser that started it. The gateway reads and
//! writes its secret in a header, so no script ever sees it.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Extension, Path, Query};
use axum::http::header::{CACHE_CONTROL, COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{Html, IntoResponse, Redirect, Response};
use platform_auth::{SIGN_IN_BROWSER_HEADER, SIGN_IN_COOKIE};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::i18n::Language;
use crate::pages::public::{appeal_html, local_path};
use crate::proxy::{traced, REQUEST_TIMEOUT};
use crate::session::{
    add_cookies, bearer_value, client_address, cookie, session_cookies_for_response,
};
use crate::AppState;

/// As long as the gateway remembers the sign-in.
const LIFETIME_SECONDS: i64 = 600;

fn valid_secret(value: &str) -> bool {
    value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// The browser's secret, for the gateway routes that need it.
pub(crate) fn secret_for<'a>(path: &str, headers: &'a HeaderMap) -> Option<&'a str> {
    if !path.starts_with("api/auth/oauth/") {
        return None;
    }
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == SIGN_IN_COOKIE)
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty() && valid_secret(value))
}

/// The cookie the gateway asks for. An empty secret removes it.
pub(crate) fn cookie_from(headers: &reqwest::header::HeaderMap, secure: bool) -> Option<String> {
    let secret = headers.get(SIGN_IN_BROWSER_HEADER)?.to_str().ok()?;
    let lifetime = if secret.is_empty() {
        0
    } else {
        LIFETIME_SECONDS
    };
    valid_secret(secret).then(|| cookie(SIGN_IN_COOKIE, secret, lifetime, secure))
}

// Holds the code, so it does not derive `Debug`.
#[derive(Deserialize)]
pub(crate) struct ProviderAnswer {
    #[serde(default)]
    state: String,
    code: Option<String>,
    iss: Option<String>,
    error: Option<String>,
}

/// Where the provider sends the browser. Always leads on at once, so that the
/// code does not stay in the address bar. A banned player gets the page to
/// appeal at once: its token must not be in an address, and the script of that
/// page clears the address bar.
pub(crate) async fn callback(
    Path(provider): Path<String>,
    Query(answer): Query<ProviderAnswer>,
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    let (target, cookies) = finish(&state, &provider, &answer, peer.as_ref(), &headers).await;
    let mut response = match target {
        Target::Page(address) => Redirect::to(&address).into_response(),
        Target::Appeal(ban) => Html(appeal_html(&state, locale, Some(&ban))).into_response(),
    };
    add_cookies(&mut response, cookies);
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

enum Target {
    Page(String),
    /// The answer about a ban, with the token to appeal.
    Appeal(Value),
}

async fn finish(
    state: &AppState,
    provider: &str,
    answer: &ProviderAnswer,
    peer: Option<&ConnectInfo<SocketAddr>>,
    headers: &HeaderMap,
) -> (Target, Vec<String>) {
    const PATH: &str = "api/auth/oauth/callback";
    // Somebody who is signed in came from account security.
    let refused = |code: &str| {
        let page = if bearer_value(headers).is_some() {
            "/account/security"
        } else {
            "/login"
        };
        let known = code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_');
        let code = if known { code } else { "unknown" };
        Target::Page(format!("{page}?problem={code}"))
    };
    let mut request = state
        .http_client
        .post(format!("{}/{PATH}", state.api_gateway_url))
        .timeout(REQUEST_TIMEOUT)
        .json(&json!({
            "provider": provider,
            "state": answer.state,
            "code": answer.code,
            "iss": answer.iss,
            "error": answer.error,
        }));
    if let Some(secret) = secret_for(PATH, headers) {
        request = request.header(SIGN_IN_BROWSER_HEADER, secret);
    }
    if let Some(client) = client_address(state, peer, headers).await {
        request = request.header(platform_auth::FORWARDED_FOR_HEADER, client.to_string());
    }
    let upstream = match traced(request).send().await {
        Ok(upstream) => upstream,
        Err(error) => {
            // Without the address: nothing of the sign-in belongs in a log.
            tracing::warn!(error = %error.without_url(), "sign-in could not be finished");
            return (refused("gateway_unavailable"), Vec::new());
        }
    };
    let succeeded = upstream.status().is_success();
    let limited = upstream.status().as_u16() == 429;
    let upstream_headers = upstream.headers().clone();
    let body = upstream.bytes().await.unwrap_or_default();
    let mut cookies =
        session_cookies_for_response(PATH, &upstream_headers, &body, state.secure_cookies);
    let signed_in = !cookies.is_empty();
    cookies.extend(cookie_from(&upstream_headers, state.secure_cookies));
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    if !succeeded {
        let code = body["code"].as_str().unwrap_or("unknown");
        if code == "account_banned" && body["appealToken"].is_string() {
            return (Target::Appeal(body), cookies);
        }
        let code = if limited { "too_many" } else { code };
        return (refused(code), cookies);
    }
    let next = body["data"]["next"]
        .as_str()
        .and_then(local_path)
        .filter(|next| *next != "/")
        .unwrap_or("/overview");
    let target = match body["data"]["step"].as_str() {
        Some("register") => Target::Page("/oauth/register".to_string()),
        Some("second_factor") => Target::Page("/oauth/second-factor".to_string()),
        Some("linked") => Target::Page("/account/security?linked=1".to_string()),
        Some(_) => Target::Page(next.to_string()),
        None if !signed_in => refused("unknown"),
        None if is_restricted(state, &upstream_headers).await => {
            Target::Page("/account/privacy".to_string())
        }
        None => Target::Page(next.to_string()),
    };
    (target, cookies)
}

/// A restricted account reaches its privacy page and nothing else. If the answer
/// is missing the next page finds out.
async fn is_restricted(state: &AppState, issued: &reqwest::header::HeaderMap) -> bool {
    let Some(token) = issued
        .get(platform_auth::ACCESS_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let answer = state
        .http_client
        .get(format!("{}/api/auth/session", state.api_gateway_url))
        .timeout(REQUEST_TIMEOUT)
        .bearer_auth(token)
        .send()
        .await;
    match answer {
        Ok(answer) => answer
            .json::<Value>()
            .await
            .is_ok_and(|body| body["data"]["restricted"] == true),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_state;
    use axum::body::Body;
    use axum::http::header::{LOCATION, SET_COOKIE};
    use axum::http::{Request, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use tower::ServiceExt;

    const SECRET: &str = "browser-secret-0123456789-0123456789";

    /// A gateway that gives this answer when it gets the browser's secret.
    async fn gateway(
        status: u16,
        body: Value,
        tokens: bool,
    ) -> (AppState, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route(
                "/api/auth/oauth/callback",
                post(
                    move |headers: HeaderMap, Json(sent): Json<Value>| async move {
                        assert_eq!(headers[SIGN_IN_BROWSER_HEADER], SECRET);
                        assert_eq!(sent["provider"], "authentik");
                        assert_eq!((&sent["state"], &sent["code"]), (&json!("s"), &json!("c")));
                        let mut response =
                            (StatusCode::from_u16(status).unwrap(), Json(body)).into_response();
                        let answer = response.headers_mut();
                        answer.insert(SIGN_IN_BROWSER_HEADER, HeaderValue::from_static(""));
                        if tokens {
                            for name in [
                                platform_auth::ACCESS_TOKEN_HEADER,
                                platform_auth::REFRESH_TOKEN_HEADER,
                            ] {
                                answer.insert(name, HeaderValue::from_static("token"));
                            }
                        }
                        response
                    },
                ),
            )
            .route(
                "/api/auth/session",
                get(|| async { Json(json!({"data": {"restricted": false}})) }),
            );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", listener.local_addr().unwrap());
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(app.into_make_service());
        (state, tokio::spawn(async move { server.await.unwrap() }))
    }

    async fn come_back(status: u16, body: Value, tokens: bool) -> (String, Vec<String>) {
        let (state, server) = gateway(status, body, tokens).await;
        let response = crate::build_router_with_state(state)
            .oneshot(
                Request::get("/oauth/callback/authentik?code=c&state=s")
                    .header("Cookie", format!("{SIGN_IN_COOKIE}={SECRET}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        server.abort();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        let cookies = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_string())
            .collect();
        let target = response.headers()[LOCATION].to_str().unwrap().to_string();
        (target, cookies)
    }

    #[tokio::test]
    async fn every_answer_leads_to_its_page_and_never_off_the_site() {
        let signed_in = |next: &str| json!({"data": {"next": next, "refreshExpiresInSeconds": 9}});
        for (status, body, tokens, target) in [
            (200, signed_in("/fleet"), true, "/fleet"),
            (200, signed_in("//evil.example"), true, "/overview"),
            (200, signed_in("https://evil.example"), true, "/overview"),
            (
                200,
                json!({"data": {"step": "register"}}),
                false,
                "/oauth/register",
            ),
            (
                200,
                json!({"data": {"step": "second_factor"}}),
                false,
                "/oauth/second-factor",
            ),
            (
                400,
                json!({"code": "sign_in_expired"}),
                false,
                "/login?problem=sign_in_expired",
            ),
            (
                400,
                json!({"code": "x&next=//evil"}),
                false,
                "/login?problem=unknown",
            ),
            (200, json!({"data": {}}), false, "/login?problem=unknown"),
        ] {
            let (location, cookies) = come_back(status, body, tokens).await;
            assert_eq!(location, target);
            // Two tokens, the end of the session, and this one goes.
            assert_eq!(cookies.len(), if tokens { 4 } else { 1 }, "{target}");
            let last = cookies.last().unwrap();
            assert!(last.starts_with(&format!("{SIGN_IN_COOKIE}=;")), "{last}");
            assert!(last.contains("Max-Age=0"));
        }
    }

    /// The token to appeal goes into the page, which nobody may keep, and never
    /// into an address (ANT-020).
    #[tokio::test]
    async fn a_banned_player_gets_the_page_to_appeal() {
        let ban = json!({"code": "account_banned", "reason": "\"><script>{{shell.login}}",
            "endsAtUnix": null, "appealToken": "1.2.3.seal", "appeal": null});
        let (state, server) = gateway(403, ban.clone(), false).await;
        let response = crate::build_router_with_state(state)
            .oneshot(
                Request::get("/oauth/callback/authentik?code=c&state=s")
                    .header("Cookie", format!("{SIGN_IN_COOKIE}={SECRET}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        server.abort();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        assert!(response.headers().get(LOCATION).is_none());
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        let html = String::from_utf8(body.to_vec()).unwrap();
        let data = html.split("data-ban=\"").nth(1).unwrap();
        let data = data.split('"').next().unwrap();
        assert!(!data.contains('<'));
        let data = data
            .replace("&#123;", "{")
            .replace("&quot;", "\"")
            .replace("&gt;", ">")
            .replace("&lt;", "<");
        assert_eq!(serde_json::from_str::<Value>(&data).unwrap(), ban);

        // Without a token there is nothing to appeal with.
        let ban = json!({"code": "account_banned", "appealToken": null});
        let (location, _) = come_back(403, ban, false).await;
        assert_eq!(location, "/login?problem=account_banned");
    }

    #[test]
    fn the_secret_is_kept_from_scripts_and_goes_to_sign_in_routes_only() {
        let mut issued = reqwest::header::HeaderMap::new();
        assert_eq!(cookie_from(&issued, true), None);
        issued.insert(SIGN_IN_BROWSER_HEADER, SECRET.parse().unwrap());
        let set = cookie_from(&issued, true).unwrap();
        for attribute in ["HttpOnly", "SameSite=Lax", "Secure", "Max-Age=600"] {
            assert!(set.contains(attribute), "{set}");
        }
        issued.insert(SIGN_IN_BROWSER_HEADER, "a; Domain=evil".parse().unwrap());
        assert_eq!(cookie_from(&issued, true), None);

        let mut headers = HeaderMap::new();
        let sent = format!("a=b; {SIGN_IN_COOKIE}={SECRET}");
        headers.insert(COOKIE, sent.parse().unwrap());
        assert_eq!(secret_for("api/auth/oauth/pending", &headers), Some(SECRET));
        assert_eq!(secret_for("api/planets", &headers), None);
    }
}
