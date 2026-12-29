//! Pictures of planets and moons, relayed from the API gateway.
//!
//! They need no session: the address itself is the permission. Unlike the
//! relay for the API, this one passes on how long a picture may be kept.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Path};
use axum::http::header::{ACCEPT, CACHE_CONTROL, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::proxy::traced;
use crate::AppState;

pub(crate) const ROUTE: &str = "/assets/planets/:image";

const TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) async fn planet_image(
    Path(image): Path<String>,
    Extension(state): Extension<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    if image.len() > 100 || !image.ends_with(".webp") || !image.bytes().all(plain) {
        return refusal(StatusCode::NOT_FOUND);
    }
    let mut request = state
        .http_client
        .get(format!("{}/assets/planets/{image}", state.api_gateway_url))
        .timeout(TIMEOUT);
    if let Some(accept) = headers.get(ACCEPT) {
        request = request.header("accept", accept.as_bytes());
    }
    let request = traced(request);
    let answer = async {
        let answer = request.send().await?;
        let (status, headers) = (answer.status().as_u16(), answer.headers().clone());
        Ok::<_, reqwest::Error>((status, headers, answer.bytes().await?))
    };
    let (status, upstream, bytes) = match answer.await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(error = %error.without_url(), "a planet picture could not be fetched");
            return refusal(StatusCode::BAD_GATEWAY);
        }
    };
    if status != 200 {
        return refusal(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY));
    }
    let mut response = bytes.into_response();
    for name in [
        CONTENT_TYPE,
        CACHE_CONTROL,
        VARY,
        HeaderName::from_static("x-planet-image"),
    ] {
        let value = upstream
            .get(name.as_str())
            .and_then(|value| HeaderValue::from_bytes(value.as_bytes()).ok());
        if let Some(value) = value {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

fn refusal(status: StatusCode) -> Response {
    (status, [(CACHE_CONTROL, "no-store")]).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    async fn fetch(site: &Router, path: &str) -> Response {
        let request = Request::get(path)
            .header(ACCEPT, "image/webp,*/*")
            .body(Body::empty())
            .unwrap();
        site.clone().oneshot(request).await.unwrap()
    }

    #[tokio::test]
    async fn pictures_come_from_the_gateway_with_their_lifetime() {
        let gateway = Router::new().route(
            "/assets/planets/:image",
            get(|Path(image): Path<String>, headers: HeaderMap| async move {
                if image != "drawn_-1.webp" {
                    return StatusCode::NOT_FOUND.into_response();
                }
                (
                    [
                        ("content-type", "image/webp"),
                        ("cache-control", "public, max-age=31536000, immutable"),
                        ("vary", "accept"),
                        ("x-planet-image", "own"),
                    ],
                    headers[ACCEPT].as_bytes().to_vec(),
                )
                    .into_response()
            }),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut state = AppState::new(platform_auth::AuthConfig::default());
        state.api_gateway_url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(
            axum::Server::from_tcp(listener)
                .unwrap()
                .serve(gateway.into_make_service()),
        );
        let site = crate::build_router_with_state(state);

        let picture = fetch(&site, "/assets/planets/drawn_-1.webp?drawn").await;
        assert_eq!(picture.status(), StatusCode::OK);
        assert_eq!(picture.headers()[CONTENT_TYPE], "image/webp");
        assert_eq!(
            picture.headers()[CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert_eq!(picture.headers()[VARY], "accept");
        assert_eq!(picture.headers()["x-planet-image"], "own");
        let body = hyper::body::to_bytes(picture.into_body()).await.unwrap();
        assert_eq!(body, "image/webp,*/*", "the gateway chooses the format");

        for bad in ["other.webp", "..%2f..%2fready", "drawn.png"] {
            let answer = fetch(&site, &format!("/assets/planets/{bad}")).await;
            let expected = if bad.contains("%2f") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::NOT_FOUND
            };
            assert_eq!(answer.status(), expected, "{bad}");
            assert_eq!(answer.headers()[CACHE_CONTROL], "no-store");
        }
        server.abort();

        let mut state = AppState::new(platform_auth::AuthConfig::default());
        state.api_gateway_url = "http://127.0.0.1:1".to_string();
        let site = crate::build_router_with_state(state);
        let gone = fetch(&site, "/assets/planets/drawn_-1.webp").await;
        assert_eq!(gone.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(gone.headers()[CACHE_CONTROL], "no-store");
    }
}
