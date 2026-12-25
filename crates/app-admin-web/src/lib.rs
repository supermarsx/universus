#![forbid(unsafe_code)]

//! # app-admin-web
//!
//! The admin site. It lives at a secret address, `/<32 random characters>`,
//! and nowhere else. [`AdminSite::handle`] either answers a request for that
//! address or hands it back untouched, so whoever does not know the address
//! gets the answer of the host for an unknown page. This one code path serves
//! both modes:
//!
//! - **own port:** [`own_port_router`], the `app-admin-web` binary;
//! - **shared port:** the player site asks the same [`AdminSite`] before
//!   anything else.
//!
//! The address is an extra layer. What protects the site is the chain of the
//! admin API, asked for every request: a staff role, an approved second factor
//! used in this session, an open admin session, and a permission.
//!
//! How to add a page: see [`pages`].

use std::net::SocketAddr;

use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use platform_observability::Monitor;

mod address;
mod assets;
mod client;
mod guard;
mod layout;
mod live;
mod locale;
mod packed;
pub mod pages;
mod proxy;
mod session;
mod site;
mod steps;
mod styles;

pub use guard::SiteUrl;
pub use packed::{takes_gzip, PackedFile};
pub use site::{AdminSite, AdminSiteConfig};

pub const SERVICE_NAME: &str = "app-admin-web";
pub const DEFAULT_PORT: u16 = 3006;

/// The admin site on a port of its own. Everything but its secret address is an
/// unknown page, the root included; only the two probes answer.
pub fn own_port_router(site: AdminSite) -> Router {
    let probe = site.clone();
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route(
            "/ready",
            get(move || async move {
                if probe.ready().await {
                    (StatusCode::OK, "ok")
                } else {
                    (StatusCode::SERVICE_UNAVAILABLE, "unavailable")
                }
            }),
        )
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                [(CONTENT_TYPE, "text/plain; charset=utf-8")],
                "Not found",
            )
                .into_response()
        })
        .layer(middleware::from_fn(guard::plain_headers))
        .layer(middleware::from_fn(move |request, next| {
            serve_admin_site(site.clone(), request, next)
        }))
}

/// Middleware that puts the admin site in front of another site. It has to be
/// the outermost layer: its answers must not get the headers of the other site.
pub async fn serve_admin_site(
    site: AdminSite,
    request: Request<Body>,
    next: Next<Body>,
) -> Response {
    match site.handle(request).await {
        Ok(response) => response,
        Err(request) => next.run(request).await,
    }
}

/// Runs the admin site on its own port.
pub async fn serve() {
    platform_observability::init(SERVICE_NAME);

    let port = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let addr = platform_observability::listen_address(port).expect("invalid LISTEN_ADDRESS");
    let config = AdminSiteConfig::for_own_port().expect("invalid configuration of the admin site");
    config
        .auth
        .validate_runtime()
        .expect("invalid authentication runtime configuration");
    let site = AdminSite::new(config);
    let (address, upstreams) = (site.clone(), site.clone());
    let gateway = site.clone();
    Monitor::new()
        .needs("admin-address", move || {
            let site = address.clone();
            async move {
                let known = site.ready().await;
                known
                    .then_some(())
                    .ok_or_else(|| "the address is not known yet".to_string())
            }
        })
        .needs("admin-api", move || {
            let site = upstreams.clone();
            async move { site.admin_api_answers().await }
        })
        .needs("api-gateway", move || {
            let site = gateway.clone();
            async move { site.gateway_answers().await }
        })
        .start()
        .expect("invalid METRICS_PORT");
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    let server = axum::Server::bind(&addr)
        .serve(
            platform_observability::http::observe(own_port_router(site))
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(platform_observability::asked_to_stop());
    platform_observability::until_stopped(server)
        .await
        .expect("server failed");
}
