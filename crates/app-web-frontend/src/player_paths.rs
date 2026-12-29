//! Map clean player addresses to the existing authenticated routes before
//! matching. The client uses the same patterns for links and browser history.
use std::sync::LazyLock;

use axum::body::Body;
use axum::extract::OriginalUri;
use axum::http::{Method, Request, Uri};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::Router;

static RULES: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("client/player_paths.json")).expect("player route patterns")
});

fn accepts(kind: Option<&str>, value: &str) -> bool {
    match kind {
        None => {
            !value.starts_with('0')
                && value.len() <= 19
                && value.bytes().all(|c| c.is_ascii_digit())
        }
        Some("key") => {
            value.len() <= 64
                && value.as_bytes()[0].is_ascii_lowercase()
                && value
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        }
        Some(choices) => choices.split('|').any(|allowed| value == allowed),
    }
}

fn expand(uri: &Uri) -> Option<Uri> {
    let path = uri.path();
    if !path.trim_start_matches('/').contains('/')
        || path.starts_with("/game-api/")
        || path.starts_with("/static/")
        || path.starts_with("/assets/")
    {
        return None;
    }
    RULES.iter().find_map(|&(base, pattern)| {
        let (prefix, fields) = pattern.split_once("/:")?;
        let mut values = path.strip_prefix(prefix)?.strip_prefix('/')?.split('/');
        let mut params = Vec::new();
        for field in fields.split("/:") {
            let value = values.next().filter(|s| !s.is_empty())?;
            let (name, kind) = field
                .split_once('=')
                .map_or((field, None), |(name, kind)| (name, Some(kind)));
            if !accepts(kind, value) {
                return None;
            }
            params.push(format!("{name}={value}"));
        }
        if values.next().is_some() {
            return None;
        }
        let mut query = if base == "/galaxy" && params.len() == 3 {
            format!("at={}", path.strip_prefix("/galaxy/")?.replace('/', ":"))
        } else {
            params.join("&")
        };
        if let Some(extra) = uri.query() {
            query.push('&');
            query.push_str(extra);
        }
        format!("{base}?{query}").parse().ok()
    })
}

async fn aliases(mut request: Request<Body>, next: Next<Body>) -> Response {
    if matches!(*request.method(), Method::GET | Method::HEAD) {
        if let Some(uri) = expand(request.uri()) {
            request.extensions_mut().insert(OriginalUri(uri.clone()));
            *request.uri_mut() = uri;
        }
    }
    next.run(request).await
}

pub(super) fn with_aliases(site: Router) -> Router {
    Router::new()
        .fallback_service(site)
        .layer(middleware::from_fn(aliases))
}
