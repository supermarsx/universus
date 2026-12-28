//! Same-origin bridge from the browser to the API and realtime gateways.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Extension, OriginalUri, Path};
use axum::http::{
    header::{
        ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE,
        COOKIE, HOST, ORIGIN, PRAGMA, RETRY_AFTER, UPGRADE, USER_AGENT,
    },
    HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode,
};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::provider_sign_in;
use crate::session::{
    add_cookies, bearer_value, client_address, expired_session_cookies,
    session_cookies_for_response,
};
use crate::{page_changes, static_files, AppState};

/// How long an API request may take. The browser waits a little longer, so
/// that it gets this answer rather than its own.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Exports can be large.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

const PRIZE_HEADER: &str = "x-universus-prize-proof";
const PRIZE_COOKIE: &str = "universus_prize";
const PRIVACY_DELIVERY_TOKEN_HEADER: &str = "x-privacy-delivery-token";

/// With the id of the request that this one is made for, so that the logs of all
/// services can be read together.
pub(crate) fn traced(request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    match platform_observability::http::request_id() {
        Some(id) => request.header(platform_observability::http::REQUEST_ID_HEADER, id),
        None => request,
    }
}

/// Requests that do not come from our pages: mail programs unsubscribe with one
/// click, and providers send reports. They need no `Origin`, and in return a
/// session has no effect on them; each checks a token or signature of its own.
/// Exact methods and paths only. Payment webhooks belong here too.
const SIGNED_ROUTES: &[(Method, &str)] = &[
    (Method::POST, "api/communications/unsubscribe"),
    (Method::POST, "api/webhooks/email"),
    (Method::POST, "api/webhooks/sms"),
    (Method::POST, "api/webhooks/payments/stripe"),
    (Method::POST, "api/webhooks/payments/stripe-funding"),
    (Method::POST, "api/webhooks/payments/paypal"),
    (Method::POST, "api/webhooks/payments/adyen"),
    (Method::POST, "api/webhooks/payments/mollie"),
];
const MAX_SIGNED_BODY: usize = 16 * 1024;
/// Notices of payment gateways hold a whole order.
const MAX_PAYMENT_NOTICE: usize = 1024 * 1024;
const SIGNATURE_HEADERS: [&str; 8] = [
    "x-universus-signature",
    "x-twilio-signature",
    "stripe-signature",
    "paypal-auth-algo",
    "paypal-cert-url",
    "paypal-transmission-id",
    "paypal-transmission-sig",
    "paypal-transmission-time",
];
/// Adyen signs in with a name and password as well.
const ADYEN_ROUTE: &str = "api/webhooks/payments/adyen";

fn max_signed_body(path: &str) -> usize {
    if path.starts_with("api/webhooks/payments/") {
        MAX_PAYMENT_NOTICE
    } else {
        MAX_SIGNED_BODY
    }
}

fn is_signed_route(method: &Method, path: &str) -> bool {
    SIGNED_ROUTES
        .iter()
        .any(|(allowed, route)| allowed == method && *route == path)
}

