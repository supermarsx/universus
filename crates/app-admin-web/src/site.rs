//! The one way into the admin site, for both modes.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use platform_auth::{AuthConfig, TrustedProxies, FORWARDED_FOR_HEADER, LANGUAGE_COOKIE};
use platform_observability::http::Route;

use crate::address::SiteAddress;
use crate::guard::{add_headers, SiteUrl};
use crate::locale::{self, Locale};
use crate::session::{self, Visitor};
use crate::{assets, layout, pages, proxy, SERVICE_NAME};

const DEFAULT_SITE_URL: &str = "http://localhost:4305";
const LOCAL_AUDIENCE: &str = "universus";

/// Where the site is and whom it asks.
#[derive(Debug, Clone)]
pub struct AdminSiteConfig {
    pub site_url: SiteUrl,
    pub shared_port: bool,
    /// Where players open the game, for the link of a staff view. `None`: the
    /// site offers no link.
    pub game_url: Option<String>,
    /// Without a slash at the end.
    pub admin_api_url: String,
    pub gateway_url: String,
    /// Checks the tokens of the admin site.
    pub auth: AuthConfig,
    /// Machines whose `X-Forwarded-For` names the browser.
    pub proxies: TrustedProxies,
}

impl AdminSiteConfig {
    /// Reads `ADMIN_SITE_URL`, `PUBLIC_SITE_URL` (optional), `ADMIN_API_URL`, `API_GATEWAY_URL`,
    /// `TRUSTED_PROXIES` and the authentication settings.
    pub fn for_own_port() -> Result<Self, String> {
        let site_url = setting("ADMIN_SITE_URL").unwrap_or_else(|| DEFAULT_SITE_URL.to_string());
        let game_url = setting(platform_auth::PUBLIC_SITE_URL_ENV)
            .map(|url| SiteUrl::parse(platform_auth::PUBLIC_SITE_URL_ENV, &url))
            .transpose()?;
        Self::new(
            SiteUrl::parse("ADMIN_SITE_URL", &site_url)?,
            game_url,
            false,
        )
    }

    /// For the player site: `None` unless `ADMIN_SITE_SHARED_PORT` is true. The
    /// address of the site is then its `PUBLIC_SITE_URL`.
    pub fn for_shared_port() -> Result<Option<Self>, String> {
        match setting("ADMIN_SITE_SHARED_PORT").as_deref() {
            None | Some("false") => return Ok(None),
            Some("true") => {}
            Some(_) => return Err("ADMIN_SITE_SHARED_PORT must be true or false".to_string()),
        }
        // Production-like runs may use http on this machine, so this does not
        // go through `public_site_url`.
        let name = platform_auth::PUBLIC_SITE_URL_ENV;
        let site_url = setting(name).ok_or_else(|| format!("{name} is required"))?;
        let site_url = SiteUrl::parse(name, &site_url)?;
        Self::new(site_url.clone(), Some(site_url), true).map(Some)
    }

    fn new(
        site_url: SiteUrl,
        game_url: Option<SiteUrl>,
        shared_port: bool,
    ) -> Result<Self, String> {
        let upstream = |name: &str, default: &str| {
            setting(name)
                .unwrap_or_else(|| default.to_string())
                .trim_end_matches('/')
                .to_string()
        };
        Ok(Self {
            site_url,
            shared_port,
            game_url: game_url.map(|url| url.origin()),
            admin_api_url: upstream("ADMIN_API_URL", "http://127.0.0.1:3001"),
            gateway_url: upstream("API_GATEWAY_URL", "http://127.0.0.1:3000"),
            auth: staff_auth(AuthConfig::from_env()),
            proxies: TrustedProxies::from_env()?,
        })
    }
}

