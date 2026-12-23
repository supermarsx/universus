//! Relays the MCP server for players, so that AI assistants reach it under the
//! address of this site: `/mcp`, what is below it, and the two documents that
//! tell an assistant where to ask for access.
//!
//! These requests come from programs, not from our pages, so there is no
//! `Origin` to insist on. In return a session has no effect: cookies are not
//! read and not passed on, only the token that the program itself sends. The
//! MCP server checks `Origin` and `Host`, so both reach it unchanged.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Extension, OriginalUri};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use axum::routing::any;
use axum::Router;

use crate::proxy::{proxy_error, status_of, traced, upstream_failure, REQUEST_TIMEOUT};
use crate::session::client_address;
use crate::AppState;

const REQUEST_HEADERS: [HeaderName; 7] = [
    header::HOST,
    header::ORIGIN,
    header::ACCEPT,
    header::AUTHORIZATION,
    header::CONTENT_TYPE,
    header::USER_AGENT,
    HeaderName::from_static("last-event-id"),
];
const RESPONSE_HEADERS: [HeaderName; 6] = [
    header::ALLOW,
    header::CACHE_CONTROL,
    header::CONTENT_TYPE,
    header::PRAGMA,
    header::RETRY_AFTER,
    // Tells an assistant where to ask for access.
    header::WWW_AUTHENTICATE,
];

fn is_of_mcp(name: &str) -> bool {
    name.starts_with("mcp-")
}

