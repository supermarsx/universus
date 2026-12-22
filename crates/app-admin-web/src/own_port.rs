//! Session check and page shell used when the admin site has its own port.

use axum::http::{
    header::{AUTHORIZATION, COOKIE},
    HeaderMap, HeaderValue, StatusCode,
};
use platform_auth::{
    authenticate_session, request_token, AuthConfig, Claims, GatewaySessionLookup,
    SessionRejection, SessionRequirement,
};

use crate::client::CLIENT_JS;
use crate::styles::CSS;
use crate::{nav_links, AdminPage, SharedSite, NAV_SECTION};

pub(crate) struct OwnPortSite {
    base_path: String,
    auth_config: AuthConfig,
    sessions: GatewaySessionLookup,
}

impl OwnPortSite {
    /// Sessions are checked at the API gateway named by `API_GATEWAY_URL`, as
    /// on the player site.
    pub(crate) fn new(base_path: &str, auth_config: AuthConfig) -> Self {
        let gateway = std::env::var("API_GATEWAY_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:3000".to_string());
        Self::with_gateway(base_path, auth_config, &gateway)
    }

    fn with_gateway(base_path: &str, auth_config: AuthConfig, gateway: &str) -> Self {
        Self {
            base_path: base_path.to_string(),
            auth_config,
            sessions: GatewaySessionLookup::new(reqwest::Client::new(), gateway),
        }
    }
}

#[axum::async_trait]
impl SharedSite for OwnPortSite {
    async fn authenticate(&self, headers: &HeaderMap) -> Result<Claims, StatusCode> {
        let text = |name| {
            headers
                .get(name)
                .and_then(|value: &HeaderValue| value.to_str().ok())
        };
        let token =
            request_token(text(AUTHORIZATION), text(COOKIE)).ok_or(StatusCode::UNAUTHORIZED)?;
        authenticate_session(
            &self.auth_config,
            &self.sessions,
            token,
            SessionRequirement::default(),
        )
        .await
        .map(|accepted| accepted.claims)
        .map_err(|rejection| {
            if let SessionRejection::Unavailable(error) = &rejection {
                tracing::error!(%error, "session check failed");
            }
            StatusCode::from_u16(rejection.status()).unwrap_or(StatusCode::UNAUTHORIZED)
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use axum::{Json, Router};

    async fn check(answer: Option<(StatusCode, serde_json::Value)>) -> Result<String, StatusCode> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let gateway = format!("http://{}", listener.local_addr().unwrap());
        let server = answer.map(|(status, body)| {
            let app = Router::new().route(
                "/api/auth/session",
                get(move || async move { (status, Json(body)) }),
            );
            let server = axum::Server::from_tcp(listener)
                .unwrap()
                .serve(app.into_make_service());
            tokio::spawn(async move {
                let _ = server.await;
            })
        });
        let config = AuthConfig::default();
        let token = platform_auth::generate_session_token_with_email(
            &config,
            "7",
            "Admin",
            None,
            "admin",
            Some(1),
            &"s".repeat(43),
            0,
        )
        .unwrap();
        let site = OwnPortSite::with_gateway("/admin", config, &gateway);
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, format!("universus_token={token}").parse().unwrap());
        let result = site.authenticate(&headers).await;
        if let Some(server) = server {
            server.abort();
        }
        result.map(|claims| claims.role)
    }

    fn session(role: &str, restricted: bool) -> Option<(StatusCode, serde_json::Value)> {
        Some((
            StatusCode::OK,
            serde_json::json!({"success": true, "data": {
                "role": role, "restricted": restricted, "proofAgeSeconds": 5,
                "secondFactorVerified": false, "secondFactorEnrolled": false
            }}),
        ))
    }

    #[tokio::test]
    async fn admin_pages_follow_the_live_session() {
        assert_eq!(check(session("admin", false)).await, Ok("admin".into()));
        // The stored role counts, not the one in the token.
        assert_eq!(check(session("player", false)).await, Ok("player".into()));
        assert_eq!(
            check(session("admin", true)).await,
            Err(StatusCode::FORBIDDEN)
        );
        for (answer, expected) in [
            (StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ] {
            let answer = Some((answer, serde_json::Value::Null));
            assert_eq!(check(answer).await, Err(expected));
        }
    }

    #[tokio::test]
    async fn an_unreachable_gateway_refuses() {
        assert_eq!(check(None).await, Err(StatusCode::SERVICE_UNAVAILABLE));
    }
}
