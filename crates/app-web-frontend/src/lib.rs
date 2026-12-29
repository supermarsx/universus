#![forbid(unsafe_code)]

//! # app-web-frontend
//!
//! Server-side rendered web frontend for Universus.
//!
//! Serves HTML pages for every game screen, account/admin panel, and public
//! landing pages.  Authentication is validated via JWT tokens issued by
//! `platform-auth`.  The admin site can share this port: `app-admin-web` then
//! sees every request first and answers those for its secret address.

use std::net::SocketAddr;
use std::sync::Arc;

use app_admin_web::{AdminSite, AdminSiteConfig};
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeDir;

use platform_auth::{AuthConfig, TrustedProxies};
use platform_observability::Monitor;

mod brand;
mod branding;
mod client;
mod i18n;
mod install;
mod language;
mod layout;
mod look;
mod mcp_relay;
mod nav;
mod objects;
mod page_changes;
mod pages;
mod planet_images;
mod player_paths;
mod provider_sign_in;
mod proxy;
mod scanner;
mod security;
mod session;
mod staff_view;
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
    /// Browsers may use the service worker of the player site.
    pub service_worker: bool,
    /// How long backups are kept, which the privacy page tells (RET-010).
    pub backup_keep_days: u16,
    /// Machines whose `X-Forwarded-For` names the browser. None by default.
    pub trusted_proxies: TrustedProxies,
    pub session_renewer: Arc<session::SessionRenewer>,
    pub assets_dir: String,
    /// Set while the admin site shares this port. Nothing else of this site
    /// may use it: no page tells that there is an admin site.
    pub admin_site: Option<AdminSiteConfig>,
    /// Offers the component gallery and the pseudo language. Development only:
    /// a release build does not contain them, whatever is set here.
    pub developer_pages: bool,
}

