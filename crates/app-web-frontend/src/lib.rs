#![forbid(unsafe_code)]

//! # app-web-frontend
//!
//! Server-side rendered web frontend for Universus.
//!
//! Serves HTML pages for every game screen, account/admin panel, and public
//! landing pages.  Authentication is validated via JWT tokens issued by
//! `platform-auth`.  Admin routes additionally require the `admin` role claim.

use std::net::SocketAddr;
use std::sync::Arc;

use app_admin_web::{AdminConfig, AdminMode, AdminPage, SharedSite};
use axum::extract::{Extension, OriginalUri};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, RequestPartsExt, Router};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeDir;

use platform_auth::{AuthConfig, Claims, SessionRequirement, TrustedProxies};

mod client;
mod i18n;
mod language;
mod layout;
mod mcp_relay;
mod nav;
mod pages;
mod planet_images;
mod provider_sign_in;
mod proxy;
mod security;
mod session;
mod static_files;
mod styles;
#[cfg(test)]
mod test_support;

pub use nav::NavigationItem;
pub use session::{CookieSecurityError, SessionRenewer};

use pages::AccessLevel;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

pub const SERVICE_NAME: &str = "app-web-frontend";
pub const DEFAULT_PORT: u16 = 3005;

// ---------------------------------------------------------------------------
// Shared application state
// ---------------------------------------------------------------------------

/// Application state shared across all handlers via Extension.
#[derive(Debug, Clone)]
pub struct AppState {
    pub auth_config: AuthConfig,
    pub service_name: String,
    pub start_time: String,
    /// Fixed upstream used by the same-origin `/game-api/*` bridge.
    /// Keeping the URL server-side avoids exposing an arbitrary proxy target.
    pub api_gateway_url: String,
    /// Fixed upstream of the WebSocket at `/ws`.
    pub realtime_gateway_url: String,
    /// Fixed upstream of `/mcp`. Without it there is nothing at that address.
    pub mcp_gateway_url: Option<String>,
    pub http_client: reqwest::Client,
    pub secure_cookies: bool,
    /// The optional third-party check is on, so the forms may load it.
    pub captcha: bool,
    /// Machines whose `X-Forwarded-For` names the browser. None by default.
    pub trusted_proxies: TrustedProxies,
    pub session_renewer: Arc<session::SessionRenewer>,
    pub assets_dir: String,
    /// Where the admin pages are mounted on this site.
    pub admin_base_path: String,
    /// Offers the component gallery and the pseudo language. Development only.
    pub developer_pages: bool,
}

impl AppState {
    pub fn new(auth_config: AuthConfig) -> Self {
        Self::try_new(auth_config).expect("invalid browser cookie security configuration")
    }

    pub fn try_new(auth_config: AuthConfig) -> Result<Self, CookieSecurityError> {
        Self::for_environment(auth_config, &platform_auth::runtime_environment())
    }

    fn for_environment(
        auth_config: AuthConfig,
        environment: &str,
    ) -> Result<Self, CookieSecurityError> {
        let secure_cookies = session::cookie_security_from_environment()?;
        Ok(Self {
            auth_config,
            service_name: SERVICE_NAME.to_string(),
            start_time: start_time(),
            api_gateway_url: std::env::var("API_GATEWAY_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:3000".to_string())
                .trim_end_matches('/')
                .to_string(),
            realtime_gateway_url: std::env::var("REALTIME_GATEWAY_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:3004".to_string())
                .trim_end_matches('/')
                .to_string(),
            mcp_gateway_url: std::env::var("MCP_GATEWAY_URL")
                .ok()
                .map(|url| url.trim().trim_end_matches('/').to_string())
                .filter(|url| !url.is_empty()),
            http_client: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("HTTP client"),
            secure_cookies,
            captcha: std::env::var("CAPTCHA_PROVIDER")
                .is_ok_and(|provider| provider.trim() == "turnstile"),
            trusted_proxies: TrustedProxies::from_env()
                .map_err(CookieSecurityError::InvalidTrustedProxies)?,
            session_renewer: Arc::default(),
            assets_dir: std::env::var("ASSETS_DIR").unwrap_or_else(|_| "assets".to_string()),
            admin_base_path: app_admin_web::DEFAULT_BASE_PATH.to_string(),
            developer_pages: platform_auth::development_environment(environment),
        })
    }

