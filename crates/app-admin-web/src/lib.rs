#![forbid(unsafe_code)]

//! # app-admin-web
//!
//! The admin site. The same pages run in two modes:
//!
//! - **own port:** the `app-admin-web` binary, with its own page shell;
//! - **shared port:** mounted in the player site, which supplies the session
//!   check and the page shell through [`SharedSite`].
//!
//! In both modes every page requires the admin role, checked here.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use platform_auth::{AuthConfig, Claims, UserRole};

mod client;
mod own_port;
mod pages;
mod styles;

use own_port::OwnPortSite;

pub const SERVICE_NAME: &str = "app-admin-web";
pub const DEFAULT_PORT: u16 = 3006;
pub const DEFAULT_BASE_PATH: &str = "/admin";
/// Navigation section that holds the admin links.
pub const NAV_SECTION: &str = "admin";

/// What the admin pages need from the site whose port they share.
#[axum::async_trait]
pub trait SharedSite: Send + Sync {
    /// Identifies the person behind a request. The role is checked afterwards.
    async fn authenticate(&self, headers: &HeaderMap) -> Result<Claims, StatusCode>;
    /// HTML shown to someone who is not signed in.
    fn login_prompt(&self) -> &'static str;
    fn render_page(&self, page: &AdminPage<'_>) -> String;
    /// `message` is HTML.
    fn render_error(&self, title: &str, message: &str) -> String;
}

/// A page ready to be placed in a shell.
pub struct AdminPage<'a> {
    pub title: &'static str,
    /// Full path, base path included.
    pub path: &'a str,
    pub claims: &'a Claims,
    /// Contents, as HTML.
    pub body: String,
}

pub enum AdminMode {
    /// The admin site has a port to itself and checks tokens itself.
    OwnPort(Box<AuthConfig>),
    /// The admin pages are part of another site.
    SharedPort(Arc<dyn SharedSite>),
}

pub struct AdminConfig {
    base_path: String,
    mode: AdminMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidBasePath(String);

impl std::fmt::Display for InvalidBasePath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "admin base path {:?} must look like /name or /name/name, using letters, digits, - and _",
            self.0
        )
    }
}

impl std::error::Error for InvalidBasePath {}

impl AdminConfig {
    pub fn new(base_path: &str, mode: AdminMode) -> Result<Self, InvalidBasePath> {
        // The path becomes a route pattern and is written into HTML, so only
        // characters without a meaning in either are accepted.
        let valid = base_path.strip_prefix('/').is_some_and(|rest| {
            rest.split('/').all(|segment| {
                !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            })
        });
        if !valid {
            return Err(InvalidBasePath(base_path.to_string()));
        }
        Ok(Self {
            base_path: base_path.to_string(),
            mode,
        })
    }
}

/// Builds the admin site.
pub fn router(config: AdminConfig) -> Router {
    let AdminConfig { base_path, mode } = config;
    match mode {
        AdminMode::SharedPort(site) => page_router(&base_path, site),
        AdminMode::OwnPort(auth_config) => {
            let site = Arc::new(OwnPortSite::new(&base_path, *auth_config));
            let not_found = Arc::clone(&site);
            page_router(&base_path, site)
                .route("/health", get(health_handler))
                .fallback(move || async move {
                    (
                        StatusCode::NOT_FOUND,
                        Html(not_found.render_error(
                            "404 — Not Found",
                            "The page you requested does not exist.",
                        )),
                    )
                })
        }
    }
}

fn page_router(base_path: &str, site: Arc<dyn SharedSite>) -> Router {
    let mut router = Router::new();
    for route in pages::routes() {
        let path = format!("{base_path}{}", route.suffix);
        let base_path = base_path.to_string();
        let site = Arc::clone(&site);
        router = router.route(
            &path.clone(),
            get(move |Extension(claims): Extension<Claims>| async move {
                Html(site.render_page(&AdminPage {
                    title: route.title,
                    path: &path,
                    claims: &claims,
                    body: (route.body)(&base_path),
                }))
            }),
        );
    }
    router.route_layer(middleware::from_fn(move |request, next| {
        require_admin(Arc::clone(&site), request, next)
    }))
}

async fn require_admin(
    site: Arc<dyn SharedSite>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    match site.authenticate(request.headers()).await {
        Ok(claims) if role_is_admin(&claims.role) => {
            request.extensions_mut().insert(claims);
            next.run(request).await
        }
        Ok(_) => (
            StatusCode::FORBIDDEN,
            Html(site.render_error(
                "403 — Forbidden",
                "You do not have permission to access the admin panel.",
            )),
        )
            .into_response(),
        Err(status @ (StatusCode::FORBIDDEN | StatusCode::SERVICE_UNAVAILABLE)) => (
            status,
            Html(site.render_error(
                "Admin unavailable",
                "Your session cannot open the admin panel right now.",
            )),
        )
            .into_response(),
        Err(_) => (
            StatusCode::UNAUTHORIZED,
            Html(site.render_error("401 — Unauthorized", site.login_prompt())),
        )
            .into_response(),
    }
}

pub fn role_is_admin(role: &str) -> bool {
    role.parse::<UserRole>()
        .map(|role| platform_auth::has_permission(&role, &UserRole::Admin))
        .unwrap_or(false)
}

/// Path and title of every admin page that belongs in a navigation.
pub fn nav_links(base_path: &str) -> impl Iterator<Item = (String, &'static str)> + '_ {
    pages::routes()
        .iter()
        // Skip .html duplicates in the nav list
        .filter(|route| !route.suffix.ends_with(".html"))
        .map(move |route| (format!("{base_path}{}", route.suffix), route.title))
}

async fn health_handler() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "service": SERVICE_NAME,
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Runs the admin site on its own port.
///
/// Reads `PORT`, `ADMIN_BASE_PATH` and the shared authentication settings.
pub async fn serve() {
    tracing_subscriber::fmt::init();

    let port = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let auth_config = AuthConfig::from_env();
    auth_config
        .validate_runtime()
        .expect("invalid authentication runtime configuration");
    let base_path =
        std::env::var("ADMIN_BASE_PATH").unwrap_or_else(|_| DEFAULT_BASE_PATH.to_string());
    let config = AdminConfig::new(&base_path, AdminMode::OwnPort(Box::new(auth_config)))
        .expect("invalid ADMIN_BASE_PATH");
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    axum::Server::bind(&addr)
        .serve(router(config).into_make_service())
        .await
        .expect("server failed");
}
