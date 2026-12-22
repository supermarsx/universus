//! The admin pages behave the same on their own port and on a shared one.

use std::sync::Arc;

use app_admin_web::{router, AdminConfig, AdminMode, AdminPage, SharedSite};
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use platform_auth::{AuthConfig, Claims};
use tower::ServiceExt;

const SUFFIXES: &[&str] = &[
    "",
    ".html",
    "/dashboard",
    "/users",
    "/monitoring",
    "/settings",
    "/events",
    "/analytics",
    "/audit",
    "/sms-service",
    "/bots",
    "/bots.html",
];

fn auth_config() -> AuthConfig {
    AuthConfig {
        jwt_secret: "admin-web-test-secret".to_string(),
        ..AuthConfig::default()
    }
}

/// A minimal host for the shared mode.
struct Host;

#[axum::async_trait]
impl SharedSite for Host {
    async fn authenticate(&self, headers: &HeaderMap) -> Result<Claims, StatusCode> {
        let token = headers
            .get("cookie")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("universus_token="))
            .ok_or(StatusCode::UNAUTHORIZED)?;
        platform_auth::validate_token(&auth_config(), token).map_err(|_| StatusCode::UNAUTHORIZED)
    }

    fn login_prompt(&self) -> &'static str {
        "host login"
    }

    fn render_page(&self, page: &AdminPage<'_>) -> String {
        format!("host shell<h1>{}</h1>{}", page.title, page.body)
    }

    fn render_error(&self, title: &str, message: &str) -> String {
        format!("host error {title} {message}")
    }
}

fn sites(base_path: &str) -> [(&'static str, Router); 2] {
    let site = |mode| router(AdminConfig::new(base_path, mode).unwrap());
    [
        (
            "own port",
            site(AdminMode::OwnPort(Box::new(auth_config()))),
        ),
        ("shared port", site(AdminMode::SharedPort(Arc::new(Host)))),
    ]
}

fn token(username: &str, role: &str) -> String {
    platform_auth::generate_token(&auth_config(), "account-1", username, role, None).unwrap()
}

async fn get(app: &Router, path: &str, token: Option<&str>) -> (StatusCode, String) {
    let mut request = Request::get(path);
    if let Some(token) = token {
        request = request.header("cookie", format!("universus_token={token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn every_page_requires_the_admin_role_in_both_modes() {
    for base_path in ["/admin", "/ops-7f3a/console"] {
        for (mode, app) in sites(base_path) {
            for suffix in SUFFIXES {
                let path = format!("{base_path}{suffix}");
                for (role, expected) in [
                    (None, StatusCode::UNAUTHORIZED),
                    (Some("user"), StatusCode::FORBIDDEN),
                    (Some("moderator"), StatusCode::FORBIDDEN),
                    (Some("admin"), StatusCode::OK),
                    (Some("superadmin"), StatusCode::OK),
                ] {
                    let token = role.map(|role| token("operator", role));
                    let (status, body) = get(&app, &path, token.as_deref()).await;
                    assert_eq!(status, expected, "{mode} {path} {role:?}");
                    assert_eq!(
                        body.contains("<h1>Admin"),
                        expected == StatusCode::OK,
                        "{mode} {path} {role:?}"
                    );
                }
                let (status, _) = get(&app, &path, Some("not-a-token")).await;
                assert_eq!(status, StatusCode::UNAUTHORIZED, "{mode} {path}");
            }
        }
    }
}

#[tokio::test]
async fn links_follow_the_base_path() {
    for (mode, app) in sites("/ops-7f3a") {
        let token = token("operator", "admin");
        let (_, body) = get(&app, "/ops-7f3a/settings", Some(&token)).await;
        assert!(body.contains("href=\"/ops-7f3a/dashboard\""), "{mode}");
        assert!(!body.contains("\"/admin"), "{mode}");
        let (status, _) = get(&app, "/admin/settings", Some(&token)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{mode}");
    }
}

#[tokio::test]
async fn own_port_escapes_the_username_and_answers_health_checks() {
    let [(_, app), _] = sites("/admin");
    let token = token("<img src=x>", "admin");
    let (_, body) = get(&app, "/admin/users", Some(&token)).await;
    assert!(body.contains("&lt;img src=x&gt;"));
    assert!(!body.contains("<img"));
    assert!(body.contains("id=\"user-table\""));
    assert!(body.contains("href=\"/admin/users\" class=\"nav-link active\""));

    assert_eq!(get(&app, "/health", None).await.0, StatusCode::OK);
    assert_eq!(get(&app, "/nope", None).await.0, StatusCode::NOT_FOUND);
}

#[test]
fn unsafe_base_paths_are_refused() {
    for base_path in [
        "", "/", "admin", "/admin/", "//admin", "/:id", "/*rest", "/a\"b", "/a b", "/../x",
    ] {
        let mode = AdminMode::SharedPort(Arc::new(Host));
        assert!(AdminConfig::new(base_path, mode).is_err(), "{base_path:?}");
    }
}