    pub fn from_env() -> Self {
        Self::try_from_env().expect("invalid browser cookie security configuration")
    }

    pub fn try_from_env() -> Result<Self, CookieSecurityError> {
        Self::try_new(AuthConfig::from_env())
    }
}

// ---------------------------------------------------------------------------
// API types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub status: String,
    pub service: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceHealth {
    pub status: String,
    pub service: String,
    pub uptime_since: String,
    pub version: String,
}

// ---------------------------------------------------------------------------
// Router construction
// ---------------------------------------------------------------------------

/// Builds the full application router with JWT authentication.
pub fn build_router() -> Router {
    build_router_with_state(AppState::from_env())
}

/// Builds the router using the provided application state.
///
/// This is the testable entry point — tests pass a custom [`AppState`] with
/// a known JWT secret so they can generate valid tokens.
pub fn build_router_with_state(state: AppState) -> Router {
    let assets_dir = state.assets_dir.clone();
    let (https, captcha) = (state.secure_cookies, state.captcha);
    let shared = Arc::new(state);
    let renewing = Arc::clone(&shared);
    let renew_session = middleware::from_fn(move |req, next| {
        session::renew_session(Arc::clone(&renewing), req, next)
    });

    let mut public_routes = Router::new()
        .route("/health", get(health_handler))
        .route("/ready", get(ready_handler))
        .route(
            "/game-api/*path",
            any(proxy::gateway_proxy_handler).layer(renew_session.clone()),
        )
        .route(
            "/ws",
            get(proxy::realtime_handler).layer(renew_session.clone()),
        )
        .route("/", get(pages::public::home_page))
        .route("/index.html", get(pages::public::home_page))
        .route("/login", get(pages::public::login_page))
        .route("/register", get(pages::public::register_page))
        .route("/forgot-password", get(pages::public::forgot_password_page))
        .route("/reset-password", get(pages::public::reset_password_page))
        .route("/verify-email", get(pages::public::email_link_page))
        .route("/confirm-email", get(pages::public::email_link_page))
        .route("/undo-email", get(pages::public::email_link_page))
        .route("/oauth/callback/:provider", get(provider_sign_in::callback))
        .route("/oauth/register", get(pages::public::register_page))
        .route(
            "/oauth/second-factor",
            get(pages::public::second_factor_page),
        )
        .route(
            pages::assistant::AUTHORIZE,
            get(pages::assistant::authorize),
        )
        .route("/conditions", get(pages::public::conditions_page))
        .route("/terms", get(pages::public::draft_page))
        .route("/privacy-policy", get(pages::public::draft_page))
        .route("/language", post(language::choose_language));
    if shared.developer_pages {
        public_routes =
            public_routes.route(pages::gallery::PATH, get(pages::gallery::component_gallery));
    }

    let mut authenticated_routes = Router::new()
        .route("/api/nav", get(nav::navigation_handler))
        .route(pages::assistant::CONNECT, get(pages::assistant::connect));

    for entry in pages::routes() {
        let title = entry.title;
        let section = entry.nav_section.unwrap_or("general");
        // Public pages have their own handlers above.
        if entry.access == AccessLevel::Authenticated {
            authenticated_routes = authenticated_routes.route(
                entry.path,
                get(move |state, language, uri, claims| {
                    nav::template_page(title, section, state, language, uri, claims)
                }),
            );
        }
    }

    let admin_routes = app_admin_web::router(
        AdminConfig::new(
            &shared.admin_base_path,
            AdminMode::SharedPort(Arc::new(PlayerSite(Arc::clone(&shared)))),
        )
        .expect("invalid admin base path"),
    );
    let shared_auth = Arc::clone(&shared);
    let hiding = Arc::clone(&shared);
    let hide_admin = middleware::from_fn(move |request, next| {
        hide_admin_pages(Arc::clone(&hiding), request, next)
    });

    public_routes
        .merge(
            authenticated_routes
                .layer(Extension(Arc::clone(&shared_auth)))
                .route_layer(middleware::from_fn(move |req, next| {
                    let cfg = Arc::clone(&shared_auth);
                    session::require_authenticated(cfg, req, next)
                }))
                .route_layer(renew_session.clone()),
        )
        .merge(admin_routes.layer(renew_session.clone()).layer(hide_admin))
        .route(planet_images::ROUTE, get(planet_images::planet_image))
        .nest_service("/assets", ServeDir::new(assets_dir))
        .route(static_files::ROUTE, get(static_files::serve))
        .merge(mcp_relay::routes())
        // Renews and asks like the admin pages do, which would differ otherwise.
        .fallback(get(pages::errors::unknown_page).layer(renew_session))
        .layer(Extension(shared))
        .layer(middleware::from_fn(move |request, next| {
            security::add_headers(https, captcha, request, next)
        }))
}

