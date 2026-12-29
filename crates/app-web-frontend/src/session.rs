//! Browser session: cookies, their security settings, and token checks.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, Extension, Query};
use axum::http::{
    header::{AUTHORIZATION, CACHE_CONTROL, COOKIE, SET_COOKIE},
    HeaderMap, HeaderValue, Request, StatusCode,
};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use platform_auth::{
    authenticate_session, cookie_value, request_token, Claims, GatewaySessionLookup,
    SessionRejection, SessionRequirement, ACCESS_COOKIE, ACCESS_TOKEN_HEADER, FORWARDED_FOR_HEADER,
    REFRESH_COOKIE, REFRESH_TOKEN_HEADER,
};
use tokio::sync::watch;

use crate::i18n::negotiate;
use crate::pages::errors::{unavailable_page, unchecked_page};
use crate::pages::public::{local_path, sign_in_redirect};
use crate::proxy::traced;
use crate::{staff_view, AppState};

/// An access token is renewed when it has less than this left.
const RENEW_BEFORE_SECONDS: i64 = 30;
/// How long the result of a renewal is kept for requests that still carry the
/// old refresh token. Presenting that token twice would end the session.
const RENEWAL_KEPT: Duration = Duration::from_secs(60);
const RENEWAL_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieSecurityError {
    InvalidBoolean { name: &'static str },
    InsecureProductionCookie,
    InvalidTrustedProxies(String),
}

impl std::fmt::Display for CookieSecurityError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBoolean { name } => write!(
                formatter,
                "{name} must be one of true/false, 1/0, yes/no, or on/off"
            ),
            Self::InvalidTrustedProxies(error) => formatter.write_str(error),
            Self::InsecureProductionCookie => write!(
                formatter,
                "COOKIE_SECURE=false is forbidden in production-like environments; use TLS or set UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=true only for an isolated local HTTP test"
            ),
        }
    }
}

impl std::error::Error for CookieSecurityError {}

pub(crate) fn cookie_security_from_environment() -> Result<bool, CookieSecurityError> {
    let environment = platform_auth::runtime_environment();
    let secure = std::env::var("COOKIE_SECURE").ok();
    let local_override = std::env::var("UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE").ok();
    resolve_cookie_security(&environment, secure.as_deref(), local_override.as_deref())
}

fn resolve_cookie_security(
    environment: &str,
    secure: Option<&str>,
    local_override: Option<&str>,
) -> Result<bool, CookieSecurityError> {
    let configured_secure = parse_boolean("COOKIE_SECURE", secure)?;
    let override_enabled =
        parse_boolean("UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE", local_override)?
            .unwrap_or(false);
    if platform_auth::production_like_environment(environment) {
        match configured_secure {
            None | Some(true) => Ok(true),
            Some(false) if override_enabled => Ok(false),
            Some(false) => Err(CookieSecurityError::InsecureProductionCookie),
        }
    } else {
        Ok(configured_secure.unwrap_or(false))
    }
}

fn parse_boolean(
    name: &'static str,
    value: Option<&str>,
) -> Result<Option<bool>, CookieSecurityError> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(Some(true)),
        "0" | "false" | "no" | "off" => Ok(Some(false)),
        _ => Err(CookieSecurityError::InvalidBoolean { name }),
    }
}

/// New tokens from the gateway. They become cookies here and go no further.
#[derive(Clone)]
struct IssuedTokens {
    access: String,
    refresh: String,
    /// Lifetime of the session, which both cookies share: an expired access
    /// token must still be there to show that somebody was signed in.
    max_age: i64,
    /// Of whom the session is, see [`mark`].
    mark: Option<String>,
}

impl IssuedTokens {
    fn from_answer(headers: &reqwest::header::HeaderMap, body: &[u8]) -> Option<Self> {
        let token = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .filter(|value| {
                    !value.is_empty()
                        && value.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                        })
                })
                .map(str::to_string)
        };
        let body = serde_json::from_slice::<serde_json::Value>(body).ok()?;
        let max_age = body.pointer("/data/refreshExpiresInSeconds")?.as_i64()?;
        Some(Self {
            access: token(ACCESS_TOKEN_HEADER)?,
            refresh: token(REFRESH_TOKEN_HEADER)?,
            max_age,
            mark: body
                .pointer("/data/user/id")
                .and_then(|id| id.as_str())
                .map(mark),
        })
    }

    fn cookies(&self, secure: bool) -> Vec<String> {
        let mut cookies = vec![
            cookie(ACCESS_COOKIE, &self.access, self.max_age, secure),
            cookie(REFRESH_COOKIE, &self.refresh, self.max_age, secure),
            end_cookie(self.max_age, secure),
        ];
        cookies.extend(
            self.mark.as_ref().map(|mark| {
                cookie(MARK_COOKIE, mark, self.max_age, secure).replace("; HttpOnly", "")
            }),
        );
        cookies
    }
}

