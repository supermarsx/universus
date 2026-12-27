//! A11-019: players can report a barrier from every page. In a program of its own,
//! because the setting is read once.

use app_web_frontend::{build_router_with_state, AppState};
use axum::body::Body;
use axum::http::{header, Request};
use platform_auth::AuthConfig;
use tower::ServiceExt;

#[tokio::test]
async fn every_page_links_to_the_address_for_barriers() {
    std::env::set_var("ACCESSIBILITY_EMAIL", "access@universus.example");
    let config = AuthConfig {
        jwt_secret: "barrier-test-secret".to_string(),
        ..AuthConfig::default()
    };
    let token = platform_auth::generate_token(&config, "42", "Ada", "player", None).unwrap();
    let site = build_router_with_state(AppState::new(config));
    for (path, page) in [
        ("/", "%2F"),
        ("/login?next=%2Ffleet", "%2Flogin"),
        ("/returns", "%2Freturns"),
        ("/privacy-policy", "%2Fprivacy-policy"),
        ("/fleet", "%2Ffleet"),
        ("/account/2fa", "%2Faccount%2F2fa"),
        // An unknown address is not repeated: all of them answer alike.
        ("/no-such-page", "%20%2F"),
    ] {
        let request = Request::builder()
            .uri(path)
            .header(header::ACCEPT, "text/html")
            .header(header::ACCEPT_LANGUAGE, "en-US");
        // An active session resumes the game instead of showing the sign-in page.
        let request = if path == "/" || path.starts_with("/login") {
            request
        } else {
            request.header(header::COOKIE, format!("universus_token={token}"))
        };
        let request = request.body(Body::empty()).unwrap();
        let response = site.clone().oneshot(request).await.unwrap();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        let link = html
            .split("mailto:access@universus.example?subject=")
            .nth(1)
            .unwrap_or_else(|| panic!("{path} has no link"));
        let subject = link.split("&amp;").next().unwrap();
        assert!(subject.ends_with(page), "{path}: {subject}");
        assert_eq!(html.matches("mailto:").count(), 1, "{path}");
    }
}
