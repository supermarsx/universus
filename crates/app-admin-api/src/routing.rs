//! Several shards behind one admin API (SHD-015).
//!
//! Every shard has the routes of this service for itself, on its own database.
//! What is here chooses which of them answers a request, and joins the lists.
//! A shard that does not answer is named, and the others are shown.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, HttpBody};
use axum::extract::State;
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use platform_db::{Database, DirectoryError, Shard, ShardRouter};
use serde_json::{json, Map, Value};
use tower::ServiceExt;

use crate::response::error;
use crate::state::AppState;

pub const UNIVERSE_HEADER: &str = "x-universus-universe";
pub const SHARD_HEADER: &str = "x-universus-shard";
/// One slow shard must not keep the others from being shown.
const SHARD_TIME: Duration = Duration::from_secs(8);
const MAX_LIST_BYTES: usize = 32 * 1024 * 1024;
/// The routes that work on the directory, if it has a database of its own.
const DIRECTORY: &str = "directory";

/// Where the account of a request is. Nothing outside this process can set it.
#[derive(Clone)]
pub struct HomeShard {
    pub shard_id: String,
    pub database: Database,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// About the signed-in person, who is on one shard.
    Home,
    /// The same everywhere. Changed on the first shard, and copied from there.
    Platform,
    /// About the shards themselves.
    Directory,
    /// Rows of all shards.
    List,
    /// Rows of one shard.
    One,
}

const HOME: &[&str] = &[
    "/api/admin/session",
    "/api/admin/session/activation",
    // What one's own assistant asked for is where its token is.
    "/api/admin/mcp/requests",
    "/api/admin/mcp/requests/:id",
    "/api/admin/mcp/tokens",
    "/api/admin/mcp/tokens/:id",
];

/// Prefixes of the routes of common tables; see `universe_move_exceptions`.
const PLATFORM: &[&str] = &[
    "/api/admin/achievements",
    "/api/admin/ads",
    "/api/admin/anticheat/rules",
    "/api/admin/communications",
    "/api/admin/mcp/policy",
    "/api/admin/mcp/servers",
    "/api/admin/payments/codes",
    "/api/admin/payments/limits",
    "/api/admin/payments/packs",
    "/api/admin/payments/sales",
    "/api/admin/payments/settings",
    "/api/admin/permissions",
    "/api/admin/promotions",
    "/api/admin/roles",
    "/api/admin/security",
    "/api/admin/settings",
    "/api/admin/shop/items",
    "/api/admin/sign-in-providers",
    "/api/admin/status/incidents",
];

const LISTS: &[&str] = &[
    "/api/admin/anticheat/appeals",
    "/api/admin/anticheat/cases",
    "/api/admin/audit",
    "/api/admin/bots",
    "/api/admin/cases",
    "/api/admin/fleets/stuck",
    "/api/admin/grants",
    "/api/admin/maintenance",
    "/api/admin/mcp/approvals",
    "/api/admin/mcp/calls",
    "/api/admin/orders/failed",
    "/api/admin/payments/orders",
    "/api/admin/places",
    "/api/admin/shop/purchases",
    "/api/admin/staff",
    "/api/admin/universes",
    "/api/admin/users",
];

/// Whether a query asks for a later page. Its place in one shard's list means
/// nothing in that of another.
fn asks_for_a_page(query: &str) -> bool {
    query
        .split('&')
        .filter_map(|pair| pair.split('=').next())
        .any(|name| name.starts_with("before") || name.starts_with("after"))
}

