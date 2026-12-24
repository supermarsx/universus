//! Security headers of every answer.

use axum::body::Body;
use axum::http::header::{
    HeaderName, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, REFERRER_POLICY,
    STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::{HeaderValue, Request};
use axum::middleware::Next;
use axum::response::Response;

use crate::pages::ads::FrameHosts;

/// Only files of this site, and nothing inline: no `<script>` or `<style>`
/// with contents, no `style` attributes and no `on...` attributes.
/// `connect-src 'self'` includes the WebSocket of the same address. The worker
/// and the manifest are those of `install.rs`.
pub(crate) const CONTENT_POLICY: &str = "default-src 'none'; script-src 'self'; \
    style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; form-action 'self'; \
    worker-src 'self'; manifest-src 'self'; base-uri 'none'; frame-ancestors 'none'";

/// The same for forms that may ask for a challenge, where the operator has
/// turned on the third-party check. Its script is loaded only after consent.
const CAPTCHA_POLICY: &str = "default-src 'none'; \
    script-src 'self' https://challenges.cloudflare.com; \
    frame-src https://challenges.cloudflare.com; \
    style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; form-action 'self'; \
    worker-src 'self'; manifest-src 'self'; base-uri 'none'; frame-ancestors 'none'";
const CAPTCHA_PAGES: [&str; 4] = ["/login", "/register", "/forgot-password", "/oauth/register"];

const HEADERS: [(HeaderName, &str); 7] = [
    (CONTENT_SECURITY_POLICY, CONTENT_POLICY),
    (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (X_FRAME_OPTIONS, "DENY"),
    // Other sites never learn which page a link was on.
    (REFERRER_POLICY, "same-origin"),
    (
        HeaderName::from_static("cross-origin-opener-policy"),
        "same-origin",
    ),
    (
        HeaderName::from_static("cross-origin-resource-policy"),
        "same-origin",
    ),
    (
        HeaderName::from_static("permissions-policy"),
        "camera=(), geolocation=(), microphone=(), payment=(), usb=()",
    ),
];

pub(crate) async fn add_headers(
    https: bool,
    captcha: bool,
    request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let with_captcha = captcha && CAPTCHA_PAGES.contains(&request.uri().path());
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if with_captcha {
        headers.insert(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CAPTCHA_POLICY),
        );
    }
    // A page that shows an ad of a third party, with the player's consent.
    let framed = response
        .extensions()
        .get::<FrameHosts>()
        .and_then(|frames| frames.policy(CONTENT_POLICY));
    let headers = response.headers_mut();
    if let Some(policy) = framed {
        headers.insert(CONTENT_SECURITY_POLICY, policy);
    }
    if https {
        headers.insert(
            STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    // Pages name the player and depend on the language.
    let is_page = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.starts_with("text/html"));
    if is_page && !headers.contains_key(CACHE_CONTROL) {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use tower::ServiceExt;

    #[test]
    fn the_policy_allows_files_of_this_site_only() {
        for directive in CONTENT_POLICY.split(';') {
            let (_, sources) = directive.trim().split_once(' ').unwrap();
            assert!(matches!(sources, "'self'" | "'none'"), "{directive}");
        }
        for needed in [
            "default-src 'none'",
            "script-src 'self'",
            "style-src 'self'",
            "base-uri 'none'",
            "frame-ancestors 'none'",
        ] {
            assert!(CONTENT_POLICY.contains(needed), "{needed}");
        }
    }

    /// Inline code in HTML, which the policy would block.
    fn inline_code(html: &str) -> Vec<&str> {
        html.split('<')
            .skip(1)
            .filter(|tag| {
                let (tag, contents) = tag.split_once('>').unwrap_or((tag, ""));
                let attribute = tag.split_whitespace().skip(1).any(|part| {
                    part.split_once('=').is_some_and(|(name, value)| {
                        name == "style" || name.starts_with("on") || value.contains("javascript:")
                    })
                });
                attribute
                    || tag.starts_with("style")
                    || (tag.starts_with("script")
                        && (!tag.contains("src=") || !contents.trim().is_empty()))
            })
            .collect()
    }

    #[test]
    fn inline_code_is_found() {
        for html in [
            "<script>x()</script>",
            "<style>p{}</style>",
            r#"<p class="a" style="color:red">"#,
            r#"<img src="x" onerror="x()">"#,
            r#"<a href="javascript:x()">"#,
        ] {
            assert_eq!(inline_code(html).len(), 1, "{html}");
        }
        assert!(inline_code(r#"<script src="/a.js" defer></script><p>a</p>"#).is_empty());
    }

    #[tokio::test]
    async fn every_page_has_the_headers_and_nothing_inline() {
        let app = test_router();
        let mut paths: Vec<_> = crate::pages::routes()
            .iter()
            .map(|entry| entry.path.to_string())
            .collect();
        paths.extend(["/nowhere", crate::pages::gallery::PATH].map(str::to_string));
        for path in paths {
            let response = app
                .clone()
                .oneshot(
                    Request::get(&path)
                        .header("Authorization", format!("Bearer {}", admin_token()))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let headers = response.headers();
            assert_eq!(headers[CONTENT_SECURITY_POLICY], CONTENT_POLICY, "{path}");
            assert_eq!(headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert_eq!(headers[X_FRAME_OPTIONS], "DENY");
            assert_eq!(headers[CACHE_CONTROL], "no-store", "{path}");
            assert!(!headers.contains_key(STRICT_TRANSPORT_SECURITY));
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let html = String::from_utf8(body.to_vec()).unwrap();
            assert_eq!(inline_code(&html), Vec::<&str>::new(), "{path}");
        }
    }

    #[test]
    fn scripts_write_nothing_inline() {
        for script in [&*crate::client::CLIENT_JS, &*crate::client::GALLERY_JS] {
            assert_eq!(inline_code(script), Vec::<&str>::new());
            for word in ["eval(", "new Function", "setAttribute('style'"] {
                assert!(!script.contains(word), "{word}");
            }
        }
    }

    #[tokio::test]
    async fn the_third_party_check_is_allowed_on_forms_only_and_only_if_configured() {
        for (captcha, path, allowed) in [
            (false, "/login", false),
            (true, "/login", true),
            (true, "/oauth/register", true),
            (true, "/", false),
            (true, "/oauth/second-factor", false),
        ] {
            let mut state = test_state();
            state.captcha = captcha;
            let response = crate::build_router_with_state(state)
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let policy = response.headers()[CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap();
            assert_eq!(policy.contains("cloudflare"), allowed, "{path}");
            assert!(!policy.contains('*') && !policy.contains("unsafe"));
            assert_eq!(policy == CONTENT_POLICY, !allowed);
        }
    }

    #[tokio::test]
    async fn https_is_remembered_where_the_site_uses_it() {
        let mut state = test_state();
        state.secure_cookies = true;
        let response = crate::build_router_with_state(state)
            .oneshot(Request::get("/login").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(response.headers().contains_key(STRICT_TRANSPORT_SECURITY));
    }
}
