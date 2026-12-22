//! Session check and page shell used when the admin site has its own port.

use axum::http::{
    header::{AUTHORIZATION, COOKIE},
    HeaderMap, StatusCode,
};
use platform_auth::{AuthConfig, Claims};

use crate::client::CLIENT_JS;
use crate::styles::CSS;
use crate::{nav_links, AdminPage, SharedSite, NAV_SECTION};

pub(crate) struct OwnPortSite {
    base_path: String,
    auth_config: AuthConfig,
}

impl OwnPortSite {
    pub(crate) fn new(base_path: &str, auth_config: AuthConfig) -> Self {
        Self {
            base_path: base_path.to_string(),
            auth_config,
        }
    }
}

#[axum::async_trait]
impl SharedSite for OwnPortSite {
    async fn authenticate(&self, headers: &HeaderMap) -> Result<Claims, StatusCode> {
        extract_and_validate_jwt(headers, &self.auth_config)
    }

    fn login_prompt(&self) -> &'static str {
        "You must be logged in as an admin."
    }

    fn render_page(&self, page: &AdminPage<'_>) -> String {
        let links: String = nav_links(&self.base_path)
            .map(|(path, title)| {
                let active = if path == page.path { " active" } else { "" };
                format!("<li><a href=\"{path}\" class=\"nav-link{active}\">{title}</a></li>")
            })
            .collect();
        format!(
            r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <meta name="route-title" content="{title}">
  <meta name="route-path" content="{path}">
  <meta name="nav-section" content="{NAV_SECTION}">
  <title>{title} - Universus Admin</title>
  <style>{CSS}</style>
</head>
<body data-page="{title}">
  <a class="skip-link" href="#content">Skip to content</a>
  <header>
    <div class="header-brand"><a href="{base_path}">Universus Admin</a></div>
    <div class="header-user">
      <span class="username">{username}</span>
      <span class="role">[{role}]</span>
    </div>
  </header>
  <div class="layout">
    <nav><ul>{links}</ul></nav>
    <main>
      <h1>{title}</h1>
      <div id="content" data-route="{path}">
        {body}
      </div>
    </main>
  </div>
  <footer>Universus &copy; 2026</footer>
  <script>{client_js}</script>
</body>
</html>"##,
            title = page.title,
            path = page.path,
            base_path = self.base_path,
            username = escape_html(&page.claims.username),
            role = escape_html(&page.claims.role),
            body = page.body,
            client_js = CLIENT_JS.as_str(),
        )
    }

    fn render_error(&self, title: &str, message: &str) -> String {
        format!(
            r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>{title} - Universus Admin</title>
  <style>{CSS}</style>
</head>
<body>
  <header>
    <div class="header-brand">Universus Admin</div>
  </header>
  <div class="error-page">
    <h1>{title}</h1>
    <p>{message}</p>
  </div>
  <footer>Universus &copy; 2026</footer>
</body>
</html>"#
        )
    }
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

// The two functions below repeat `app-web-frontend/src/session.rs`, which this
// crate cannot use because that crate depends on this one. Change both.

fn extract_and_validate_jwt(
    headers: &HeaderMap,
    config: &AuthConfig,
) -> Result<Claims, StatusCode> {
    let token = bearer_value(headers).ok_or(StatusCode::UNAUTHORIZED)?;

    platform_auth::validate_token(config, token).map_err(|_| StatusCode::UNAUTHORIZED)
}

fn bearer_value(headers: &HeaderMap) -> Option<&str> {
    if let Some(token) = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
    {
        return Some(token);
    }

    headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|cookies| {
            cookies.split(';').find_map(|cookie| {
                let (name, value) = cookie.trim().split_once('=')?;
                (name == "universus_token" && !value.is_empty()).then_some(value)
            })
        })
}