/// Tells an open page whose session the browser has now, so that it shows
/// nothing of a player after somebody else signed in (UIX-019). Like the end of
/// the session, scripts may read it, and it decides nothing.
const MARK_COOKIE: &str = "universus_session_mark";

/// A digest, so that the cookie names nobody.
pub(crate) fn mark(player: &str) -> String {
    let digest = platform_auth::refresh_token_digest(&format!("page of {player}"));
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// When the session ends, in seconds since 1970. Scripts read it to warn the
/// player in time (A11-012), so it is the one cookie of the session they may
/// see. It decides nothing.
const END_COOKIE: &str = "universus_session_ends";

fn end_cookie(max_age: i64, secure: bool) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let end = if max_age > 0 { now + max_age } else { 0 };
    cookie(END_COOKIE, &end.to_string(), max_age, secure).replace("; HttpOnly", "")
}

pub(crate) fn cookie(name: &str, value: &str, max_age: i64, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

/// The cookies to set after a gateway answer, if it starts or ends a session.
pub(crate) fn session_cookies_for_response(
    path: &str,
    headers: &reqwest::header::HeaderMap,
    body: &[u8],
    secure: bool,
) -> Vec<String> {
    if path == "api/auth/logout" {
        return expired_session_cookies(secure).into();
    }
    IssuedTokens::from_answer(headers, body)
        .map(|tokens| tokens.cookies(secure))
        .unwrap_or_default()
}

pub(crate) fn expired_session_cookies(secure: bool) -> [String; 3] {
    [
        cookie(ACCESS_COOKIE, "", 0, secure),
        cookie(REFRESH_COOKIE, "", 0, secure),
        end_cookie(0, secure),
    ]
}

pub(crate) fn add_cookies(response: &mut Response, cookies: impl IntoIterator<Item = String>) {
    for cookie in cookies {
        if let Ok(mut value) = HeaderValue::from_str(&cookie) {
            value.set_sensitive(true);
            response.headers_mut().append(SET_COOKIE, value);
        }
    }
}

#[derive(Clone)]
enum Renewal {
    Renewed(IssuedTokens),
    Refused,
    Unavailable,
}

type PendingRenewal = watch::Receiver<Option<Renewal>>;

/// Renews access tokens, once per refresh token however many requests arrive
/// together. The gateway ends a session whose refresh token is used twice.
///
/// This holds for one instance of the site. Several instances need a balancer
/// that keeps a browser on one of them.
#[derive(Default)]
pub struct SessionRenewer {
    /// By digest of the refresh token: when it was used, and the result.
    running: Mutex<HashMap<[u8; 32], (Instant, PendingRenewal)>>,
}

impl std::fmt::Debug for SessionRenewer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SessionRenewer")
    }
}

impl SessionRenewer {
    async fn renew(&self, state: &AppState, refresh: &str, client: Option<IpAddr>) -> Renewal {
        let key = platform_auth::refresh_token_digest(refresh);
        let mut result = {
            let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            running.retain(|_, (started, result)| {
                started.elapsed() < RENEWAL_KEPT
                    && !matches!(&*result.borrow(), Some(Renewal::Unavailable))
            });
            match running.get(&key) {
                Some((_, result)) => result.clone(),
                None => {
                    let (sender, result) = watch::channel(None);
                    running.insert(key, (Instant::now(), result.clone()));
                    let request = renewal_request(state, refresh, client);
                    // On its own task, so that a browser that goes away does
                    // not lose the new tokens for its other requests.
                    tokio::spawn(async move {
                        let _ = sender.send(Some(send_renewal(request).await));
                    });
                    result
                }
            }
        };
        let renewal = result.wait_for(Option::is_some).await;
        renewal
            .ok()
            .and_then(|renewal| renewal.clone())
            .unwrap_or(Renewal::Unavailable)
    }
}