/// Relays the gateway's existing `/api/*` contract through the frontend
/// origin. This lets the server-rendered UI work in browsers without a broad
/// CORS policy and keeps the upstream host out of client-side configuration.
pub(crate) async fn gateway_proxy_handler(
    Path(path): Path<String>,
    OriginalUri(uri): OriginalUri,
    Extension(state): Extension<Arc<AppState>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if path != "health" && path != "ready" && !path.starts_with("api/") {
        return proxy_error(StatusCode::NOT_FOUND, "Gateway path is not available");
    }
    // This site renews sessions itself. Browsers never hold a refresh token
    // that their scripts could send.
    if path == "api/auth/refresh" {
        return proxy_error(StatusCode::NOT_FOUND, "Gateway path is not available");
    }
    if path.split('/').any(|segment| segment == "..") {
        return proxy_error(StatusCode::BAD_REQUEST, "Invalid gateway path");
    }
    if !matches!(
        method,
        Method::GET | Method::HEAD | Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) {
        return proxy_error(StatusCode::METHOD_NOT_ALLOWED, "Method is not supported");
    }
    let signed = is_signed_route(&method, &path);
    if signed && body.len() > max_signed_body(&path) {
        return proxy_error(StatusCode::PAYLOAD_TOO_LARGE, "The request is too large");
    }
    if !signed && !mutation_origin_allowed(&method, &headers, state.secure_cookies) {
        return proxy_error(
            StatusCode::FORBIDDEN,
            "Cross-origin API mutations are not allowed",
        );
    }

    let mut upstream_url = format!("{}/{}", state.api_gateway_url, path);
    if let Some(query) = uri.query() {
        upstream_url.push('?');
        upstream_url.push_str(query);
    }

    let upstream_method = match reqwest::Method::from_bytes(method.as_str().as_bytes()) {
        Ok(method) => method,
        Err(_) => return proxy_error(StatusCode::METHOD_NOT_ALLOWED, "Invalid method"),
    };
    let is_download = path.starts_with("api/privacy/requests/") && path.ends_with("/download");
    let mut request = state
        .http_client
        .request(upstream_method, upstream_url)
        .timeout(if is_download {
            DOWNLOAD_TIMEOUT
        } else {
            REQUEST_TIMEOUT
        });
    request = traced(request);
    // Replaces whatever the browser sent, so the gateway can rely on it.
    if let Some(client) = client_address(&state, peer.as_ref(), &headers).await {
        request = request.header(platform_auth::FORWARDED_FOR_HEADER, client.to_string());
    }
    // For the player's own list of sessions; nothing else needs to know it.
    if path.starts_with("api/auth/") {
        if let Some(value) = headers.get(USER_AGENT) {
            request = request.header(reqwest::header::USER_AGENT, value.as_bytes());
        }
    }
    if let Some(value) = headers.get(ACCEPT).and_then(|value| value.to_str().ok()) {
        request = request.header(reqwest::header::ACCEPT, value);
    }
    if let Some(value) = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    {
        request = request.header(reqwest::header::CONTENT_TYPE, value);
    }
    if is_download {
        if let Some(value) = headers
            .get(PRIVACY_DELIVERY_TOKEN_HEADER)
            .and_then(|value| value.to_str().ok())
        {
            request = request.header(PRIVACY_DELIVERY_TOKEN_HEADER, value);
        }
    }
    if path == "api/communications/unsubscribe" {
        if let Some(value) = headers.get(ACCEPT_LANGUAGE) {
            request = request.header(reqwest::header::ACCEPT_LANGUAGE, value.as_bytes());
        }
    }
    let bearer = if signed {
        for name in SIGNATURE_HEADERS {
            if let Some(value) = headers.get(name) {
                request = request.header(name, value.as_bytes());
            }
        }
        if path == ADYEN_ROUTE {
            if let Some(value) = headers.get(AUTHORIZATION) {
                request = request.header(reqwest::header::AUTHORIZATION, value.as_bytes());
            }
        }
        None
    } else {
        bearer_value(&headers).map(str::to_string)
    };
    if let Some(value) = bearer.as_deref() {
        request = request.bearer_auth(value);
    }
    if matches!(
        path.as_str(),
        "api/achievements/prizes" | "api/achievements/prizes/transfer"
    ) {
        if let Some(proof) = headers
            .get(COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|cookies| platform_auth::cookie_value(cookies, PRIZE_COOKIE))
        {
            request = request.header(PRIZE_HEADER, proof);
        }
    }
    // The secret of a sign-in at a provider goes between cookie and header.
    if let Some(secret) = provider_sign_in::secret_for(&path, &headers) {
        request = request.header(platform_auth::SIGN_IN_BROWSER_HEADER, secret);
    }
    if !body.is_empty() {
        request = request.body(body);
    }

    let upstream = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            let mut response = upstream_failure(&error);
            // The query of an address may hold the code of a link.
            tracing::warn!(error = %error.without_url(), "api gateway proxy request failed");
            if path == "api/auth/logout" {
                add_cookies(&mut response, expired_session_cookies(state.secure_cookies));
            }
            return response;
        }
    };
    let status = status_of(&upstream);
    let upstream_headers = upstream.headers().clone();
    let bytes = match upstream.bytes().await {
        Ok(bytes) => bytes,
        Err(error) => {
            let failure = upstream_failure(&error);
            tracing::warn!(error = %error.without_url(), "api gateway proxy response failed");
            return failure;
        }
    };

    let session_cookies = session_cookies_for_response(
        &path,
        &upstream_headers,
        bytes.as_ref(),
        state.secure_cookies,
    );
    let is_json = upstream_headers
        .get(reqwest::header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    let mut response = match page_changes::pack_answer(&path, &headers, is_json, &bytes) {
        Some(packed) => (status, page_changes::packed(packed)).into_response(),
        None => (status, bytes.to_vec()).into_response(),
    };
    // An open page learns here that the site has another version (UIX-017).
    response.headers_mut().insert(
        "x-site-version",
        HeaderValue::from_static(&static_files::VERSION),
    );
    for name in [
        CONTENT_TYPE,
        CACHE_CONTROL,
        PRAGMA,
        CONTENT_DISPOSITION,
        RETRY_AFTER,
    ] {
        if let Some(value) = upstream_headers
            .get(name.as_str())
            .and_then(|value| HeaderValue::from_bytes(value.as_bytes()).ok())
        {
            response.headers_mut().insert(name, value);
        }
    }
    add_cookies(&mut response, session_cookies);
    if matches!(
        path.as_str(),
        "api/achievements/prizes/prepare" | "api/achievements/prizes/transfer"
    ) {
        if let Some(value) = upstream_headers
            .get(PRIZE_HEADER)
            .and_then(|v| v.to_str().ok())
            .filter(|s| {
                s.len() <= 60
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            })
        {
            let age = if value.is_empty() { 0 } else { 600 };
            let proof = crate::session::cookie(PRIZE_COOKIE, value, age, state.secure_cookies)
                .replace("Path=/;", "Path=/game-api/api/achievements/prizes;")
                .replace("SameSite=Lax", "SameSite=Strict");
            add_cookies(&mut response, [proof]);
        }
    }
    add_cookies(
        &mut response,
        provider_sign_in::cookie_from(&upstream_headers, state.secure_cookies),
    );
    response
}