/// Whoever may not see the admin pages gets the answer of an unknown address,
/// so that nothing tells that they exist.
async fn hide_admin_pages<B: Send>(
    state: Arc<AppState>,
    request: axum::http::Request<B>,
    next: middleware::Next<B>,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let uri = parts.uri.clone();
    let Ok(language) = parts.extract::<i18n::Language>().await;
    let response = next.run(axum::http::Request::from_parts(parts, body)).await;
    let renewed = response.headers().get_all(header::SET_COOKIE);
    let mut hidden = match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            pages::errors::not_found_page(Extension(state), language, OriginalUri(uri))
                .await
                .into_response()
        }
        // The session check is down.
        StatusCode::SERVICE_UNAVAILABLE => {
            pages::errors::unavailable_page(language.0, state.developer_pages)
        }
        _ => return response,
    };
    for cookie in renewed {
        hidden
            .headers_mut()
            .append(header::SET_COOKIE, cookie.clone());
    }
    hidden
}

/// Lets the admin pages use this site's session and page shell while they
/// share its port.
struct PlayerSite(Arc<AppState>);

#[axum::async_trait]
impl SharedSite for PlayerSite {
    async fn authenticate(&self, headers: &HeaderMap) -> Result<Claims, StatusCode> {
        session::authenticate(&self.0, headers, SessionRequirement::default())
            .await
            .map_err(|rejection| {
                if let platform_auth::SessionRejection::Unavailable(error) = &rejection {
                    tracing::error!(%error, "session check failed");
                }
                StatusCode::from_u16(rejection.status()).unwrap_or(StatusCode::UNAUTHORIZED)
            })
    }

    fn login_prompt(&self) -> &'static str {
        "You must be logged in as an admin. <a href=\"/login\">Login</a>"
    }

    fn render_page(&self, page: &AdminPage<'_>) -> String {
        nav::Shell {
            locale: i18n::default_locale(),
            developer: self.0.developer_pages,
            title: page.title,
            view: page.title,
            section: app_admin_web::NAV_SECTION,
            path: page.path,
            username: &page.claims.username,
            admin_links: Some(app_admin_web::nav_links(&self.0.admin_base_path).collect()),
            body: &page.body,
            script: "site.js",
        }
        .render()
    }

    fn render_error(&self, title: &str, message: &str) -> String {
        pages::errors::render_error_page(
            i18n::default_locale(),
            self.0.developer_pages,
            "",
            title,
            message,
        )
    }
}

// ---------------------------------------------------------------------------
// Public port helper
// ---------------------------------------------------------------------------

pub fn listen_port(default_port: u16) -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(default_port)
}

// ---------------------------------------------------------------------------
// Server entry point
// ---------------------------------------------------------------------------

pub async fn serve() {
    tracing_subscriber::fmt::init();

    let addr = SocketAddr::from(([0, 0, 0, 0], listen_port(DEFAULT_PORT)));
    let state = AppState::try_from_env().expect("invalid browser cookie security configuration");
    state
        .auth_config
        .validate_runtime()
        .expect("invalid authentication runtime configuration");
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    axum::Server::bind(&addr)
        .serve(build_router_with_state(state).into_make_service_with_connect_info::<SocketAddr>())
        .await
        .expect("server failed");
}

/// Seconds since 1970, as text.
fn start_time() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}

// ---------------------------------------------------------------------------
// Health / readiness handlers
// ---------------------------------------------------------------------------