fn reach(method: &Method, path: &str) -> Reach {
    let under = |prefix: &str| {
        path.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    if under("/api/admin/shards") {
        Reach::Directory
    } else if HOME.iter().any(|route| match route.strip_suffix("/:id") {
        Some(parent) => under(parent),
        None => *route == path,
    }) || under("/api/admin/privacy")
    {
        Reach::Home
    } else if path == "/api/admin/ads/counts" {
        Reach::One
    } else if PLATFORM.iter().any(|prefix| under(prefix)) {
        Reach::Platform
    } else if *method == Method::GET && LISTS.contains(&path) {
        Reach::List
    } else {
        Reach::One
    }
}

#[derive(Clone)]
struct Site {
    router: ShardRouter,
    /// By shard. Behind a lock only because a router can be copied, not shared.
    shards: Arc<std::sync::Mutex<HashMap<String, Router>>>,
}

/// `build` makes the routes for one database.
pub fn across_shards(state: &AppState, build: impl Fn(AppState) -> Router) -> Router {
    let router = state.router.clone();
    let mut shards: HashMap<String, Router> = router
        .shards()
        .iter()
        .map(|shard| {
            let state = state.on(shard.shard_id(), shard.database().clone());
            (shard.shard_id().to_string(), build(state))
        })
        .collect();
    let state = state.on(DIRECTORY, router.directory().clone());
    shards.insert(DIRECTORY.to_string(), build(state));
    Router::new().fallback(choose).with_state(Site {
        router,
        shards: Arc::new(std::sync::Mutex::new(shards)),
    })
}

fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "shard_unavailable")
}

fn directory_error(cause: DirectoryError) -> Response {
    if cause == DirectoryError::Moving {
        return error(StatusCode::SERVICE_UNAVAILABLE, "universe_moving");
    }
    tracing::warn!(%cause, "an admin request found no shard");
    unavailable()
}

impl Site {
    async fn ask(&self, shard_id: &str, request: Request<Body>) -> Response {
        let app = self
            .shards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(shard_id)
            .cloned();
        match app {
            Some(app) => match app.oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            },
            None => error(StatusCode::NOT_FOUND, "shard_unknown"),
        }
    }

    /// The shard that the page names. `None` if it names none.
    async fn named(&self, headers: &HeaderMap) -> Result<Option<Arc<Shard>>, Response> {
        let unknown = || error(StatusCode::NOT_FOUND, "shard_unknown");
        let text = |name: &str| {
            headers
                .get(name)
                .map(|value| value.to_str().unwrap_or_default().trim().to_string())
        };
        if let Some(universe) = text(UNIVERSE_HEADER) {
            let id = universe.parse::<i64>().map_err(|_| unknown())?;
            return match self.router.shard_of_universe(id).await {
                Ok(Some(shard)) => Ok(Some(shard)),
                Ok(None) => Err(unknown()),
                Err(cause) => Err(directory_error(cause)),
            };
        }
        let Some(shard_id) = text(SHARD_HEADER) else {
            return Ok(None);
        };
        let shard = self.router.shard(&shard_id).ok_or_else(unknown)?.clone();
        self.router.usable(&shard).await.map_err(directory_error)?;
        Ok(Some(shard))
    }

    /// The shard of the account that a token is for. The routes check the token
    /// and its session once more, there.
    async fn home(&self, request: &Request<Body>) -> Result<HomeShard, Response> {
        if let Some(home) = request.extensions().get::<HomeShard>() {
            return Ok(home.clone());
        }
        let unauthorized = || error(StatusCode::UNAUTHORIZED, "Unauthorized");
        let universe_id = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(platform_auth::extract_bearer_token)
            .and_then(|token| {
                platform_auth::validate_token(&platform_auth::AuthConfig::from_env(), token).ok()
            })
            .ok_or_else(unauthorized)?
            .universe_id
            .ok_or_else(|| error(StatusCode::FORBIDDEN, "permission_denied"))?;
        let shard = self
            .router
            .shard_of_universe(universe_id)
            .await
            .map_err(directory_error)?
            .ok_or_else(unauthorized)?;
        Ok(HomeShard {
            shard_id: shard.shard_id().to_string(),
            database: shard.database().clone(),
        })
    }

    async fn all(&self, request: Request<Body>) -> Response {
        let (parts, _) = request.into_parts();
        let mut sources: Vec<Option<Arc<Shard>>> =
            self.router.shards().iter().cloned().map(Some).collect();
        // What was done to the shards is on record in the directory.
        if parts.uri.path() == "/api/admin/audit" && !self.router.directory_is_embedded() {
            sources.push(None);
        }
        let mut answers = Vec::new();
        for shard in sources {
            let shard_id = shard
                .as_ref()
                .map_or(DIRECTORY, |shard| shard.shard_id())
                .to_string();
            let mut copy = Request::new(Body::empty());
            *copy.uri_mut() = parts.uri.clone();
            *copy.headers_mut() = parts.headers.clone();
            copy_extension::<HomeShard>(&parts.extensions, &mut copy);
            copy_extension::<platform_db::StaffActor>(&parts.extensions, &mut copy);
            copy_extension::<axum::extract::ConnectInfo<std::net::SocketAddr>>(
                &parts.extensions,
                &mut copy,
            );
            let site = self.clone();
            answers.push((
                shard_id.clone(),
                tokio::spawn(async move {
                    tokio::time::timeout(SHARD_TIME, async {
                        if let Some(shard) = &shard {
                            site.router.usable(shard).await.ok()?;
                        }
                        let response = site.ask(&shard_id, copy).await;
                        let status = response.status();
                        if status.is_server_error() {
                            return None;
                        }
                        Some((status, body_of(response).await?))
                    })
                    .await
                    .ok()
                    .flatten()
                }),
            ));
        }
        let mut data: Option<Map<String, Value>> = None;
        let mut missing = Vec::new();
        for (shard_id, answer) in answers {
            match answer.await.ok().flatten() {
                Some((StatusCode::OK, mut body)) => {
                    let Value::Object(mut part) = body["data"].take() else {
                        missing.push(shard_id);
                        continue;
                    };
                    for value in part.values_mut() {
                        name_rows(value, &shard_id);
                    }
                    match &mut data {
                        Some(data) => join(data, part),
                        None => data = Some(part),
                    }
                }
                // Refused, by one shard as by all: the rights are the same.
                Some((status, body)) => return (status, Json(body)).into_response(),
                None => missing.push(shard_id),
            }
        }
        let Some(mut data) = data else {
            return unavailable();
        };
        data.insert("unavailableShards".to_string(), json!(missing));
        crate::response::ok(Value::Object(data))
    }
}