pub(crate) fn mutation_origin_allowed(
    method: &Method,
    headers: &HeaderMap,
    secure_cookies: bool,
) -> bool {
    if matches!(*method, Method::GET | Method::HEAD) {
        return true;
    }

    let fetch_site = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok());
    if fetch_site.is_some_and(|value| value.eq_ignore_ascii_case("cross-site")) {
        return false;
    }

    let Some(origin) = headers.get(ORIGIN).and_then(|value| value.to_str().ok()) else {
        // Cookie-backed mutations and anonymous auth submissions must prove
        // browser same-origin. Non-browser clients may omit Origin only when
        // they use an explicit Authorization header and no session cookie.
        return fetch_site.is_some_and(|value| value.eq_ignore_ascii_case("same-origin"))
            || (headers.contains_key(AUTHORIZATION) && !headers.contains_key(COOKIE));
    };
    let Some(host) = headers.get(HOST).and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| matches!(*value, "http" | "https"))
        .unwrap_or(if secure_cookies { "https" } else { "http" });
    let Ok(origin) = reqwest::Url::parse(origin) else {
        return false;
    };
    let Ok(expected) = reqwest::Url::parse(&format!("{scheme}://{host}/")) else {
        return false;
    };

    origin.scheme() == expected.scheme()
        && origin
            .host_str()
            .zip(expected.host_str())
            .is_some_and(|(actual, expected)| actual.eq_ignore_ascii_case(expected))
        && origin.port_or_known_default() == expected.port_or_known_default()
}

/// The HTTP client is on a newer http crate than the server.
pub(crate) fn status_of(upstream: &reqwest::Response) -> StatusCode {
    StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY)
}

/// A change may have been made although no answer came, so a timeout has a
/// code of its own.
pub(crate) fn upstream_failure(error: &reqwest::Error) -> Response {
    if error.is_timeout() && !error.is_connect() {
        coded_error(
            StatusCode::GATEWAY_TIMEOUT,
            "gateway_timeout",
            "The game API did not answer in time",
        )
    } else {
        coded_error(
            StatusCode::BAD_GATEWAY,
            "gateway_unavailable",
            "The game API is temporarily unavailable",
        )
    }
}

fn coded_error(status: StatusCode, code: &str, message: &str) -> Response {
    let body = serde_json::json!({ "success": false, "code": code, "error": message });
    (status, Json(body)).into_response()
}

pub(crate) fn proxy_error(status: StatusCode, message: &str) -> Response {
    coded_error(status, "request_refused", message)
}

