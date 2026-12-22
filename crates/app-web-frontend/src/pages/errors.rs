//! Error pages and the notice shown where a feature is missing.

use axum::extract::OriginalUri;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

use crate::styles::CSS;

pub(crate) async fn not_found_page() -> (StatusCode, Html<String>) {
    (
        StatusCode::NOT_FOUND,
        Html(render_error_page(
            "404 — Not Found",
            "The page you requested does not exist.",
        )),
    )
}

pub(crate) async fn fallback_handler(OriginalUri(uri): OriginalUri) -> (StatusCode, Html<String>) {
    let path = uri.path().to_string();
    (
        StatusCode::NOT_FOUND,
        Html(render_error_page(
            "404 — Not Found",
            &format!("No route matches <code>{}</code>.", path),
        )),
    )
}

pub(crate) fn unauthorized_page(msg: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Html(render_error_page("401 — Unauthorized", msg)),
    )
        .into_response()
}

pub(crate) fn render_error_page(title: &str, message: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>{title} - Universus</title>
  <style>{CSS}</style>
</head>
<body>
  <header>
    <div class="header-brand"><a href="/">Universus</a></div>
  </header>
  <div class="error-page">
    <h1>{title}</h1>
    <p>{message}</p>
    <p style="margin-top:16px"><a href="/">Return to home page</a></p>
  </div>
  <footer>Universus &copy; 2026</footer>
</body>
</html>"#,
        title = title,
        message = message,
    )
}

pub(crate) fn contract_gap(title: &str, message: &str, href: &str, action: &str) -> String {
    format!(
        r#"<section class="notice-card contract-gap" role="note"><span class="eyebrow">Contract status</span><h2>{title}</h2><p>{message}</p><a class="button secondary" href="{href}">{action}</a></section>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::page_body_for;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn unknown_route_returns_404() {
        let app = test_router();
        let resp = app
            .oneshot(
                Request::get("/this-does-not-exist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("404"));
    }

    #[tokio::test]
    async fn explicit_404_route() {
        let app = test_router();
        let resp = app
            .oneshot(Request::get("/404").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn render_error_page_contains_message() {
        let html = render_error_page("Test Error", "Something went wrong");
        assert!(html.contains("Test Error"));
        assert!(html.contains("Something went wrong"));
        assert!(html.contains("Return to home page"));
    }

    #[test]
    fn page_body_for_unknown() {
        let body = page_body_for("Something Random");
        assert!(body.contains("Something Random"));
        assert!(body.contains("Contract status"));
        assert!(!body.contains("Content for"));
    }
}
