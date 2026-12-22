//! Pages anyone can open: landing, login, registration, recovery.

use axum::response::Html;

use super::{AccessLevel, RouteEntry};
use crate::client::CLIENT_JS;
use crate::styles::CSS;

pub(crate) const ROUTES: &[RouteEntry] = &[
    RouteEntry {
        path: "/",
        title: "Home",
        access: AccessLevel::Public,
        nav_section: None,
        nav_order: 0,
    },
    RouteEntry {
        path: "/index.html",
        title: "Home",
        access: AccessLevel::Public,
        nav_section: None,
        nav_order: 0,
    },
    RouteEntry {
        path: "/login",
        title: "Login",
        access: AccessLevel::Public,
        nav_section: None,
        nav_order: 0,
    },
    RouteEntry {
        path: "/register",
        title: "Register",
        access: AccessLevel::Public,
        nav_section: None,
        nav_order: 0,
    },
    RouteEntry {
        path: "/forgot-password",
        title: "Forgot Password",
        access: AccessLevel::Public,
        nav_section: None,
        nav_order: 0,
    },
];

pub(crate) fn body_for(title: &str) -> Option<String> {
    let body = match title {
        "Home" => r#"<section class="landing-hero"><span class="eyebrow">Persistent strategy universe</span><h2>Build an empire across a living galaxy.</h2><p>Coordinate research, industry, fleets, diplomacy, and trade from one command surface.</p><div class="button-row"><a class="button" href="/register">Create commander</a><a class="button secondary" href="/login">Resume campaign</a></div></section><section class="feature-grid"><article><strong>15</strong><span>orbital positions per system</span></article><article><strong>Live</strong><span>fleet and resource telemetry</span></article><article><strong>CPU</strong><span>deterministic planetary visuals</span></article></section>"#.to_string(),
        _ => return None,
    };
    Some(body)
}

pub(crate) async fn login_page() -> Html<String> {
    Html(render_public_page(
        "Login",
        r#"<form id="login-form" data-auth-form="login" method="post" action="/game-api/api/auth/login">
  <div class="form-group">
    <label for="email">Email</label>
    <input type="email" id="email" name="email" required autocomplete="username" />
  </div>
  <div class="form-group">
    <label for="password">Password</label>
    <input type="password" id="password" name="password" required autocomplete="current-password" />
  </div>
  <button type="submit">Login</button>
  <p class="form-feedback" role="status" aria-live="polite"></p>
  <p><a href="/forgot-password">Forgot your password?</a></p>
  <p>Don't have an account? <a href="/register">Register</a></p>
</form>"#,
    ))
}

pub(crate) async fn register_page() -> Html<String> {
    Html(render_public_page(
        "Register",
        r#"<form id="register-form" data-auth-form="register" method="post" action="/game-api/api/auth/register">
  <div class="form-group">
    <label for="username">Username</label>
    <input type="text" id="username" name="username" required minlength="3" maxlength="32" />
  </div>
  <div class="form-group">
    <label for="email">Email</label>
    <input type="email" id="email" name="email" required />
  </div>
  <div class="form-group">
    <label for="password">Password</label>
    <input type="password" id="password" name="password" required minlength="8" autocomplete="new-password" />
  </div>
  <div class="form-group">
    <label for="password-confirm">Confirm Password</label>
    <input type="password" id="password-confirm" name="password_confirm" required minlength="8" autocomplete="new-password" />
  </div>
  <button type="submit">Create Account</button>
  <p class="form-feedback" role="status" aria-live="polite"></p>
  <p>Already have an account? <a href="/login">Login</a></p>
</form>"#,
    ))
}

pub(crate) async fn forgot_password_page() -> Html<String> {
    Html(render_public_page(
        "Forgot Password",
        r#"<div class="notice-card" role="note">
  <h2>Account recovery</h2>
  <p>The current game API does not expose a password-reset contract yet. Contact a universe administrator to recover access; this page will not pretend to submit a request that cannot be fulfilled.</p>
</div>
<form id="forgot-form">
  <div class="form-group">
    <label for="email">Email Address</label>
    <input type="email" id="email" name="email" autocomplete="email" disabled />
  </div>
  <button type="submit" disabled>Send Reset Link</button>
  <p><a href="/login">Back to login</a></p>
</form>"#,
    ))
}

fn render_public_page(title: &str, body_html: &str) -> String {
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
    <div class="header-user">
      <a href="/login">Login</a>
      <a href="/register">Register</a>
    </div>
  </header>
  <div class="public-page">
    <h1>{title}</h1>
    {body_html}
  </div>
  <footer>Universus &copy; 2026</footer>
  <script>{client_js}</script>
</body>
</html>"#,
        title = title,
        body_html = body_html,
        client_js = CLIENT_JS.as_str(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn home_page_is_public() {
        let app = test_router();
        let resp = app
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Home"));
        assert!(html.contains("Universus"));
    }

    #[tokio::test]
    async fn login_page_is_public() {
        let app = test_router();
        let resp = app
            .oneshot(Request::get("/login").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("login-form"));
        assert!(html.contains("username"));
    }

    #[tokio::test]
    async fn register_page_is_public() {
        let app = test_router();
        let resp = app
            .oneshot(Request::get("/register").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("register-form"));
        assert!(html.contains("password_confirm"));
    }

    #[tokio::test]
    async fn forgot_password_page_is_public() {
        let app = test_router();
        let resp = app
            .oneshot(
                Request::get("/forgot-password")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[test]
    fn render_public_page_contains_body() {
        let html = render_public_page("Login", "<form>test</form>");
        assert!(html.contains("Login"));
        assert!(html.contains("<form>test</form>"));
        assert!(html.contains("Universus"));
    }
}
