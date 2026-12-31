//! Operator branding is cached per router. A missing gateway leaves the default shell intact.
use crate::{brand, AppState};
use axum::{
    body::Body,
    extract::Extension,
    http::{
        header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE},
        Request,
    },
    middleware::Next,
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Style {
    #[serde(skip)]
    images: std::collections::HashMap<String, (&'static str, Vec<u8>)>,
    blocks: Vec<serde_json::Value>,
    cache_seconds: Option<u64>,
    name: String,
    logo: String,
    accent: String,
    theme: String,
    css: String,
    js: String,
}

type CachedStyle = Option<(Instant, Arc<Style>)>;

#[derive(Clone, Default)]
pub(crate) struct Cache(Arc<Mutex<CachedStyle>>);
impl Cache {
    async fn load(&self, state: &AppState) -> Arc<Style> {
        let mut slot = self.0.lock().await;
        if let Some((until, style)) = &*slot {
            if *until > Instant::now() {
                return style.clone();
            }
        }
        let response = state
            .http_client
            .get(format!("{}/api/branding", state.api_gateway_url))
            .timeout(Duration::from_millis(650))
            .send()
            .await;
        #[derive(Deserialize)]
        struct Answer {
            data: Style,
        }
        let value = match response {
            Ok(r) if r.status().is_success() => r.json::<Answer>().await.ok(),
            _ => None,
        };
        let ttl = value
            .as_ref()
            .map_or(5, |v| v.data.cache_seconds.unwrap_or(20).min(900));
        let mut data = value.map(|v| v.data).unwrap_or_default();
        data.logo = raster(&data.logo, &mut data.images);
        for block in &mut data.blocks {
            if let Some(raw) = block["image"].as_str() {
                block["image"] = raster(raw, &mut data.images).into();
            }
        }
        let style = Arc::new(data);
        *slot = Some((Instant::now() + Duration::from_secs(ttl), style.clone()));
        style
    }
}

// Keep the self-only image CSP even when the editor accepts inline uploads.
fn raster(
    raw: &str,
    images: &mut std::collections::HashMap<String, (&'static str, Vec<u8>)>,
) -> String {
    use base64::Engine;
    let Some((kind, encoded)) = raw
        .strip_prefix("data:image/")
        .and_then(|v| v.split_once(";base64,"))
    else {
        return raw.to_string();
    };
    let content = match kind {
        "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return String::new(),
    };
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
        return String::new();
    };
    let digest = crate::session::mark(raw);
    let file = format!("{digest}.{kind}");
    images.insert(file.clone(), (content, bytes));
    format!("/branding/media/{file}")
}

pub(crate) async fn media(
    axum::extract::Path(file): axum::extract::Path<String>,
    Extension(cache): Extension<Cache>,
    Extension(state): Extension<Arc<AppState>>,
) -> Response {
    let style = cache.load(&state).await;
    match style.images.get(&file) {
        Some((kind, bytes)) => (
            [
                (CONTENT_TYPE, *kind),
                (CACHE_CONTROL, "public, max-age=86400, immutable"),
            ],
            bytes.clone(),
        )
            .into_response(),
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

fn asset(kind: &'static str, text: String) -> Response {
    (
        [(CONTENT_TYPE, kind), (CACHE_CONTROL, "private, no-store")],
        text,
    )
        .into_response()
}
pub(crate) async fn css(
    Extension(cache): Extension<Cache>,
    Extension(state): Extension<Arc<AppState>>,
) -> Response {
    let style = cache.load(&state).await;
    asset(
        "text/css; charset=utf-8",
        brand::css(&style.accent, &style.theme) + "\n" + &style.css,
    )
}
pub(crate) async fn js(
    Extension(cache): Extension<Cache>,
    Extension(state): Extension<Arc<AppState>>,
) -> Response {
    asset(
        "text/javascript; charset=utf-8",
        cache.load(&state).await.js.clone(),
    )
}
fn render(html: String, style: &Style) -> String {
    let game = html.contains(r#"<meta name="session-mark""#);
    let mut html = brand::apply(html, &style.name, &style.logo, &style.accent, &style.theme);
    if !style.css.is_empty() || !style.theme.is_empty() || !style.accent.is_empty() {
        // Operator overrides follow both built-in sheets and precede the player's look.
        if let Some(at) = html
            .find(crate::static_files::url("play.css"))
            .or_else(|| html.find("<link rel=\"stylesheet\""))
            .and_then(|i| html[i..].find('>').map(|j| i + j + 1))
        {
            html.insert_str(at, r#"<link rel="stylesheet" href="/branding/site.css">"#);
        }
    }
    if !style.blocks.is_empty() {
        let json = serde_json::to_string(&style.blocks).unwrap_or_default();
        html = html.replacen(
            "</head>",
            &format!(
                r#"<template id="site-content">{}</template></head>"#,
                crate::layout::escape(&json)
            ),
            1,
        );
    }
    if game && !style.js.is_empty() {
        html = html.replacen(
            "</head>",
            r#"<script defer src="/branding/site.js"></script></head>"#,
            1,
        );
    }
    html
}
pub(crate) async fn decorate(request: Request<Body>, next: Next<Body>) -> Response {
    let cache = request.extensions().get::<Cache>().cloned();
    let state = request.extensions().get::<Arc<AppState>>().cloned();
    let response = next.run(request).await;
    if !response.status().is_success()
        || !response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("text/html"))
    {
        return response;
    }
    let (Some(cache), Some(state)) = (cache, state) else {
        return response;
    };
    let style = cache.load(&state).await;
    if style.blocks.is_empty()
        && [
            &style.name,
            &style.logo,
            &style.theme,
            &style.accent,
            &style.js,
            &style.css,
        ]
        .iter()
        .all(|v| v.is_empty())
    {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = hyper::body::to_bytes(body).await else {
        return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let html = String::from_utf8_lossy(&bytes).into_owned();
    let html = if html.contains("</head>") && !html.contains(r#"<meta name="staff-view""#) {
        render(html, &style)
    } else {
        html
    };
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, Html(html).into_response().into_body())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scripts_only_on_player_pages_and_no_inline_code() {
        let style = Style {
            css: "body{}".into(),
            js: "void 0".into(),
            ..Style::default()
        };
        for game in [false, true] {
            let html = render(
                format!(
                    r#"<head><link rel="stylesheet" href="site.css">{}<link href="/look/page.css"></head>"#,
                    if game {
                        format!(
                            r#"<link rel="stylesheet" href="{}"><meta name="session-mark" content="example">"#,
                            crate::static_files::url("play.css")
                        )
                    } else {
                        String::new()
                    }
                ),
                &style,
            );
            assert_eq!(html.contains("/branding/site.js"), game);
            assert!(!html.contains("void 0"));
            let last_builtin = if game {
                crate::static_files::url("play.css")
            } else {
                "site.css"
            };
            assert!(html.find(last_builtin).unwrap() < html.find("/branding/site.css").unwrap());
            assert!(
                html.find("/branding/site.css").unwrap() < html.find("/look/page.css").unwrap()
            );
        }
    }
}