async fn health_handler(Extension(state): Extension<Arc<AppState>>) -> Json<ServiceHealth> {
    Json(ServiceHealth {
        status: "ok".to_string(),
        service: state.service_name.clone(),
        uptime_since: state.start_time.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

async fn ready_handler(Extension(state): Extension<Arc<AppState>>) -> impl IntoResponse {
    let upstream = format!("{}/ready", state.api_gateway_url);
    let available = state
        .http_client
        .get(upstream)
        .timeout(std::time::Duration::from_millis(750))
        .send()
        .await
        .map(|response| response.status().is_success())
        .unwrap_or(false);
    let status = if available {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (
        status,
        Json(ServiceStatus {
            status: if available { "ok" } else { "unavailable" }.to_string(),
            service: SERVICE_NAME.to_string(),
            dependency: Some("app-api-gateway".to_string()),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::header::CONTENT_TYPE;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn health_returns_ok() {
        let app = test_router();
        let resp = app
            .oneshot(Request::get("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let parsed: ServiceHealth = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed.status, "ok");
        assert_eq!(parsed.service, SERVICE_NAME);
    }

    #[tokio::test]
    async fn ready_returns_ok() {
        let (state, server) = ready_gateway(StatusCode::OK).await;
        let app = build_router_with_state(state);
        let resp = app
            .oneshot(Request::get("/ready").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let parsed: ServiceStatus = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed.status, "ok");
        assert_eq!(parsed.dependency.as_deref(), Some("app-api-gateway"));
        server.abort();
    }

    #[tokio::test]
    async fn ready_returns_service_unavailable_when_gateway_is_offline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let unavailable_url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let mut state = test_state();
        state.api_gateway_url = unavailable_url;
        let app = build_router_with_state(state);
        let resp = app
            .oneshot(Request::get("/ready").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let parsed: ServiceStatus = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed.status, "unavailable");
        assert_eq!(parsed.dependency.as_deref(), Some("app-api-gateway"));
    }

    #[tokio::test]
    async fn existing_planet_asset_is_served_with_png_content_type() {
        let app = test_router();
        let resp = app
            .oneshot(
                Request::get(
                    "/assets/planet-rust-prototype/new-terra-rust-480p-overview-banner.png",
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("image/png")
        );
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        assert_eq!(&body[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[tokio::test]
    async fn asset_route_rejects_parent_directory_traversal() {
        let app = test_router();
        let resp = app
            .oneshot(
                Request::get("/assets/%2e%2e/Cargo.toml")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_ne!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("[workspace]"));
    }

    /// Status, headers and page, with the asked address left out.
    async fn answer(path: &str, token: Option<&str>) -> (StatusCode, HeaderMap, String) {
        let mut request = Request::get(path);
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = test_router()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        let body = hyper::body::to_bytes(body).await.unwrap();
        let page = String::from_utf8_lossy(&body).replace(path, "");
        (parts.status, parts.headers, page)
    }

    #[tokio::test]
    async fn admin_pages_look_like_unknown_ones_to_everyone_else() {
        let player = user_token();
        for token in [None, Some("forged"), Some(player.as_str())] {
            let (status, mut headers, page) = answer("/no-such-page", token).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            headers.remove(header::CONTENT_LENGTH);
            for path in ["/admin", "/admin/dashboard", "/admin/no-such-page"] {
                let (found, mut found_headers, found_page) = answer(path, token).await;
                found_headers.remove(header::CONTENT_LENGTH);
                assert_eq!(found, status, "{path}");
                assert_eq!(found_headers, headers, "{path}");
                assert_eq!(found_page, page, "{path}");
            }
        }
    }

    #[tokio::test]
    async fn admin_allows_admin_user() {
        let app = test_router();
        let token = admin_token();
        let resp = app
            .oneshot(
                Request::get("/admin")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Admin"));
    }

    #[tokio::test]
    async fn admin_dashboard_accessible() {
        let app = test_router();
        let token = admin_token();
        let resp = app
            .oneshot(
                Request::get("/admin/dashboard")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Admin Dashboard"));
        assert!(html.contains("admin-stats"));
    }

    #[tokio::test]
    async fn admin_users_page() {
        let app = test_router();
        let token = admin_token();
        let resp = app
            .oneshot(
                Request::get("/admin/users")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("user-search"));
    }

    #[test]
    fn default_port() {
        // When no PORT env var is set (or invalid), use the default.
        assert_eq!(listen_port(3005), 3005);
    }

    #[test]
    fn service_status_serializes() {
        let s = ServiceStatus {
            status: "ok".to_string(),
            service: "test".to_string(),
            dependency: None,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"status\":\"ok\""));
    }
}