fn renewal_request(
    state: &AppState,
    refresh: &str,
    client: Option<IpAddr>,
) -> reqwest::RequestBuilder {
    let request = state
        .http_client
        .post(format!("{}/api/auth/refresh", state.api_gateway_url))
        .timeout(RENEWAL_TIMEOUT)
        .json(&serde_json::json!({ "refreshToken": refresh }));
    match client {
        Some(client) => request.header(FORWARDED_FOR_HEADER, client.to_string()),
        None => request,
    }
}

async fn send_renewal(request: reqwest::RequestBuilder) -> Renewal {
    let response = match traced(request).send().await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(error = %error.without_url(), "session could not be renewed");
            return Renewal::Unavailable;
        }
    };
    let status = response.status();
    if matches!(status.as_u16(), 400 | 401) {
        return Renewal::Refused;
    }
    let headers = response.headers().clone();
    match response.bytes().await {
        Ok(body) if status.is_success() => IssuedTokens::from_answer(&headers, &body)
            .map_or(Renewal::Unavailable, Renewal::Renewed),
        _ => {
            tracing::warn!(%status, "session could not be renewed");
            Renewal::Unavailable
        }
    }
}

/// The address of the browser: the peer, or what a configured proxy reports.
pub(crate) async fn client_address(
    state: &AppState,
    peer: Option<&ConnectInfo<SocketAddr>>,
    headers: &HeaderMap,
) -> Option<IpAddr> {
    let ConnectInfo(peer) = peer?;
    let forwarded = headers
        .get_all(FORWARDED_FOR_HEADER)
        .iter()
        .map(|value| value.to_str().unwrap_or_default());
    Some(
        state
            .trusted_proxies
            .client_address(peer.ip(), forwarded)
            .await,
    )
}

/// Marks a request whose session was refused, to tell the player why the
/// sign-in form is there.
#[derive(Clone, Copy)]
struct SessionEnded;

/// Renews an access token that is about to expire before a request is handled,
/// so that a signed-in player never notices. The request goes on with the new
/// token in its cookie.
pub(crate) async fn renew_session(
    state: Arc<AppState>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let cookies = match renew_if_needed(&state, &mut request).await {
        Ok(cookies) => cookies,
        Err(response) => return response,
    };
    after_renewal(next.run(request).await, cookies)
}

/// A sign-in destination must be a real player page. In particular, never
/// bounce back into sign-in, a provider callback, or a staff view.
fn player_destination(address: &str) -> Option<&str> {
    let path = local_path(address)?.parse::<axum::http::Uri>().ok()?;
    (path.path() == crate::pages::assistant::CONNECT
        || crate::pages::routes().iter().any(|entry| {
            entry.access == crate::pages::AccessLevel::Authenticated && entry.path == path.path()
        }))
    .then_some(address)
}

/// Applied only to the landing, login and password registration pages.
/// Leave explicit sign-out and identity provider messages on screen.
pub(crate) async fn resume_player(
    Extension(state): Extension<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    if request.extensions().get::<staff_view::Look>().is_some()
        || ["ended", "problem", "logout"]
            .iter()
            .any(|key| query.contains_key(*key))
    {
        return next.run(request).await;
    }
    let cookies = match renew_if_needed(&state, &mut request).await {
        Ok(cookies) => cookies,
        // A public page must remain usable when the gateway cannot be reached.
        Err(_) => return next.run(request).await,
    };
    let response = if authenticate(&state, request.headers(), SessionRequirement::ANY_LIVE)
        .await
        .is_ok_and(|claims| claims.is_access_token())
    {
        let target = query
            .get("next")
            .and_then(|next| player_destination(next))
            .unwrap_or("/overview");
        ([(CACHE_CONTROL, "no-store")], Redirect::to(target)).into_response()
    } else {
        next.run(request).await
    };
    after_renewal(response, cookies)
}