fn copy_extension<T: Clone + Send + Sync + 'static>(
    from: &axum::http::Extensions,
    to: &mut Request<Body>,
) {
    if let Some(value) = from.get::<T>() {
        to.extensions_mut().insert(value.clone());
    }
}

async fn body_of(response: Response) -> Option<Value> {
    let mut body = response.into_body();
    let mut bytes = Vec::new();
    while let Some(chunk) = body.data().await {
        bytes.extend_from_slice(&chunk.ok()?);
        if bytes.len() > MAX_LIST_BYTES {
            return None;
        }
    }
    serde_json::from_slice(&bytes).ok()
}

/// Says on every row of a list where it is from.
fn name_rows(value: &mut Value, shard_id: &str) {
    if let Value::Array(rows) = value {
        for row in rows {
            if let Value::Object(row) = row {
                row.insert("shardId".to_string(), json!(shard_id));
            }
        }
    }
}

/// Lists follow each other, numbers that count something are added up. The rest
/// is that of the first shard that answered.
fn join(data: &mut Map<String, Value>, part: Map<String, Value>) {
    for (key, value) in part {
        match (data.get_mut(&key), value) {
            (Some(Value::Array(rows)), Value::Array(more)) => rows.extend(more),
            (Some(Value::Number(count)), Value::Number(more))
                if matches!(key.as_str(), "total" | "count") =>
            {
                if let (Some(a), Some(b)) = (count.as_i64(), more.as_i64()) {
                    *count = (a + b).into();
                }
            }
            (Some(_), _) => {}
            (None, value) => {
                data.insert(key, value);
            }
        }
    }
}

