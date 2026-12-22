//! Saves the language somebody chooses.

use std::sync::Arc;

use axum::extract::{Extension, Form};
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use crate::pages::public::local_path;
use crate::proxy::mutation_origin_allowed;
use crate::{i18n, AppState};

#[derive(Deserialize)]
pub(crate) struct Choice {
    lang: String,
    #[serde(default)]
    next: String,
}

/// Sets a cookie for a year and returns to the page. Works without scripts.
pub(crate) async fn choose_language(
    Extension(state): Extension<Arc<AppState>>,
    headers: HeaderMap,
    Form(choice): Form<Choice>,
) -> Response {
    if !mutation_origin_allowed(&Method::POST, &headers, state.secure_cookies) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(locale) = i18n::find(&choice.lang, state.developer_pages) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let cookie = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000{}",
        i18n::COOKIE_NAME,
        locale.tag,
        if state.secure_cookies { "; Secure" } else { "" }
    );
    let next = match choice.next.as_str() {
        "/login" => "/login",
        next => local_path(next).unwrap_or("/"),
    };
    ([(SET_COOKIE, cookie)], Redirect::to(next)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::header::{CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN};
    use axum::http::Request;
    use tower::ServiceExt;

    async fn choose(origin: &str, body: &'static str) -> Response {
        test_router()
            .oneshot(
                Request::post("/language")
                    .header(HOST, "universus.test")
                    .header(ORIGIN, origin)
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_choice_is_saved_and_used_for_the_next_page() {
        let response = choose("http://universus.test", "lang=pt-PT&next=%2Fregister").await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[LOCATION], "/register");
        let cookie = response.headers()[SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("universus_lang=pt-PT; Path=/"));
        let page = test_router()
            .oneshot(
                Request::get("/register")
                    .header(COOKIE, cookie.split(';').next().unwrap())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = hyper::body::to_bytes(page.into_body()).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains(r#"<html lang="pt-PT""#));
    }

    #[tokio::test]
    async fn other_sites_and_unknown_values_change_nothing() {
        for (origin, body, status) in [
            ("https://evil.example", "lang=pt-PT", StatusCode::FORBIDDEN),
            ("http://universus.test", "lang=xx", StatusCode::BAD_REQUEST),
        ] {
            let response = choose(origin, body).await;
            assert_eq!(response.status(), status);
            assert!(!response.headers().contains_key(SET_COOKIE));
        }
        let response = choose(
            "http://universus.test",
            "lang=it-IT&next=%2F%2Fevil.example",
        )
        .await;
        assert_eq!(response.headers()[LOCATION], "/");
    }
}