async fn renew_if_needed(
    state: &AppState,
    request: &mut Request<Body>,
) -> Result<Vec<String>, Response> {
    let Some((access, refresh)) = renewable_tokens(state, request.headers()) else {
        return Ok(Vec::new());
    };
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .copied();
    let client = client_address(state, peer.as_ref(), request.headers()).await;
    let cookies = match state.session_renewer.renew(state, &refresh, client).await {
        Renewal::Renewed(tokens) => {
            replace_access_cookie(request.headers_mut(), Some(&tokens.access));
            tokens.cookies(state.secure_cookies)
        }
        Renewal::Refused => {
            replace_access_cookie(request.headers_mut(), None);
            request.extensions_mut().insert(SessionEnded);
            expired_session_cookies(state.secure_cookies).into()
        }
        // The API relay reports an outage itself, and must still log out.
        Renewal::Unavailable
            if access.is_some() || request.uri().path().starts_with("/game-api/") =>
        {
            return Ok(Vec::new());
        }
        Renewal::Unavailable => {
            let locale = negotiate(request.headers(), state.developer_pages);
            return Err(unavailable_page(locale, state.developer_pages));
        }
    };
    Ok(cookies)
}

fn after_renewal(mut response: Response, cookies: Vec<String>) -> Response {
    // A login or logout in this very request has the last word.
    if !response.headers().contains_key(SET_COOKIE) {
        add_cookies(&mut response, cookies);
    }
    response
}

/// The refresh token of a request whose access token needs renewal, with the
/// access token if that is still valid.
fn renewable_tokens(state: &AppState, headers: &HeaderMap) -> Option<(Option<String>, String)> {
    if headers.contains_key(AUTHORIZATION) {
        return None;
    }
    let cookies = headers.get(COOKIE)?.to_str().ok()?;
    let refresh = cookie_value(cookies, REFRESH_COOKIE)?.to_string();
    let access = cookie_value(cookies, ACCESS_COOKIE).and_then(|token| {
        let claims = platform_auth::validate_token(&state.auth_config, token).ok()?;
        Some((token.to_string(), claims.exp))
    });
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    match access {
        Some((_, expires)) if expires > now + RENEW_BEFORE_SECONDS => None,
        access => Some((access.map(|(token, _)| token), refresh)),
    }
}

pub(crate) fn replace_access_cookie(headers: &mut HeaderMap, access: Option<&str>) {
    let cookies = headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let mut kept: Vec<String> = cookies
        .split(';')
        .map(str::trim)
        .filter(|cookie| {
            let name = cookie.split('=').next().unwrap_or_default();
            !cookie.is_empty() && name != ACCESS_COOKIE && name != REFRESH_COOKIE
        })
        .map(str::to_string)
        .collect();
    kept.extend(access.map(|token| format!("{ACCESS_COOKIE}={token}")));
    headers.remove(COOKIE);
    if let Ok(value) = HeaderValue::from_str(&kept.join("; ")) {
        headers.insert(COOKIE, value);
    }
}

/// Lets a request through if its session is live. Restricted accounts may open
/// pages, which hold no game data; the API refuses them everything but their
/// privacy and sign-in functions.
pub(crate) async fn require_authenticated(
    state: Arc<AppState>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    if request.extensions().get::<staff_view::Look>().is_some() {
        return staff_view::require_live(&state, request, next).await;
    }
    let had_session = request.extensions().get::<SessionEnded>().is_some()
        || bearer_value(request.headers()).is_some();
    match authenticate(&state, request.headers(), SessionRequirement::ANY_LIVE).await {
        Ok(claims) => {
            request.extensions_mut().insert(claims);
            next.run(request).await
        }
        Err(rejection @ SessionRejection::Unavailable(_)) => unchecked_page(
            &rejection,
            negotiate(request.headers(), state.developer_pages),
            state.developer_pages,
        ),
        // A script gets an answer, a person the sign-in page.
        Err(_) if request.uri().path().starts_with("/api/") => {
            StatusCode::UNAUTHORIZED.into_response()
        }
        Err(_) => sign_in_redirect(request.uri(), had_session),
    }
}

/// Checks the token and, through the gateway, that its session is live.
pub(crate) async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
    requirement: SessionRequirement,
) -> Result<Claims, SessionRejection> {
    let token = bearer_value(headers).ok_or(SessionRejection::Unauthenticated)?;
    let sessions = GatewaySessionLookup::new(state.http_client.clone(), &state.api_gateway_url);
    authenticate_session(&state.auth_config, &sessions, token, requirement)
        .await
        .map(|accepted| accepted.claims)
}