/// Relays the browser's WebSocket to the realtime gateway. The two sides speak
/// to each other directly; this site only opens the way. The session goes
/// along as a header, because the gateway may be on another host.
pub(crate) async fn realtime_handler(
    Extension(state): Extension<Arc<AppState>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    mut request: Request<Body>,
) -> Response {
    let headers = request.headers().clone();
    let headers = &headers;
    let is_websocket = headers
        .get(UPGRADE)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"));
    if !is_websocket {
        return proxy_error(StatusCode::UPGRADE_REQUIRED, "Open a WebSocket here");
    }
    // Browsers send cookies along whichever site opens the socket.
    if !mutation_origin_allowed(&Method::POST, headers, state.secure_cookies) {
        return proxy_error(
            StatusCode::FORBIDDEN,
            "Cross-origin connections are not allowed",
        );
    }
    let Some(token) = bearer_value(headers) else {
        return proxy_error(StatusCode::UNAUTHORIZED, "Unauthorized");
    };

    let mut upstream = state
        .http_client
        .get(format!("{}/ws", state.realtime_gateway_url))
        .bearer_auth(token)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket");
    upstream = traced(upstream);
    for name in ["sec-websocket-key", "sec-websocket-version"] {
        if let Some(value) = headers.get(name).and_then(|value| value.to_str().ok()) {
            upstream = upstream.header(name, value);
        }
    }
    if let Some(client) = client_address(&state, peer.as_ref(), headers).await {
        upstream = upstream.header(platform_auth::FORWARDED_FOR_HEADER, client.to_string());
    }

    // The limit is for the handshake only; the connection itself stays open.
    let upstream = match tokio::time::timeout(REQUEST_TIMEOUT, upstream.send()).await {
        Ok(Ok(upstream)) => upstream,
        Ok(Err(error)) => {
            let failure = upstream_failure(&error);
            tracing::warn!(error = %error.without_url(), "realtime gateway cannot be reached");
            return failure;
        }
        Err(_) => {
            return coded_error(
                StatusCode::GATEWAY_TIMEOUT,
                "gateway_timeout",
                "The realtime gateway did not answer in time",
            )
        }
    };
    let status = status_of(&upstream);
    if status != StatusCode::SWITCHING_PROTOCOLS {
        let status = if status.is_client_error() || status.is_server_error() {
            status
        } else {
            StatusCode::BAD_GATEWAY
        };
        return proxy_error(status, "The realtime gateway refused the connection");
    }
    let Some(accept) = upstream
        .headers()
        .get("sec-websocket-accept")
        .and_then(|value| HeaderValue::from_bytes(value.as_bytes()).ok())
    else {
        return proxy_error(StatusCode::BAD_GATEWAY, "Invalid realtime handshake");
    };

    let browser = hyper::upgrade::on(&mut request);
    tokio::spawn(async move {
        let (Ok(mut browser), Ok(mut upstream)) = tokio::join!(browser, upstream.upgrade()) else {
            tracing::debug!("a realtime connection ended during its handshake");
            return;
        };
        // An error here is a browser that went away.
        if let Err(error) = tokio::io::copy_bidirectional(&mut browser, &mut upstream).await {
            tracing::debug!(%error, "realtime connection ended");
        }
    });

    let mut response = StatusCode::SWITCHING_PROTOCOLS.into_response();
    let answer = response.headers_mut();
    answer.insert(
        axum::http::header::CONNECTION,
        HeaderValue::from_static("Upgrade"),
    );
    answer.insert(UPGRADE, HeaderValue::from_static("websocket"));
    answer.insert(HeaderName::from_static("sec-websocket-accept"), accept);
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_router_with_state;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{header::SET_COOKIE, Request};
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    #[tokio::test]
    async fn logout_route_expires_cookie_even_when_gateway_is_offline() {
        let mut state = test_state();
        state.api_gateway_url = NO_GATEWAY.to_string();
        let app = build_router_with_state(state);
        let resp = app
            .oneshot(
                Request::post("/game-api/api/auth/logout")
                    .header("Host", "universus.test")
                    .header("Origin", "http://universus.test")
                    .header("Sec-Fetch-Site", "same-origin")
                    .header(
                        "Cookie",
                        "universus_token=signed.jwt.token; universus_refresh=r",
                    )
                    .header("Content-Type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
        // Two tokens and the end of the session.
        assert_eq!(resp.headers().get_all(SET_COOKIE).iter().count(), 3);
        for cookie in resp.headers().get_all(SET_COOKIE) {
            assert!(cookie.to_str().unwrap().contains("Max-Age=0"));
        }
        let cookie = resp
            .headers()
            .get(SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .expect("logout clears cookie even during upstream outage");
        assert!(cookie.contains("universus_token=;"));
        assert!(cookie.contains("Max-Age=0"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
    }

    /// A gateway that answers with the method, path and credentials it got.
    async fn echoing_gateway() -> String {
        let app = Router::new().fallback(|request: Request<Body>| async move {
            let header = |name: &str| {
                request
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("none")
                    .to_string()
            };
            format!(
                "{} {} authorization={} cookie={} signature={}",
                request.method(),
                request.uri(),
                header("authorization"),
                header("cookie"),
                header("x-twilio-signature"),
            )
        });
        let server = axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(app.into_make_service());
        let address = server.local_addr();
        tokio::spawn(server);
        format!("http://{address}")
    }

    #[tokio::test]
    async fn prize_cookie_bridges_only_the_prize_routes_without_exposing_the_proof() {
        let gateway = Router::new().fallback(|request: Request<Body>| async move {
            let proof = request
                .headers()
                .get(PRIZE_HEADER)
                .cloned()
                .unwrap_or_else(|| HeaderValue::from_static("none"));
            (
                [(PRIZE_HEADER, "2.example")],
                proof.to_str().unwrap().to_string(),
            )
        });
        let server =
            axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(gateway.into_make_service());
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", server.local_addr());
        tokio::spawn(server);
        let app = build_router_with_state(state);
        for (path, expected, sets_cookie) in [
            ("achievements/prizes/prepare", "none", true),
            ("achievements/prizes", "2.example", false),
            ("achievements/prizes/transfer", "2.example", true),
            ("achievements/ladders", "none", false),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(if sets_cookie { "POST" } else { "GET" })
                        .uri(format!("/game-api/api/{path}"))
                        .header("Host", "universus.test")
                        .header("Origin", "http://universus.test")
                        .header("Cookie", "universus_prize=2.example")
                        .header(PRIZE_HEADER, "injected")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert!(!response.headers().contains_key(PRIZE_HEADER));
            assert_eq!(response.headers().contains_key(SET_COOKIE), sets_cookie);
            if sets_cookie {
                let set = response.headers()[SET_COOKIE].to_str().unwrap();
                for attr in [
                    "HttpOnly",
                    "SameSite=Strict",
                    "Max-Age=600",
                    "Path=/game-api/api/achievements/prizes;",
                ] {
                    assert!(set.contains(attr), "{set}");
                }
            }
            let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
            assert_eq!(String::from_utf8_lossy(&bytes), expected, "{path}");
        }
    }

    #[tokio::test]
    async fn signed_routes_need_no_origin_and_ignore_a_session() {
        let mut state = test_state();
        state.api_gateway_url = echoing_gateway().await;
        let app = build_router_with_state(state);
        let send = |method: &'static str, path: &'static str, body: Body| {
            app.clone().oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("/game-api/{path}?token=t"))
                    .header("Host", "universus.test")
                    .header("Cookie", "universus_token=signed.jwt.token")
                    .header("X-Twilio-Signature", "sig")
                    .body(body)
                    .unwrap(),
            )
        };
        for (method, path) in SIGNED_ROUTES {
            let answer = send("POST", path, Body::from("a=b")).await.unwrap();
            assert_eq!(answer.status(), StatusCode::OK, "{method} {path}");
            let text = hyper::body::to_bytes(answer.into_body()).await.unwrap();
            assert_eq!(
                String::from_utf8_lossy(&text),
                format!("POST /{path}?token=t authorization=none cookie=none signature=sig")
            );
            let large = Body::from(vec![b'a'; max_signed_body(path) + 1]);
            let refused = send("POST", path, large).await.unwrap();
            assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
        }
        // Nothing beside them, below them or with another method.
        for (method, path) in [
            ("DELETE", "api/communications/unsubscribe"),
            ("PUT", "api/webhooks/email"),
            ("POST", "api/webhooks/email/"),
            ("POST", "api/webhooks/email/more"),
            ("POST", "api/webhooks"),
            ("POST", "api/webhooks/other"),
            ("POST", "api/webhooks/payments"),
            ("POST", "api/webhooks/payments/other"),
            ("POST", "api/webhooks/payments/stripe/more"),
            ("POST", "api/payments/orders"),
            ("POST", "api/communications/unsubscribe2"),
            ("POST", "api/account/phone"),
            ("DELETE", "api/account/phone"),
        ] {
            let answer = send(method, path, Body::empty()).await.unwrap();
            assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{method} {path}");
        }
    }

    #[tokio::test]
    async fn payment_notices_keep_their_signature() {
        let gateway = Router::new().fallback(|request: Request<Body>| async move {
            let mut names: Vec<_> = request
                .headers()
                .iter()
                .filter(|(_, value)| value.as_bytes() == b"proof")
                .map(|(name, _)| name.to_string())
                .collect();
            names.sort();
            names.join(" ")
        });
        let server =
            axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(gateway.into_make_service());
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", server.local_addr());
        tokio::spawn(server);
        let app = build_router_with_state(state);
        for (path, expected) in [("stripe", ""), ("adyen", "authorization ")] {
            let mut request = Request::post(format!("/game-api/api/webhooks/payments/{path}"))
                .header("Host", "universus.test")
                .header("Authorization", "proof")
                .header("X-Other", "proof");
            for name in &SIGNATURE_HEADERS[2..] {
                request = request.header(*name, "proof");
            }
            let answer = app
                .clone()
                .oneshot(request.body(Body::from("{}")).unwrap())
                .await
                .unwrap();
            assert_eq!(answer.status(), StatusCode::OK);
            let text = hyper::body::to_bytes(answer.into_body()).await.unwrap();
            assert_eq!(
                String::from_utf8_lossy(&text),
                format!(
                    "{expected}paypal-auth-algo paypal-cert-url paypal-transmission-id \
                     paypal-transmission-sig paypal-transmission-time stripe-signature"
                )
            );
        }
    }

    #[tokio::test]
    async fn gateway_bridge_rejects_cross_origin_auth_and_game_mutations() {
        let app = test_router();
        for path in [
            "/game-api/api/auth/login",
            "/game-api/api/auth/register",
            "/game-api/api/auth/logout",
            "/game-api/api/fleet/send",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::post(path)
                        .header("Host", "universus.test")
                        .header("Origin", "https://attacker.example")
                        .header("Sec-Fetch-Site", "cross-site")
                        .header("Content-Type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
            assert!(response.headers().get(SET_COOKIE).is_none(), "{path}");
        }
    }

    #[tokio::test]
    async fn gateway_bridge_rejects_cookie_mutation_without_origin_proof() {
        let response = test_router()
            .oneshot(
                Request::post("/game-api/api/auth/logout")
                    .header("Host", "universus.test")
                    .header("Cookie", "universus_token=signed.jwt.token")
                    .header("Content-Type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(response.headers().get(SET_COOKIE).is_none());
    }

    #[tokio::test]
    async fn gateway_bridge_keeps_cross_origin_safe_reads_unblocked() {
        let mut state = test_state();
        state.api_gateway_url = NO_GATEWAY.to_string();
        let response = build_router_with_state(state)
            .oneshot(
                Request::get("/game-api/health")
                    .header("Host", "universus.test")
                    .header("Origin", "https://attacker.example")
                    .header("Sec-Fetch-Site", "cross-site")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    }

    #[tokio::test]
    async fn only_sign_in_routes_learn_the_browser() {
        async fn echo(headers: HeaderMap) -> String {
            let agent = headers.get(USER_AGENT).map(|value| value.to_str().unwrap());
            agent.unwrap_or("none").to_string()
        }
        let upstream = Router::new()
            .route("/api/auth/options", get(echo))
            .route("/api/planets", get(echo));
        let server =
            axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(upstream.into_make_service());
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", server.local_addr());
        let server = tokio::spawn(async move {
            let _ = server.await;
        });
        let app = build_router_with_state(state);
        for (path, seen) in [("auth/options", "Firefox/140.0"), ("planets", "none")] {
            let response = app
                .clone()
                .oneshot(
                    Request::get(format!("/game-api/api/{path}"))
                        .header(USER_AGENT, "Firefox/140.0")
                        .header(COOKIE, format!("universus_token={}", user_token()))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            assert_eq!(body, seen, "{path}");
        }
        server.abort();
    }

    #[tokio::test]
    async fn gateway_bridge_preserves_privacy_no_store_headers() {
        let upstream = Router::new().route(
            "/api/privacy/requests",
            get(|| async {
                (
                    [(CACHE_CONTROL, "no-store, max-age=0"), (PRAGMA, "no-cache")],
                    Json(serde_json::json!({"success": true, "data": []})),
                )
            }),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(upstream.into_make_service());
        let server = tokio::spawn(async move {
            let _ = server.await;
        });
        let mut state = test_state();
        state.api_gateway_url = format!("http://{address}");
        let response = build_router_with_state(state)
            .oneshot(
                Request::get("/game-api/api/privacy/requests")
                    .header(COOKIE, format!("universus_token={}", user_token()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(CACHE_CONTROL).unwrap(),
            "no-store, max-age=0"
        );
        assert_eq!(response.headers().get(PRAGMA).unwrap(), "no-cache");
        server.abort();
    }

    #[tokio::test]
    async fn gateway_bridge_preserves_private_delivery_header_and_attachment_metadata() {
        let upstream = Router::new().route(
            "/api/privacy/requests/77/download",
            axum::routing::post(|headers: HeaderMap| async move {
                assert_eq!(
                    headers
                        .get(PRIVACY_DELIVERY_TOKEN_HEADER)
                        .and_then(|value| value.to_str().ok()),
                    Some("one-time-test-token")
                );
                (
                    [
                        (CACHE_CONTROL, "no-store, max-age=0"),
                        (PRAGMA, "no-cache"),
                        (
                            CONTENT_DISPOSITION,
                            "attachment; filename=\"universus-data-export-77.json\"",
                        ),
                    ],
                    [(CONTENT_TYPE, "application/json")],
                    "{\"schemaVersion\":1}",
                )
            }),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(upstream.into_make_service());
        let server = tokio::spawn(async move {
            let _ = server.await;
        });
        let mut state = test_state();
        state.api_gateway_url = format!("http://{address}");
        let response = build_router_with_state(state)
            .oneshot(
                Request::post("/game-api/api/privacy/requests/77/download")
                    .header(HOST, "universus.test")
                    .header(ORIGIN, "http://universus.test")
                    .header("Sec-Fetch-Site", "same-origin")
                    .header(COOKIE, format!("universus_token={}", user_token()))
                    .header(PRIVACY_DELIVERY_TOKEN_HEADER, "one-time-test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(CONTENT_DISPOSITION).unwrap(),
            "attachment; filename=\"universus-data-export-77.json\""
        );
        assert_eq!(
            response.headers().get(CACHE_CONTROL).unwrap(),
            "no-store, max-age=0"
        );
        server.abort();
    }

    #[tokio::test]
    async fn login_tokens_become_cookies_and_reach_no_script() {
        let upstream = Router::new().route(
            "/api/auth/login",
            axum::routing::post(|| async {
                (
                    [
                        (platform_auth::ACCESS_TOKEN_HEADER, "signed.jwt.token"),
                        (platform_auth::REFRESH_TOKEN_HEADER, "opaque-refresh"),
                    ],
                    Json(serde_json::json!({"success": true, "data": {
                        "sessionId": "s", "refreshExpiresInSeconds": 600
                    }})),
                )
            }),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(upstream.into_make_service());
        let server = tokio::spawn(async move {
            let _ = server.await;
        });
        let mut state = test_state();
        state.api_gateway_url = format!("http://{address}");
        let app = build_router_with_state(state);
        let post = |path: &str| {
            Request::post(path)
                .header(HOST, "universus.test")
                .header(ORIGIN, "http://universus.test")
                .body(Body::from("{}"))
                .unwrap()
        };
        let response = app
            .clone()
            .oneshot(post("/game-api/api/auth/login"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers().clone();
        assert!(headers.get(platform_auth::ACCESS_TOKEN_HEADER).is_none());
        assert!(headers.get(platform_auth::REFRESH_TOKEN_HEADER).is_none());
        // Scripts may read the end of the session, but no token.
        let cookies: Vec<_> = headers
            .get_all(SET_COOKIE)
            .iter()
            .map(|cookie| cookie.to_str().unwrap())
            .collect();
        assert_eq!(cookies.len(), 3);
        for cookie in cookies {
            assert_ne!(
                cookie.contains("HttpOnly"),
                cookie.starts_with("universus_session_ends="),
                "{cookie}"
            );
        }
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(!body.contains("signed.jwt.token") && !body.contains("opaque-refresh"));

        let refresh = app
            .oneshot(post("/game-api/api/auth/refresh"))
            .await
            .unwrap();
        assert_eq!(refresh.status(), StatusCode::NOT_FOUND);
        server.abort();
    }

    #[tokio::test]
    async fn gateway_bridge_rejects_non_api_paths_without_network_access() {
        let app = test_router();
        let resp = app
            .oneshot(
                Request::get("/game-api/internal/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }
}