/// The player site has another audience, whose tokens are worth nothing here.
/// Local runs know only one.
fn staff_auth(auth: AuthConfig) -> AuthConfig {
    if auth.legacy_hmac_enabled && auth.expected_audience == LOCAL_AUDIENCE {
        return auth;
    }
    AuthConfig {
        expected_audience: SERVICE_NAME.to_string(),
        ..auth
    }
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(crate) struct Inner {
    pub(crate) config: AdminSiteConfig,
    pub(crate) client: reqwest::Client,
    pub(crate) address: SiteAddress,
    pub(crate) updates: tokio::sync::broadcast::Sender<String>,
}

#[derive(Clone)]
pub struct AdminSite(Arc<Inner>);

/// A request that passed the guards. Holds the secret address.
pub(crate) struct Visit {
    /// `/` and the address, without a slash at the end.
    pub(crate) base: String,
    /// What follows it, starting with a slash.
    pub(crate) path: String,
    pub(crate) method: Method,
    pub(crate) headers: HeaderMap,
    /// The address of the browser.
    pub(crate) client_address: Option<String>,
    pub(crate) game_url: Option<String>,
    pub(crate) locale: &'static Locale,
}

impl AdminSite {
    /// Needs a running Tokio runtime: it keeps the digest of the address up to
    /// date in the background.
    pub fn new(config: AdminSiteConfig) -> Self {
        crate::assets::prepare();
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("HTTP client");
        Self(Arc::new(Inner {
            updates: tokio::sync::broadcast::channel(64).0,
            address: SiteAddress::new(client.clone(), &config.admin_api_url),
            config,
            client,
        }))
    }

    /// Whether the address is known, so that the site can be opened.
    pub async fn ready(&self) -> bool {
        self.0.address.is_known()
    }

    pub(crate) async fn admin_api_answers(&self) -> Result<(), String> {
        self.probe(&self.0.config.admin_api_url).await
    }

    pub(crate) async fn gateway_answers(&self) -> Result<(), String> {
        self.probe(&self.0.config.gateway_url).await
    }

    async fn probe(&self, address: &str) -> Result<(), String> {
        self.0
            .client
            .get(format!("{address}/ready"))
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map(|_| ())
            .map_err(|error| error.without_url().to_string())
    }

    /// Answers a request for the admin site. Any other comes back unchanged,
    /// and so does one that names the address but was sent by another site.
    pub async fn handle(&self, request: Request<Body>) -> Result<Response, Request<Body>> {
        let site = &self.0;
        let path = request.uri().path();
        let after = path.strip_prefix('/').unwrap_or(path);
        let segment = after.split('/').next().unwrap_or_default();
        if !site.address.matches(segment) {
            return Err(request);
        }
        if !site
            .config
            .site_url
            .accepts(request.method(), request.headers(), request.uri())
        {
            return Err(request);
        }
        let mut response = match site.address.confirm(segment).await {
            Ok(false) => return Err(request),
            Ok(true) => {
                let base = format!("/{segment}");
                let path = match &after[segment.len()..] {
                    "" => "/",
                    rest => rest,
                }
                .to_string();
                site.answer(base, path, request).await
            }
            Err(error) => {
                tracing::error!(%error, "the address of the admin site cannot be checked");
                let text = locale::of_request(request.headers()).text("admin.unreachable");
                (StatusCode::SERVICE_UNAVAILABLE, text).into_response()
            }
        };
        add_headers(&mut response, site.config.site_url.https());
        // The path holds the secret, and the router does not know these pages.
        response.extensions_mut().insert(Route("admin site"));
        Ok(response)
    }
}

impl Inner {
    async fn answer(
        self: &Arc<Self>,
        base: String,
        path: String,
        request: Request<Body>,
    ) -> Response {
        let visit = Visit {
            base,
            path,
            method: request.method().clone(),
            headers: request.headers().clone(),
            client_address: self.client_address(&request).await,
            game_url: self.config.game_url.clone(),
            locale: locale::of_request(request.headers()),
        };
        if visit.path == "/live" {
            return crate::live::upgrade(self.clone(), visit, request).await;
        }
        if let Some(path) = visit.path.strip_prefix("/api/") {
            let path = format!("/api/{path}");
            let response = proxy::forward(self, &visit, &path, request).await;
            if response.status().is_success()
                && path.starts_with("/api/admin/")
                && !path.starts_with("/api/admin/session")
                && !matches!(visit.method, Method::GET | Method::HEAD)
            {
                let origin = visit
                    .headers
                    .get("x-admin-tab")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                let _ = self.updates.send(origin.chars().take(64).collect());
            }
            return response;
        }
        if let (&Method::POST, Some(tag)) = (&visit.method, visit.path.strip_prefix("/language/")) {
            return self.choose_language(tag);
        }
        if !matches!(visit.method, Method::GET | Method::HEAD) {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        if visit.path == "/alive" {
            // Open pages ask this, so that they notice a new address. It is no
            // use of the session, which would otherwise never become idle.
            return StatusCode::NO_CONTENT.into_response();
        }
        if let Some(name) = visit.path.strip_prefix("/assets/") {
            return assets::serve(name, &visit.headers);
        }
        match session::visitor(self, &visit).await {
            Visitor::Staff(staff) => pages::render(&visit, &staff),
            other => layout::outside(&visit, other),
        }
    }

    /// Saves the language for a year, for both sites if they share an address.
    /// The cookie tells nothing about this site: the player site sets the same.
    fn choose_language(&self, tag: &str) -> Response {
        let Some(locale) = locale::find(tag) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let secure = if self.config.site_url.https() {
            "; Secure"
        } else {
            ""
        };
        let cookie = format!(
            "{LANGUAGE_COOKIE}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000{secure}",
            locale.tag
        );
        (StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]).into_response()
    }

    async fn client_address(&self, request: &Request<Body>) -> Option<String> {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()?
            .0
            .ip();
        let forwarded: Vec<String> = request
            .headers()
            .get_all(FORWARDED_FOR_HEADER)
            .iter()
            .map(|value| value.to_str().unwrap_or_default().to_string())
            .collect();
        let client = self
            .config
            .proxies
            .client_address(peer, forwarded.iter().map(String::as_str))
            .await;
        Some(client.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_of_the_player_site_are_for_another_audience() {
        let player_site = AuthConfig {
            legacy_hmac_enabled: false,
            expected_audience: "app-web-frontend".to_string(),
            ..AuthConfig::default()
        };
        assert_eq!(staff_auth(player_site).expected_audience, SERVICE_NAME);
        assert_eq!(
            staff_auth(AuthConfig::default()).expected_audience,
            LOCAL_AUDIENCE
        );
    }
}