async fn choose(State(site): State<Site>, mut request: Request<Body>) -> Response {
    let first = site.router.first_shard().shard_id().to_string();
    let path = request.uri().path().to_string();
    // Health, readiness and the digest of the site's address.
    if !path.starts_with("/api/admin/") || path == crate::site_address::DIGEST_PATH {
        return site.ask(&first, request).await;
    }
    let named = match site.named(request.headers()).await {
        Ok(named) => named,
        Err(refusal) => return refusal,
    };
    let home = match site.home(&request).await {
        Ok(home) => home,
        Err(refusal) => return refusal,
    };
    let home_shard = home.shard_id.clone();
    request.extensions_mut().insert(home);
    match reach(request.method(), &path) {
        Reach::Home => site.ask(&home_shard, request).await,
        Reach::Directory if site.router.directory_is_embedded() => site.ask(&first, request).await,
        Reach::Directory => site.ask(DIRECTORY, request).await,
        Reach::Platform => {
            if named.is_some_and(|shard| !site.router.is_first(&shard)) {
                return error(StatusCode::CONFLICT, "platform_wide");
            }
            site.ask(&first, request).await
        }
        Reach::List if named.is_none() => {
            if request.uri().query().is_some_and(asks_for_a_page) {
                return error(StatusCode::CONFLICT, "shard_required");
            }
            site.all(request).await
        }
        // A number without its shard: never guess what is to be changed.
        // Somebody approves what they read here, so that is no guess either.
        Reach::One
            if named.is_none()
                && (request.method() != Method::GET
                    || path.starts_with("/api/admin/mcp/approvals/")) =>
        {
            error(StatusCode::CONFLICT, "shard_required")
        }
        Reach::List | Reach::One => {
            let shard = named.map_or(first, |shard| shard.shard_id().to_string());
            site.ask(&shard, request).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_route_has_its_reach() {
        for (method, path, expected) in [
            (Method::GET, "/api/admin/session", Reach::Home),
            (Method::DELETE, "/api/admin/mcp/tokens/5", Reach::Home),
            (Method::GET, "/api/admin/mcp/requests/5", Reach::Home),
            (Method::GET, "/api/admin/mcp/approvals", Reach::List),
            (Method::GET, "/api/admin/mcp/approvals/5", Reach::One),
            (Method::GET, "/api/admin/privacy/requests", Reach::Home),
            (
                Method::PUT,
                "/api/admin/ads/placements/top",
                Reach::Platform,
            ),
            (Method::GET, "/api/admin/ads/counts", Reach::One),
            (Method::GET, "/api/admin/shards", Reach::Directory),
            (Method::GET, "/api/admin/users", Reach::List),
            (Method::GET, "/api/admin/users/7", Reach::One),
            (Method::POST, "/api/admin/universes", Reach::One),
            (Method::GET, "/api/admin/settingsx", Reach::One),
            (
                Method::PUT,
                "/api/admin/communications/email",
                Reach::Platform,
            ),
            (
                Method::PUT,
                "/api/admin/sign-in-providers/discord/roles",
                Reach::Platform,
            ),
        ] {
            assert_eq!(reach(&method, path), expected, "{method} {path}");
        }
    }

    #[test]
    fn lists_are_joined_and_rows_say_where_they_are() {
        let part = |shard: &str, id: i64| {
            let mut value = json!([{"id": id}]);
            name_rows(&mut value, shard);
            Map::from_iter([
                ("users".to_string(), value),
                ("total".to_string(), json!(id)),
                ("limit".to_string(), json!(50)),
            ])
        };
        let mut data = part("shard-1", 1);
        join(&mut data, part("shard-2", 2));
        assert_eq!(
            Value::Object(data),
            json!({"users": [{"id": 1, "shardId": "shard-1"}, {"id": 2, "shardId": "shard-2"}],
                   "total": 3, "limit": 50})
        );
    }
}