/// Reads a bearer token from an API-style Authorization header or the
/// same-site browser cookie created by the login flow.
pub(crate) fn bearer_value(headers: &HeaderMap) -> Option<&str> {
    let text = |name| {
        headers
            .get(name)
            .and_then(|value: &HeaderValue| value.to_str().ok())
    };
    request_token(text(AUTHORIZATION), text(COOKIE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn invalid_token_rejected() {
        let app = test_router();
        let resp = app
            .oneshot(
                Request::get("/overview")
                    .header("Authorization", "Bearer invalid-garbage-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            resp.headers()["location"],
            "/login?ended=1&next=%2Foverview"
        );
    }

    #[tokio::test]
    async fn missing_bearer_prefix_rejected() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/overview")
                    .header("Authorization", token) // no "Bearer " prefix
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(resp.headers()["location"], "/login?next=%2Foverview");
    }

    fn issued(access: &str, refresh: &str) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(ACCESS_TOKEN_HEADER, access.parse().unwrap());
        headers.insert(REFRESH_TOKEN_HEADER, refresh.parse().unwrap());
        headers
    }

    const ISSUED_BODY: &str = r#"{"success":true,"data":{"refreshExpiresInSeconds":7200}}"#;

    #[test]
    fn auth_session_cookies_are_http_only_and_same_site() {
        let cookies = session_cookies_for_response(
            "api/auth/login",
            &issued("signed.jwt.token", "refresh_token"),
            ISSUED_BODY.as_bytes(),
            true,
        );
        assert_eq!(cookies.len(), 3);
        assert!(cookies[0].starts_with("universus_token=signed.jwt.token;"));
        assert!(cookies[1].starts_with("universus_refresh=refresh_token;"));
        // A11-012: scripts read the end, and nothing but the end.
        let (name, end) = cookies[2].split_once('=').unwrap();
        assert_eq!(name, "universus_session_ends");
        let end: u64 = end.split(';').next().unwrap().parse().unwrap();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        assert!((now + 7_190..=now + 7_200).contains(&end));
        assert!(!cookies[2].contains("HttpOnly") && cookies[2].contains("Max-Age=7200; Secure"));
        for cookie in &cookies[..2] {
            for attribute in [
                "HttpOnly",
                "SameSite=Lax",
                "Max-Age=7200",
                "Secure",
                "Path=/;",
            ] {
                assert!(cookie.contains(attribute), "{cookie}");
            }
        }
        let injected = session_cookies_for_response(
            "api/auth/login",
            &issued("a; Domain=evil.example", "refresh_token"),
            ISSUED_BODY.as_bytes(),
            true,
        );
        assert!(injected.is_empty());
    }

    #[test]
    fn production_cookie_security_defaults_to_secure() {
        assert_eq!(resolve_cookie_security("production", None, None), Ok(true));
        assert_eq!(
            resolve_cookie_security("staging", Some("true"), None),
            Ok(true)
        );
    }

    #[test]
    fn production_rejects_insecure_cookie_without_explicit_local_override() {
        assert_eq!(
            resolve_cookie_security("production", Some("false"), None),
            Err(CookieSecurityError::InsecureProductionCookie)
        );
        assert_eq!(
            resolve_cookie_security("production", Some("false"), Some("true")),
            Ok(false)
        );
    }

    #[test]
    fn development_keeps_http_cookies_usable_and_rejects_typos() {
        assert_eq!(
            resolve_cookie_security("development", None, None),
            Ok(false)
        );
        assert_eq!(
            resolve_cookie_security("test", Some("false"), None),
            Ok(false)
        );
        assert_eq!(
            resolve_cookie_security("development", Some("sometimes"), None),
            Err(CookieSecurityError::InvalidBoolean {
                name: "COOKIE_SECURE"
            })
        );
    }

    #[test]
    fn logout_always_expires_the_browser_session_cookies() {
        let headers = reqwest::header::HeaderMap::new();
        let cookies = session_cookies_for_response("api/auth/logout", &headers, b"{}", false);
        assert!(cookies[0].starts_with("universus_token=;"));
        assert!(cookies[1].starts_with("universus_refresh=;"));
        assert!(cookies[2].starts_with("universus_session_ends=0;"));
        assert!(cookies[2].contains("Max-Age=0"));
        for cookie in &cookies[..2] {
            for attribute in ["HttpOnly", "SameSite=Lax", "Max-Age=0"] {
                assert!(cookie.contains(attribute), "{cookie}");
            }
        }
    }

    #[test]
    fn unknown_environments_get_secure_cookies() {
        assert_eq!(resolve_cookie_security("qa", None, None), Ok(true));
    }

    /// A gateway that renews any refresh token once and knows one live session.
    struct Gateway {
        state: AppState,
        /// The refresh tokens it was asked to renew.
        renewed: Arc<Mutex<Vec<String>>>,
        seen_address: Arc<Mutex<Vec<String>>>,
        server: tokio::task::JoinHandle<()>,
    }

    fn session_token(expiry_seconds: i64) -> String {
        let config = platform_auth::AuthConfig {
            jwt_expiry_seconds: expiry_seconds,
            ..test_auth_config()
        };
        platform_auth::generate_session_token_with_email(
            &config,
            "7",
            "player1",
            None,
            "admin",
            Some(1),
            &"s".repeat(43),
            0,
        )
        .unwrap()
    }

    async fn gateway(session: (StatusCode, serde_json::Value), renews: StatusCode) -> Gateway {
        use axum::routing::{any, get, post};
        let renewed = Arc::new(Mutex::new(Vec::new()));
        let seen_address = Arc::new(Mutex::new(Vec::new()));
        let (tokens, seen) = (Arc::clone(&renewed), Arc::clone(&seen_address));
        let echo = Arc::clone(&seen_address);
        let app = axum::Router::new()
            .route(
                "/api/auth/session",
                get(move || async move { (session.0, axum::Json(session.1)) }),
            )
            .route(
                "/api/auth/refresh",
                post(
                    move |headers: HeaderMap, body: axum::Json<serde_json::Value>| async move {
                        let number = {
                            let mut tokens = tokens.lock().unwrap();
                            tokens.push(body["refreshToken"].as_str().unwrap().to_string());
                            tokens.len() - 1
                        };
                        if let Some(address) = headers.get(FORWARDED_FOR_HEADER) {
                            seen.lock()
                                .unwrap()
                                .push(address.to_str().unwrap().to_string());
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let access = session_token(900);
                        let refresh = format!("renewed{number}");
                        let mut response = (renews, ISSUED_BODY).into_response();
                        if renews.is_success() {
                            response
                                .headers_mut()
                                .insert(ACCESS_TOKEN_HEADER, access.parse().unwrap());
                            response
                                .headers_mut()
                                .insert(REFRESH_TOKEN_HEADER, refresh.parse().unwrap());
                        }
                        response
                    },
                ),
            )
            .route(
                "/api/echo",
                any(move |headers: HeaderMap| async move {
                    if let Some(address) = headers.get(FORWARDED_FOR_HEADER) {
                        echo.lock()
                            .unwrap()
                            .push(address.to_str().unwrap().to_string());
                    }
                    headers
                        .get(AUTHORIZATION)
                        .map(|value| value.to_str().unwrap().to_string())
                        .unwrap_or_default()
                }),
            );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(app.into_make_service());
        let mut state = test_state();
        state.api_gateway_url = format!("http://{address}");
        Gateway {
            state,
            renewed,
            seen_address,
            server: tokio::spawn(async move {
                let _ = server.await;
            }),
        }
    }

    fn live(role: &str) -> (StatusCode, serde_json::Value) {
        (
            StatusCode::OK,
            serde_json::json!({"success": true, "data": {
                "role": role, "restricted": false, "proofAgeSeconds": 5,
                "secondFactorVerified": false, "secondFactorEnrolled": false
            }}),
        )
    }

    async fn open(state: &AppState, path: &str, cookies: &str) -> Response {
        crate::build_router_with_state(state.clone())
            .oneshot(
                Request::get(path)
                    .header("Cookie", cookies)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    fn set_cookies(response: &Response) -> Vec<String> {
        response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_string())
            .collect()
    }

    /// UIX-036: a page that the limit of requests stops says so, names the time and
    /// carries what its script needs to load it again. It is no outage.
    #[tokio::test]
    async fn a_page_refused_for_too_many_requests_is_no_outage() {
        let refused = (StatusCode::TOO_MANY_REQUESTS, serde_json::Value::Null);
        let gateway = gateway(refused, StatusCode::OK).await;
        let cookie = format!("universus_token={}", session_token(900));
        for path in ["/overview", "/no-such-page"] {
            let response = open(&gateway.state, path, &cookie).await;
            assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS, "{path}");
            // The gateway of this test names no time.
            assert_eq!(response.headers()["retry-after"], "5");
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let page = String::from_utf8_lossy(&body);
            assert!(page.contains(r#"data-again="5""#) && page.contains(r#"href="""#));
            assert!(!page.contains("We cannot check your login"), "{page}");
        }
        gateway.server.abort();
    }

    #[tokio::test]
    async fn pages_follow_the_live_session() {
        let none = serde_json::Value::Null;
        let cookie = format!("universus_token={}", session_token(900));
        for (session, page) in [
            (live("admin"), 200),
            (live("player"), 200),
            ((StatusCode::UNAUTHORIZED, none.clone()), 303),
            // An outage is not a sign-out.
            ((StatusCode::SERVICE_UNAVAILABLE, none), 503),
        ] {
            let gateway = gateway(session, StatusCode::OK).await;
            let status = open(&gateway.state, "/overview", &cookie).await.status();
            assert_eq!(status.as_u16(), page);
            gateway.server.abort();
        }
        let mut offline = test_state();
        offline.api_gateway_url = NO_GATEWAY.to_string();
        assert_eq!(open(&offline, "/overview", &cookie).await.status(), 503);
        // Every unknown address answers alike.
        let mut answers = Vec::new();
        for path in [
            "/no-such-page",
            "/another-unknown-page",
            "/abcdefghijklmnopqrstuvwxyz234567",
        ] {
            for cookies in [cookie.as_str(), "", "universus_refresh=old"] {
                let response = open(&offline, path, cookies).await;
                let (parts, body) = response.into_parts();
                let body = hyper::body::to_bytes(body).await.unwrap();
                let mut page = String::from_utf8_lossy(&body).replace(path, "");
                // The time of the answer is all that may differ.
                for (before, after) in [
                    (r#"name="server-time" content=""#, "\""),
                    ("<time data-server-clock>", "</time>"),
                ] {
                    let from = page.find(before).expect("a time") + before.len();
                    let to = from + page[from..].find(after).unwrap();
                    page.replace_range(from..to, "");
                }
                let mut headers = parts.headers;
                headers.remove("content-length");
                answers.push((parts.status, headers, page));
            }
        }
        assert_eq!(answers[0].0, 503);
        assert_eq!(answers[1].0, 404);
        assert_eq!(answers[..3], answers[3..6]);
        assert_eq!(answers[..3], answers[6..]);
    }

    #[tokio::test]
    async fn public_entry_pages_resume_only_live_sessions_at_player_pages() {
        let cookie = format!("universus_token={}", session_token(900));
        let active = gateway(live("player"), StatusCode::OK).await;
        for (path, target) in [
            ("/", "/overview"),
            ("/index.html", "/overview"),
            ("/register", "/overview"),
            ("/login", "/overview"),
            (
                "/login?next=%2Ffleet%3Fto%3D1%253A2%26x%3Da%2Bb",
                "/fleet?to=1%3A2&x=a+b",
            ),
            ("/login?next=%2Fassistants%2Fconnect", "/assistants/connect"),
            ("/login?next=%2F%2Fexample.com", "/overview"),
            ("/login?next=%2Ffleet%0Aevil", "/overview"),
            ("/login?next=%2Fregister", "/overview"),
            ("/login?next=%2Fstaff-view", "/overview"),
            ("/login?next=%2Flogin", "/overview"),
        ] {
            let response = open(&active.state, path, &cookie).await;
            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{path}");
            assert_eq!(response.headers()["location"], target);
            assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
            assert!(set_cookies(&response).is_empty());
        }
        for path in [
            "/login?ended=1",
            "/login?logout=1",
            "/login?problem=sign_in_expired",
            "/oauth/register",
            "/oauth/second-factor",
            "/forgot-password",
        ] {
            let response = open(
                &active.state,
                path,
                "universus_token=expired; universus_refresh=old",
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
        assert!(active.renewed.lock().unwrap().is_empty());
        active.server.abort();
        for status in [StatusCode::UNAUTHORIZED, StatusCode::SERVICE_UNAVAILABLE] {
            let rejected = gateway((status, serde_json::Value::Null), status).await;
            assert_eq!(
                open(&rejected.state, "/login", &cookie).await.status(),
                StatusCode::OK
            );
            let public = open(&rejected.state, "/register", "universus_refresh=old").await;
            assert_eq!(public.status(), StatusCode::OK);
            assert_eq!(
                set_cookies(&public).is_empty(),
                status == StatusCode::SERVICE_UNAVAILABLE
            );
            rejected.server.abort();
        }
    }

    #[tokio::test]
    async fn a_public_entry_renews_and_validates_before_redirecting() {
        let active = gateway(live("player"), StatusCode::OK).await;
        let old = &format!(
            "universus_token={}; universus_refresh=old",
            session_token(-900)
        );
        let result = open(&active.state, "/login?next=%2Ffleet", old).await;
        assert_eq!(result.status(), StatusCode::SEE_OTHER);
        assert_eq!(result.headers()["location"], "/fleet");
        assert!(set_cookies(&result)[1].starts_with("universus_refresh=renewed0;"));
        assert_eq!(*active.renewed.lock().unwrap(), ["old"]);
        active.server.abort();
        let revoked = gateway(
            (StatusCode::UNAUTHORIZED, serde_json::Value::Null),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            open(&revoked.state, "/", old).await.status(),
            StatusCode::OK
        );
        revoked.server.abort();
    }

    #[tokio::test]
    async fn an_expired_token_is_renewed_once_for_parallel_requests() {
        let gateway = gateway(live("player"), StatusCode::OK).await;
        let cookies = "theme=dark; universus_refresh=old";
        let (page, first, second) = tokio::join!(
            open(&gateway.state, "/overview", cookies),
            open(&gateway.state, "/game-api/api/echo", cookies),
            open(&gateway.state, "/game-api/api/echo", cookies),
        );
        assert_eq!(*gateway.renewed.lock().unwrap(), ["old"]);
        for response in [page, first, second] {
            assert_eq!(response.status(), StatusCode::OK);
            let set = set_cookies(&response);
            assert!(set[0].starts_with("universus_token=ey"), "{set:?}");
            assert!(set[1].starts_with("universus_refresh=renewed0;"), "{set:?}");
            for name in [ACCESS_TOKEN_HEADER, REFRESH_TOKEN_HEADER] {
                assert!(response.headers().get(name).is_none());
            }
        }
        // A token that is still good is left alone.
        let fresh = format!(
            "universus_token={}; universus_refresh=x",
            session_token(900)
        );
        let response = open(&gateway.state, "/game-api/api/echo", &fresh).await;
        assert!(set_cookies(&response).is_empty());
        assert_eq!(*gateway.renewed.lock().unwrap(), ["old"]);
        gateway.server.abort();
    }

    #[tokio::test]
    async fn a_refused_renewal_signs_out_and_an_outage_does_not() {
        let refusing = gateway(live("player"), StatusCode::UNAUTHORIZED).await;
        let response = open(&refusing.state, "/overview", "universus_refresh=old").await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response.headers()["location"],
            "/login?ended=1&next=%2Foverview"
        );
        assert!(set_cookies(&response)[1].starts_with("universus_refresh=;"));
        refusing.server.abort();

        let failing = gateway(live("player"), StatusCode::SERVICE_UNAVAILABLE).await;
        let response = open(&failing.state, "/overview", "universus_refresh=old").await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(set_cookies(&response).is_empty());
        failing.server.abort();
    }

    #[tokio::test]
    async fn the_gateway_is_told_the_real_client_address() {
        let gateway = gateway(live("player"), StatusCode::OK).await;
        for (proxies, forwarded, expected) in [
            // The peer is the browser: whatever it claims is replaced.
            ("", "1.1.1.1", "10.0.0.2"),
            ("10.0.0.9", "1.1.1.1", "10.0.0.2"),
            // The peer is the configured proxy, which appended what it saw.
            ("10.0.0.2", "1.1.1.1, 203.0.113.9", "203.0.113.9"),
        ] {
            let mut state = gateway.state.clone();
            state.trusted_proxies = platform_auth::TrustedProxies::parse(proxies).unwrap();
            let mut request = Request::get("/game-api/api/echo")
                .header(FORWARDED_FOR_HEADER, forwarded)
                .body(Body::empty())
                .unwrap();
            request
                .extensions_mut()
                .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 2], 50_000))));
            crate::build_router_with_state(state)
                .oneshot(request)
                .await
                .unwrap();
            let seen = gateway.seen_address.lock().unwrap().pop();
            assert_eq!(seen.as_deref(), Some(expected), "{proxies:?}");
        }
        gateway.server.abort();
    }

    #[tokio::test]
    async fn cookie_token_allows_protected_page_navigation() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/overview")
                    .header("Cookie", format!("universus_token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
    }
}