/// The same default and limits as `database/scripts/backup/prune.sh`, which
/// refuses to work with any other number.
fn backup_keep_days(setting: Option<&str>) -> u16 {
    let Some(setting) = setting.map(str::trim).filter(|text| !text.is_empty()) else {
        return 30;
    };
    match setting.parse() {
        Ok(days @ 1..=180) => days,
        _ => {
            tracing::error!("BACKUP_KEEP_DAYS must be between 1 and 180; the privacy page says 30");
            30
        }
    }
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
            service_worker: install::worker_wanted(std::env::var(install::SETTING).ok().as_deref()),
            backup_keep_days: backup_keep_days(std::env::var("BACKUP_KEEP_DAYS").ok().as_deref()),
            trusted_proxies: TrustedProxies::from_env()
                .map_err(CookieSecurityError::InvalidTrustedProxies)?,
            session_renewer: Arc::default(),
            assets_dir: std::env::var("ASSETS_DIR").unwrap_or_else(|_| "assets".to_string()),
            admin_site: None,
            developer_pages: cfg!(debug_assertions)
                && platform_auth::development_environment(environment),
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
    let guard = scanner::Guard::new(shared.clone());
    let looking = Arc::clone(&shared);
    let renew_session = middleware::from_fn(move |req, next| {
        session::renew_session(Arc::clone(&renewing), req, next)
    });

    let public_routes = Router::new()
        .route("/", get(pages::public::home_page))
        .route("/index.html", get(pages::public::home_page))
        .route("/login", get(pages::public::login_page))
        .route("/register", get(pages::public::register_page))
        .route_layer(middleware::from_fn(session::resume_player))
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
        .route("/terms", get(pages::public::legal_page))
        .route("/returns", get(pages::public::legal_page))
        .route("/privacy-policy", get(pages::public::legal_page))
        .route("/impressum", get(pages::public::legal_page))
        .route("/appeal", get(pages::public::appeal_page))
        .route("/status", get(pages::public::status_page))
        .route(look::ROUTE, get(look::style_sheet))
        .route(look::OWN_OFF, post(look::turn_own_off))
        .route("/language", post(language::choose_language));
    #[cfg(debug_assertions)]
    let public_routes = if shared.developer_pages {
        public_routes.route(pages::gallery::PATH, get(pages::gallery::component_gallery))
    } else {
        public_routes
    };

    let mut authenticated_routes = Router::new()
        .route("/api/nav", get(nav::navigation_handler))
        .route("/api/page-ads", get(pages::ads::places_of_a_page))
        .route(pages::assistant::CONNECT, get(pages::assistant::connect));

    for entry in pages::routes() {
        let title = entry.title;
        let section = entry.nav_section.unwrap_or("general");
        // Public pages have their own handlers above.
        if entry.access == AccessLevel::Authenticated {
            authenticated_routes = authenticated_routes.route(
                entry.path,
                get(move |state, language, uri, claims, visitor| {
                    nav::template_page(title, section, state, language, uri, claims, visitor)
                }),
            );
        }
    }

    let shared_auth = Arc::clone(&shared);
    let admin_site = shared.admin_site.clone();
    let site = public_routes
        .merge(
            authenticated_routes
                .layer(Extension(Arc::clone(&shared_auth)))
                .route_layer(middleware::from_fn(move |req, next| {
                    let cfg = Arc::clone(&shared_auth);
                    session::require_authenticated(cfg, req, next)
                }))
                .route_layer(renew_session.clone()),
        )
        .route(planet_images::ROUTE, get(planet_images::planet_image))
        .nest_service("/assets", ServeDir::new(assets_dir))
        .route(static_files::ROUTE, get(static_files::serve))
        .merge(install::routes())
        .merge(mcp_relay::routes())
        .merge(staff_view::routes())
        .route("/branding/media/:file", get(branding::media))
        .route("/branding/site.css", get(branding::css))
        .route("/branding/site.js", get(branding::js))
        .merge(pages::help::routes())
        // Renews and asks like the admin pages do, which would differ otherwise.
        .fallback(get(pages::errors::unknown_page).layer(renew_session))
        .layer(middleware::from_fn(move |request, next| {
            staff_view::carry(Arc::clone(&looking), request, next)
        }))
        .layer(middleware::from_fn(move |request, next| {
            scanner::check(guard.clone(), request, next)
        }))
        .layer(middleware::from_fn(branding::decorate))
        .layer(Extension(branding::Cache::default()))
        .layer(Extension(shared))
        .layer(middleware::from_fn(move |request, next| {
            security::add_headers(https, captcha, request, next)
        }));
    let site = player_paths::with_aliases(site);
    let Some(admin_site) = admin_site else {
        return site;
    };
    // Outermost, so that its answers keep their own, stricter headers.
    let admin_site = AdminSite::new(admin_site);
    site.layer(middleware::from_fn(move |request, next| {
        app_admin_web::serve_admin_site(admin_site.clone(), request, next)
    }))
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
    platform_observability::init(SERVICE_NAME);

    let addr = platform_observability::listen_address(listen_port(DEFAULT_PORT))
        .expect("invalid LISTEN_ADDRESS");
    let mut state =
        AppState::try_from_env().expect("invalid browser cookie security configuration");
    state.admin_site =
        AdminSiteConfig::for_shared_port().expect("invalid configuration of the admin site");
    state
        .auth_config
        .validate_runtime()
        .expect("invalid authentication runtime configuration");
    monitor(&state).start().expect("invalid METRICS_PORT");
    layout::check_settings();
    static_files::prepare();
    pages::help::prepare();
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    let site = platform_observability::http::observe(build_router_with_state(state));
    let server = axum::Server::bind(&addr)
        .serve(site.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(platform_observability::asked_to_stop());
    platform_observability::until_stopped(server)
        .await
        .expect("server failed");
}

/// Without the gateway no page works. Without the realtime gateway pages do not
/// change by themselves.
fn monitor(state: &AppState) -> Monitor {
    let probe = |address: &str| {
        let (client, url) = (state.http_client.clone(), format!("{address}/ready"));
        move || {
            let request = client.get(&url).timeout(std::time::Duration::from_secs(2));
            async move {
                let answer = request.send().await.and_then(|a| a.error_for_status());
                answer
                    .map(|_| ())
                    .map_err(|error| error.without_url().to_string())
            }
        }
    };
    let monitor = Monitor::new()
        .needs("api-gateway", probe(&state.api_gateway_url))
        .uses("realtime-gateway", probe(&state.realtime_gateway_url));
    match &state.mcp_gateway_url {
        Some(address) => monitor.uses("mcp-gateway", probe(address)),
        None => monitor,
    }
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
        .timeout(std::time::Duration::from_secs(2))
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

    #[test]
    fn the_period_of_the_backups_is_the_one_of_prune() {
        for (setting, days) in [
            (None, 30),
            (Some(""), 30),
            (Some(" 45 "), 45),
            (Some("180"), 180),
            (Some("181"), 30),
            (Some("0"), 30),
            (Some("a month"), 30),
        ] {
            assert_eq!(backup_keep_days(setting), days, "{setting:?}");
        }
    }

    #[tokio::test]
    async fn the_privacy_page_knows_the_period_of_the_backups() {
        let mut state = test_state();
        state.backup_keep_days = 45;
        let request = Request::get("/account/privacy")
            .header("Cookie", format!("universus_token={}", user_token()))
            .body(Body::empty())
            .unwrap();
        let page = build_router_with_state(state)
            .oneshot(request)
            .await
            .unwrap();
        let page = hyper::body::to_bytes(page.into_body()).await.unwrap();
        assert!(String::from_utf8_lossy(&page).contains(r#"data-backup-days="45""#));
    }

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
        let mut state = test_state();
        state.api_gateway_url = NO_GATEWAY.to_string();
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

    /// The admin site has no address that could be guessed. The tests with it on
    /// this port are in `tests/admin-security`.
    #[tokio::test]
    async fn without_a_shared_admin_site_there_is_none() {
        for path in ["/admin", "/admin/dashboard"] {
            for token in [user_token(), admin_token()] {
                let request = Request::get(path)
                    .header("Authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap();
                let status = test_router().oneshot(request).await.unwrap().status();
                assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{path}");
            }
        }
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
