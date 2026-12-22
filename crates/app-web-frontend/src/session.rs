//! Browser session: cookies, their security settings, and token checks.

use std::sync::Arc;

use axum::http::{
    header::{AUTHORIZATION, COOKIE},
    HeaderMap, StatusCode,
};
use axum::middleware::Next;
use axum::response::Response;
use platform_auth::{AuthConfig, Claims};

use crate::pages::errors::unauthorized_page;
use crate::AppState;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieSecurityError {
    InvalidBoolean { name: &'static str },
    InsecureProductionCookie,
}

impl std::fmt::Display for CookieSecurityError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBoolean { name } => write!(
                formatter,
                "{name} must be one of true/false, 1/0, yes/no, or on/off"
            ),
            Self::InsecureProductionCookie => write!(
                formatter,
                "COOKIE_SECURE=false is forbidden in production-like environments; use TLS or set UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=true only for an isolated local HTTP test"
            ),
        }
    }
}

impl std::error::Error for CookieSecurityError {}

pub(crate) fn cookie_security_from_environment() -> Result<bool, CookieSecurityError> {
    let environment = ["UNIVERSUS_ENV", "APP_ENV", "ENVIRONMENT", "RUST_ENV"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok())
        .unwrap_or_else(|| "development".to_string());
    let secure = std::env::var("COOKIE_SECURE").ok();
    let local_override = std::env::var("UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE").ok();
    resolve_cookie_security(&environment, secure.as_deref(), local_override.as_deref())
}

fn resolve_cookie_security(
    environment: &str,
    secure: Option<&str>,
    local_override: Option<&str>,
) -> Result<bool, CookieSecurityError> {
    let configured_secure = parse_boolean("COOKIE_SECURE", secure)?;
    let override_enabled =
        parse_boolean("UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE", local_override)?
            .unwrap_or(false);
    let production_like = matches!(
        environment.trim().to_ascii_lowercase().as_str(),
        "production" | "prod" | "staging" | "stage"
    );

    if production_like {
        match configured_secure {
            None | Some(true) => Ok(true),
            Some(false) if override_enabled => Ok(false),
            Some(false) => Err(CookieSecurityError::InsecureProductionCookie),
        }
    } else {
        Ok(configured_secure.unwrap_or(false))
    }
}

fn parse_boolean(
    name: &'static str,
    value: Option<&str>,
) -> Result<Option<bool>, CookieSecurityError> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(Some(true)),
        "0" | "false" | "no" | "off" => Ok(Some(false)),
        _ => Err(CookieSecurityError::InvalidBoolean { name }),
    }
}

pub(crate) fn session_cookie_for_response(
    path: &str,
    status: reqwest::StatusCode,
    body: &[u8],
    secure: bool,
) -> Option<String> {
    let secure_attribute = if secure { "; Secure" } else { "" };
    if path == "api/auth/logout" {
        return Some(expired_session_cookie(secure));
    }
    if !status.is_success() {
        return None;
    }
    if !matches!(path, "api/auth/login" | "api/auth/register") {
        return None;
    }

    let payload: serde_json::Value = serde_json::from_slice(body).ok()?;
    let data = payload.get("data")?;
    let token = data.get("token")?.as_str()?;
    if token.is_empty()
        || token
            .bytes()
            .any(|byte| matches!(byte, b';' | b'\r' | b'\n' | b' '))
    {
        return None;
    }
    let max_age = data
        .get("expiresInSeconds")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(604_800)
        .clamp(60, 31_536_000);
    Some(format!(
        "universus_token={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure_attribute}"
    ))
}

pub(crate) fn expired_session_cookie(secure: bool) -> String {
    let secure_attribute = if secure { "; Secure" } else { "" };
    format!("universus_token=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_attribute}")
}

pub(crate) async fn require_authenticated(
    state: Arc<AppState>,
    mut request: axum::http::Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    match extract_and_validate_jwt(request.headers(), &state.auth_config) {
        Ok(claims) => {
            request.extensions_mut().insert(claims);
            next.run(request).await
        }
        Err(_) => unauthorized_page(
            "You must be logged in to view this page. <a href=\"/login\">Login</a>",
        ),
    }
}

pub(crate) fn extract_and_validate_jwt(
    headers: &HeaderMap,
    config: &AuthConfig,
) -> Result<Claims, StatusCode> {
    let token = bearer_value(headers).ok_or(StatusCode::UNAUTHORIZED)?;

    platform_auth::validate_token(config, token).map_err(|_| StatusCode::UNAUTHORIZED)
}

/// Reads a bearer token from an API-style Authorization header or the
/// same-site browser cookie created by the login flow.
pub(crate) fn bearer_value(headers: &HeaderMap) -> Option<&str> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn invalid_token_rejected() {
        let app = test_router();
        let resp = app
            .oneshot(
                Request::get("/overview")
                    .header("Authorization", "Bearer invalid-garbage-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn missing_bearer_prefix_rejected() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/overview")
                    .header("Authorization", token) // no "Bearer " prefix
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn auth_session_cookie_is_http_only_and_same_site() {
        let body = serde_json::json!({
            "success": true,
            "data": {
                "token": "signed.jwt.token",
                "expiresInSeconds": 7200
            }
        })
        .to_string();
        let cookie = session_cookie_for_response(
            "api/auth/login",
            reqwest::StatusCode::OK,
            body.as_bytes(),
            true,
        )
        .expect("login response creates session cookie");

        assert!(cookie.contains("universus_token=signed.jwt.token"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
        assert!(cookie.contains("Max-Age=7200"));
        assert!(cookie.contains("Secure"));
    }

    #[test]
    fn production_cookie_security_defaults_to_secure() {
        assert_eq!(resolve_cookie_security("production", None, None), Ok(true));
        assert_eq!(
            resolve_cookie_security("staging", Some("true"), None),
            Ok(true)
        );
    }

    #[test]
    fn production_rejects_insecure_cookie_without_explicit_local_override() {
        assert_eq!(
            resolve_cookie_security("production", Some("false"), None),
            Err(CookieSecurityError::InsecureProductionCookie)
        );
        assert_eq!(
            resolve_cookie_security("production", Some("false"), Some("true")),
            Ok(false)
        );
    }

    #[test]
    fn development_keeps_http_cookies_usable_and_rejects_typos() {
        assert_eq!(
            resolve_cookie_security("development", None, None),
            Ok(false)
        );
        assert_eq!(
            resolve_cookie_security("test", Some("false"), None),
            Ok(false)
        );
        assert_eq!(
            resolve_cookie_security("development", Some("sometimes"), None),
            Err(CookieSecurityError::InvalidBoolean {
                name: "COOKIE_SECURE"
            })
        );
    }

    #[test]
    fn logout_always_expires_browser_session_cookie() {
        let cookie = session_cookie_for_response(
            "api/auth/logout",
            reqwest::StatusCode::BAD_GATEWAY,
            b"{}",
            false,
        )
        .expect("logout always expires cookie");

        assert!(cookie.starts_with("universus_token=;"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
        assert!(cookie.contains("Max-Age=0"));
    }

    #[tokio::test]
    async fn cookie_token_allows_protected_page_navigation() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/overview")
                    .header("Cookie", format!("universus_token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
    }
}