pub(crate) fn routes() -> Router {
    [
        "/mcp",
        "/mcp/*path",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/*path",
        "/.well-known/oauth-authorization-server",
        "/.well-known/oauth-authorization-server/*path",
    ]
    .into_iter()
    .fold(Router::new(), |router, path| router.route(path, any(relay)))
}

async fn relay(
    OriginalUri(uri): OriginalUri,
    Extension(state): Extension<Arc<AppState>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(gateway) = &state.mcp_gateway_url else {
        return proxy_error(StatusCode::NOT_FOUND, "There is no MCP server here");
    };
    if !matches!(method, Method::GET | Method::POST | Method::DELETE) {
        return proxy_error(StatusCode::METHOD_NOT_ALLOWED, "Method is not supported");
    }
    // An address that is resolved further on could lead out of these paths.
    let path = uri.path().to_ascii_lowercase();
    if path.contains("..") || path.contains("%2e") || path.contains('\\') || path.contains("%5c") {
        return proxy_error(StatusCode::BAD_REQUEST, "Invalid path");
    }
    let method = match reqwest::Method::from_bytes(method.as_str().as_bytes()) {
        Ok(method) => method,
        Err(_) => return proxy_error(StatusCode::METHOD_NOT_ALLOWED, "Invalid method"),
    };
    let mut request = traced(state.http_client.request(method, format!("{gateway}{uri}")));
    for (name, value) in &headers {
        if REQUEST_HEADERS.contains(name) || is_of_mcp(name.as_str()) {
            request = request.header(name.as_str(), value.as_bytes());
        }
    }
    // Replaces whatever the program sent, so the server can rely on it.
    if let Some(client) = client_address(&state, peer.as_ref(), &headers).await {
        request = request.header(platform_auth::FORWARDED_FOR_HEADER, client.to_string());
    }
    // The limit is for the beginning of the answer, which may be a stream.
    let sent = tokio::time::timeout(REQUEST_TIMEOUT, request.body(body).send()).await;
    let mut upstream = match sent {
        Ok(Ok(upstream)) => upstream,
        Ok(Err(error)) => {
            let failure = upstream_failure(&error);
            tracing::warn!(error = %error.without_url(), "MCP server cannot be reached");
            return failure;
        }
        Err(_) => return proxy_error(StatusCode::GATEWAY_TIMEOUT, "The MCP server did not answer"),
    };
    let mut answer = HeaderMap::new();
    for (name, value) in upstream.headers() {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_str().as_bytes()),
            HeaderValue::from_bytes(value.as_bytes()),
        ) {
            if RESPONSE_HEADERS.contains(&name) || is_of_mcp(name.as_str()) {
                answer.append(name, value);
            }
        }
    }
    let status = status_of(&upstream);
    let (mut sender, body) = Body::channel();
    tokio::spawn(async move {
        loop {
            match upstream.chunk().await {
                Ok(Some(chunk)) => {
                    // An error here is a program that went away.
                    if sender.send_data(chunk).await.is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(error = %error.without_url(), "an answer of the MCP server broke off");
                    sender.abort();
                    break;
                }
            }
        }
    });
    let mut response = Response::new(axum::body::boxed(body));
    *response.status_mut() = status;
    *response.headers_mut() = answer;
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_router_with_state;
    use crate::test_support::test_state;
    use axum::http::Request;
    use tower::ServiceExt;

    /// An MCP server that answers with what it got.
    async fn site() -> Router {
        let upstream = Router::new().fallback(|request: Request<Body>| async move {
            let mut got = vec![format!("{} {}", request.method(), request.uri())];
            got.extend(request.headers().iter().filter_map(|(name, value)| {
                let kept = !matches!(name.as_str(), "content-length" | "accept");
                kept.then(|| format!("{name}={}", value.to_str().unwrap()))
            }));
            got.sort();
            (
                StatusCode::UNAUTHORIZED,
                [
                    ("www-authenticate", "Bearer resource_metadata=\"x\""),
                    ("mcp-session-id", "s"),
                    ("set-cookie", "a=b"),
                    ("access-control-allow-origin", "*"),
                ],
                got.join("\n"),
            )
        });
        let server =
            axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(upstream.into_make_service());
        let mut state = test_state();
        state.mcp_gateway_url = Some(format!("http://{}", server.local_addr()));
        tokio::spawn(server);
        build_router_with_state(state)
    }

    fn request(method: &str, path: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header("Host", "universus.test")
            .header("Origin", "https://assistant.example")
            .header("Cookie", "universus_token=signed.jwt.token")
            .header("Authorization", "Bearer umcp")
            .header("Mcp-Protocol-Version", "2026-07-28")
            .header("X-Other", "no")
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn assistants_reach_the_mcp_server_without_a_session() {
        let app = site().await;
        for (method, path) in [
            ("POST", "/mcp"),
            ("GET", "/mcp"),
            ("DELETE", "/mcp"),
            ("POST", "/mcp/oauth/token"),
            ("POST", "/mcp/oauth/register?a=b"),
            ("GET", "/.well-known/oauth-protected-resource"),
            ("GET", "/.well-known/oauth-protected-resource/mcp"),
            ("GET", "/.well-known/oauth-authorization-server"),
        ] {
            let answer = app.clone().oneshot(request(method, path)).await.unwrap();
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
            let headers = answer.headers();
            assert_eq!(
                headers["www-authenticate"],
                "Bearer resource_metadata=\"x\""
            );
            assert_eq!(headers["mcp-session-id"], "s");
            assert!(!headers.contains_key("set-cookie"));
            assert!(!headers.contains_key("access-control-allow-origin"));
            let text = hyper::body::to_bytes(answer.into_body()).await.unwrap();
            let mut expected = [
                format!("{method} {path}"),
                "authorization=Bearer umcp".into(),
                "host=universus.test".into(),
                "mcp-protocol-version=2026-07-28".into(),
                "origin=https://assistant.example".into(),
            ];
            expected.sort();
            assert_eq!(String::from_utf8_lossy(&text), expected.join("\n"));
        }
    }

    #[tokio::test]
    async fn nothing_else_is_passed_on() {
        let app = site().await;
        for (method, path, status) in [
            ("GET", "/mcp/../health", StatusCode::BAD_REQUEST),
            ("GET", "/mcp/%2e%2E/health", StatusCode::BAD_REQUEST),
            ("PUT", "/mcp", StatusCode::METHOD_NOT_ALLOWED),
            ("GET", "/mcp2", StatusCode::NOT_FOUND),
            (
                "GET",
                "/.well-known/openid-configuration",
                StatusCode::NOT_FOUND,
            ),
            ("GET", "/.well-known/oauth-other", StatusCode::NOT_FOUND),
        ] {
            let answer = app.clone().oneshot(request(method, path)).await.unwrap();
            assert_eq!(answer.status(), status, "{method} {path}");
        }
    }

    #[tokio::test]
    async fn a_site_without_an_mcp_server_says_so() {
        let mut state = test_state();
        state.mcp_gateway_url = None;
        let answer = build_router_with_state(state)
            .oneshot(request("POST", "/mcp"))
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn an_answer_arrives_while_the_server_still_writes() {
        let (mut sender, body) = Body::channel();
        let body = std::sync::Arc::new(std::sync::Mutex::new(Some(body)));
        let upstream = Router::new().fallback(move || {
            let body = body.lock().unwrap().take().unwrap();
            async move { Response::new(axum::body::boxed(body)) }
        });
        let server =
            axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(upstream.into_make_service());
        let mut state = test_state();
        state.mcp_gateway_url = Some(format!("http://{}", server.local_addr()));
        tokio::spawn(server);
        sender.send_data(Bytes::from_static(b"one")).await.unwrap();
        let answer = build_router_with_state(state)
            .oneshot(request("POST", "/mcp"))
            .await
            .unwrap();
        let mut body = answer.into_body();
        let first = axum::body::HttpBody::data(&mut body).await;
        assert_eq!(first.unwrap().unwrap(), "one");
        drop(sender);
        assert!(axum::body::HttpBody::data(&mut body).await.is_none());
    }
}
