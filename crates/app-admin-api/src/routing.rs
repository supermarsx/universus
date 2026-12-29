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
use platform_db::{Database, DirectoryError, NumberError, Numbered, Shard, ShardRouter};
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
    /// About a row that the address names. Only one shard has its number.
    Row(Numbered, i64),
    /// About a universe that the address names.
    Universe(i64),
    /// Figures that are added up.
    Figures,
}

/// What the number after these prefixes is of.
const NUMBERED: &[(&str, Numbered)] = &[
    ("/api/admin/anticheat/appeals/", Numbered::BanAppeal),
    ("/api/admin/anticheat/cases/", Numbered::Case),
    ("/api/admin/anticheat/findings/", Numbered::Finding),
    ("/api/admin/bots/", Numbered::Account),
    ("/api/admin/cases/", Numbered::Case),
    ("/api/admin/chat/lines/", Numbered::ChatLine),
    ("/api/admin/deliveries/dead/", Numbered::Message),
    ("/api/admin/fleets/", Numbered::Fleet),
    ("/api/admin/grants/", Numbered::Grant),
    ("/api/admin/mcp/users/", Numbered::Account),
    (
        "/api/admin/orders/construction_queue/",
        Numbered::ConstructionOrder,
    ),
    ("/api/admin/orders/research_queue/", Numbered::ResearchOrder),
    ("/api/admin/orders/shipyard_queue/", Numbered::ShipyardOrder),
    (
        "/api/admin/payments/differences/",
        Numbered::PaymentDifference,
    ),
    ("/api/admin/payments/orders/", Numbered::PaymentOrder),
    ("/api/admin/planets/", Numbered::Planet),
    ("/api/admin/privacy/requests/", Numbered::PrivacyRequest),
    ("/api/admin/privacy/restrictions/", Numbered::Account),
    ("/api/admin/shop/purchases/", Numbered::Purchase),
    ("/api/admin/staff/", Numbered::Account),
    ("/api/admin/users/", Numbered::Account),
    ("/api/admin/views/", Numbered::StaffView),
];

/// The number after these is a universe.
const OF_UNIVERSES: &[&str] = &[
    "/api/admin/score-checks/",
    "/api/admin/seasons/",
    "/api/admin/universes/",
];

fn number_after(path: &str, prefix: &str) -> Option<i64> {
    path.strip_prefix(prefix)?.split('/').next()?.parse().ok()
}

/// The row that an address names.
pub fn row_in(path: &str) -> Option<(Numbered, i64)> {
    NUMBERED
        .iter()
        .find_map(|(prefix, what)| Some((*what, number_after(path, prefix)?)))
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
    // Its lines are of orders on all shards; the route gives each its own.
    "/api/admin/payments/reports",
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
    "/api/admin/anticheat/notes",
    "/api/admin/anticheat/trials",
    "/api/admin/audit",
    "/api/admin/bots",
    "/api/admin/bots/overview",
    "/api/admin/cases",
    "/api/admin/chat",
    "/api/admin/chat/channels",
    "/api/admin/deliveries/dead",
    "/api/admin/fleets/stuck",
    "/api/admin/grants",
    "/api/admin/maintenance",
    "/api/admin/mcp/approvals",
    "/api/admin/mcp/calls",
    "/api/admin/orders/failed",
    "/api/admin/payments/orders",
    "/api/admin/payments/reconciliation",
    "/api/admin/places",
    "/api/admin/privacy/holds",
    "/api/admin/privacy/requests",
    "/api/admin/shop/purchases",
    "/api/admin/staff",
    "/api/admin/universes",
    "/api/admin/users",
];

/// Figures of which one shard may withhold its part (ANA-003).
const STATISTICS: &str = "/api/admin/analytics";

const FIGURES: &[&str] = &[
    "/api/admin/ads/consent",
    "/api/admin/ads/counts",
    STATISTICS,
    "/api/admin/dashboard",
    "/api/admin/waiting",
];

/// Numbers in these answers that are not a part of a sum: who asks, what is the
/// same on every shard, and what the route has counted on all of them itself.
const NOT_ADDED: &[&str] = &[
    "adultAge",
    "askedSinceUnix",
    "incidentsOpen",
    "mcpApprovals",
    "otherApprovers",
    "userId",
    "version",
    "view",
];

/// What a row of figures is about.
const FIGURE_KEYS: &[&str] = &["day", "month", "feature", "days", "campaignId", "placement"];

/// Routes about one shard that answer from the first if none is named. What they
/// say is the same everywhere, or names its shard itself. Any other question
/// about one shard has to name it: the first may have another person or thing
/// with the same number.
const FROM_THE_FIRST: &[&str] = &[
    "/api/admin/monitoring",
    "/api/admin/revision",
    "/api/admin/status",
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
    }) {
        Reach::Home
    } else if *method == Method::GET && FIGURES.contains(&path) {
        Reach::Figures
    } else if PLATFORM.iter().any(|prefix| under(prefix)) {
        Reach::Platform
    } else if *method == Method::GET && LISTS.contains(&path) {
        Reach::List
    } else if let Some((what, number)) = row_in(path) {
        Reach::Row(what, number)
    } else if let Some(universe_id) = OF_UNIVERSES
        .iter()
        .find_map(|prefix| number_after(path, prefix))
    {
        Reach::Universe(universe_id)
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

    async fn all(&self, request: Request<Body>, figures: bool) -> Response {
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
                        match body_of(response).await {
                            Some(body) => Some((status, body)),
                            // The framework refuses a wrong query with a text.
                            None if status.is_client_error() => {
                                Some((status, json!({"status": "error", "error": "invalid_body"})))
                            }
                            None => None,
                        }
                    })
                    .await
                    .ok()
                    .flatten()
                }),
            ));
        }
        let mut data: Option<Value> = None;
        let mut missing = Vec::new();
        for (shard_id, answer) in answers {
            match answer.await.ok().flatten() {
                Some((StatusCode::OK, mut body)) => {
                    let mut part = body["data"].take();
                    if let (Value::Object(part), false) = (&mut part, figures) {
                        for value in part.values_mut() {
                            name_rows(value, &shard_id);
                        }
                    }
                    match (&mut data, part) {
                        (Some(data), part) if parts.uri.path() == STATISTICS => {
                            add_statistics(data, &part);
                        }
                        (Some(data), part) if figures => add_value(data, part),
                        (Some(Value::Object(data)), Value::Object(part)) => join(data, part),
                        (Some(_), _) => missing.push(shard_id),
                        (None, part) => data = Some(part),
                    }
                }
                // Refused, by one shard as by all: the rights are the same.
                Some((status, body)) => return (status, Json(body)).into_response(),
                None => missing.push(shard_id),
            }
        }
        match data {
            Some(Value::Object(mut data)) => {
                data.insert("unavailableShards".to_string(), json!(missing));
                crate::response::ok(Value::Object(data))
            }
            // There is no place to say that something is missing.
            Some(data) if missing.is_empty() => crate::response::ok(data),
            _ => unavailable(),
        }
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

/// Adds the figures of another shard. `null` is a figure that the person may not
/// see, or that one shard does not have.
fn add(sum: &mut Map<String, Value>, part: Map<String, Value>) {
    for (key, value) in part {
        match sum.get_mut(&key) {
            None => {
                sum.insert(key, value);
            }
            Some(known) if known.is_null() => *known = value,
            Some(_) if NOT_ADDED.contains(&key.as_str()) => {}
            Some(known) => add_value(known, value),
        }
    }
}

fn add_value(sum: &mut Value, part: Value) {
    match (sum, part) {
        (Value::Object(sum), Value::Object(part)) => add(sum, part),
        (Value::Array(rows), Value::Array(more)) => {
            for mut row in more {
                let has_key = FIGURE_KEYS.iter().any(|key| row.get(key).is_some());
                let same = rows.iter().position(|known| {
                    has_key && FIGURE_KEYS.iter().all(|key| known.get(key) == row.get(key))
                });
                if let Some(index) = same {
                    if let Some(figures) = row.as_object_mut() {
                        figures.retain(|key, _| !FIGURE_KEYS.contains(&key.as_str()));
                    }
                    add_value(&mut rows[index], row);
                } else if has_key || !rows.contains(&row) {
                    rows.push(row);
                }
            }
        }
        (Value::Number(count), Value::Number(more)) => {
            if let (Some(a), Some(b)) = (count.as_i64(), more.as_i64()) {
                *count = (a + b).into();
            }
        }
        _ => {}
    }
}

/// The tables of the statistics, and what a row of each is about.
const STATISTICS_TABLES: &[(&str, &str)] = &[
    ("days", "day"),
    ("months", "month"),
    ("retention", "days"),
    ("features", "feature"),
    ("pageViews", "page"),
];

/// Adds the statistics of another shard. `null` is a figure that a shard
/// withholds, because it is about too few people. Then the sum is withheld as
/// well: a number would look like that of all shards, and `null` is not 0.
fn add_statistics(sum: &mut Value, part: &Value) {
    for (table, key) in STATISTICS_TABLES {
        let (Some(rows), Some(more)) = (
            sum.get_mut(*table).and_then(Value::as_array_mut),
            part[*table].as_array(),
        ) else {
            continue;
        };
        // Every shard lists the same days, unless midnight came between two
        // answers. A feature or page is only listed where it was used.
        let sparse = matches!(*table, "features" | "pageViews");
        if !sparse {
            rows.retain(|row| more.iter().any(|other| other[*key] == row[*key]));
        }
        for other in more {
            let Some(row) = rows.iter_mut().find(|row| row[*key] == other[*key]) else {
                if sparse {
                    rows.push(other.clone());
                }
                continue;
            };
            for (name, figure) in row.as_object_mut().into_iter().flatten() {
                if name != key {
                    *figure = match (figure.as_i64(), other[name].as_i64()) {
                        (Some(known), Some(more)) => json!(known + more),
                        _ => Value::Null,
                    };
                }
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
    let to_directory = !site.router.directory_is_embedded()
        && *request.method() == Method::GET
        && matches!(
            path.as_str(),
            "/api/admin/audit" | "/api/admin/audit/export"
        )
        && request
            .headers()
            .get(SHARD_HEADER)
            .is_some_and(|name| name.as_bytes() == DIRECTORY.as_bytes());
    let named = if to_directory {
        None
    } else {
        match site.named(request.headers()).await {
            Ok(named) => named,
            Err(refusal) => return refusal,
        }
    };
    let home = match site.home(&request).await {
        Ok(home) => home,
        Err(refusal) => return refusal,
    };
    let home_shard = home.shard_id.clone();
    request.extensions_mut().insert(home);
    // What was done to the shards is a list of its own, with its own pages.
    if to_directory {
        return site.ask(DIRECTORY, request).await;
    }
    match reach(request.method(), &path) {
        Reach::Home => site.ask(&home_shard, request).await,
        // Not even one that is read is taken from the first shard: another
        // person may have the number there.
        Reach::Row(what, number) if named.is_none() => {
            match site.router.shard_with(what, number).await {
                Ok(Some(shard)) => site.ask(shard.shard_id(), request).await,
                Ok(None) => error(StatusCode::NOT_FOUND, "not_found"),
                Err(NumberError::Ambiguous) => error(StatusCode::CONFLICT, "shard_required"),
                Err(NumberError::Unavailable(cause)) => {
                    tracing::warn!(%cause, "a shard did not say whether it has a row");
                    unavailable()
                }
            }
        }
        Reach::Universe(universe_id) => match site.router.shard_of_universe(universe_id).await {
            Ok(Some(shard)) => {
                platform_observability::http::note_universe(universe_id);
                site.ask(shard.shard_id(), request).await
            }
            Ok(None) => error(StatusCode::NOT_FOUND, "not_found"),
            Err(cause) => directory_error(cause),
        },
        Reach::Figures if named.is_none() => site.all(request, true).await,
        Reach::Directory if site.router.directory_is_embedded() => site.ask(&first, request).await,
        Reach::Directory => site.ask(DIRECTORY, request).await,
        Reach::Platform
            if (matches!(
                path.as_str(),
                "/api/admin/settings" | "/api/admin/settings/reset" | "/api/admin/anticheat/rules"
            ) || path.starts_with("/api/admin/anticheat/rules/"))
                && request.headers().contains_key(UNIVERSE_HEADER) =>
        {
            match named {
                Some(shard) => site.ask(shard.shard_id(), request).await,
                None => error(StatusCode::CONFLICT, "shard_required"),
            }
        }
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
            site.all(request, false).await
        }
        // A question or a change without its shard: never guess what is meant.
        Reach::One
            if named.is_none()
                && !(request.method() == Method::GET
                    && FROM_THE_FIRST.contains(&path.as_str())) =>
        {
            error(StatusCode::CONFLICT, "shard_required")
        }
        Reach::List | Reach::One | Reach::Row(..) | Reach::Figures => {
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
            (Method::GET, "/api/admin/chat/channels", Reach::List),
            (Method::POST, "/api/admin/chat/channels", Reach::One),
            (
                Method::GET,
                "/api/admin/chat/channels/101/lines",
                Reach::One,
            ),
            (
                Method::POST,
                "/api/admin/chat/channels/101/lines",
                Reach::One,
            ),
            (Method::GET, "/api/admin/session", Reach::Home),
            (Method::DELETE, "/api/admin/mcp/tokens/5", Reach::Home),
            (Method::GET, "/api/admin/mcp/requests/5", Reach::Home),
            (Method::GET, "/api/admin/mcp/approvals", Reach::List),
            (Method::GET, "/api/admin/mcp/approvals/5", Reach::One),
            (Method::GET, "/api/admin/privacy/requests", Reach::List),
            (Method::GET, "/api/admin/privacy/holds", Reach::List),
            (Method::POST, "/api/admin/privacy/holds", Reach::One),
            (Method::GET, "/api/admin/privacy/bot-removals", Reach::One),
            (
                Method::POST,
                "/api/admin/privacy/bot-removals/approval",
                Reach::One,
            ),
            (Method::POST, "/api/admin/privacy/retention/run", Reach::One),
            (
                Method::GET,
                "/api/admin/privacy/requests/5",
                Reach::Row(Numbered::PrivacyRequest, 5),
            ),
            (Method::GET, "/api/admin/staff", Reach::List),
            (
                Method::POST,
                "/api/admin/staff/7/roles",
                Reach::Row(Numbered::Account, 7),
            ),
            (
                Method::DELETE,
                "/api/admin/staff/7/roles/3",
                Reach::Row(Numbered::Account, 7),
            ),
            (Method::GET, "/api/admin/grants", Reach::List),
            (
                Method::POST,
                "/api/admin/grants/5/decision",
                Reach::Row(Numbered::Grant, 5),
            ),
            (
                Method::POST,
                "/api/admin/users/7/badges/3",
                Reach::Row(Numbered::Account, 7),
            ),
            (Method::GET, "/api/admin/score-checks/3", Reach::Universe(3)),
            (Method::GET, "/api/admin/dashboard", Reach::Figures),
            (Method::GET, "/api/admin/bots/overview", Reach::List),
            (Method::POST, "/api/admin/bots/pause", Reach::One),
            (
                Method::PUT,
                "/api/admin/ads/placements/top",
                Reach::Platform,
            ),
            (Method::GET, "/api/admin/ads/counts", Reach::Figures),
            (Method::GET, "/api/admin/shards", Reach::Directory),
            (Method::GET, "/api/admin/users", Reach::List),
            (
                Method::GET,
                "/api/admin/users/7",
                Reach::Row(Numbered::Account, 7),
            ),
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
    fn figures_are_added_up() {
        let object = |value: Value| match value {
            Value::Object(object) => object,
            other => panic!("{other}"),
        };
        let mut sum = object(json!({
            "userId": 7, "players": 3, "fleets": {"stuck": 1}, "cases": null, "incidentsOpen": 1,
            "days": [{"day": "2026-12-22", "active": 1}],
            "retention": [{"days": 7, "returned": 2}],
        }));
        add(
            &mut sum,
            object(json!({
                "userId": 7, "players": 4, "fleets": {"stuck": 2}, "cases": 5, "incidentsOpen": 1,
                "days": [{"day": "2026-12-22", "active": 2}, {"day": "2026-12-23", "active": 9}],
                "retention": [{"days": 7, "returned": 1}],
            })),
        );
        assert_eq!(
            Value::Object(sum),
            json!({
                "userId": 7, "players": 7, "fleets": {"stuck": 3}, "cases": 5, "incidentsOpen": 1,
                "days": [{"day": "2026-12-22", "active": 3}, {"day": "2026-12-23", "active": 9}],
                "retention": [{"days": 7, "returned": 3}],
            })
        );
    }

    #[test]
    fn anonymous_pages_sum_by_name_without_dropping_single_shard_pages() {
        let mut totals = json!({"pageViews":[{"page":"fleet","views":7},{"page":"chat","views":1}],"pageViewDays":30});
        add_statistics(
            &mut totals,
            &json!({"pageViews":[{"page":"fleet","views":4},{"page":"moons","views":2}],"pageViewDays":30}),
        );
        assert_eq!(
            totals,
            json!({"pageViews":[{"page":"fleet","views":11},{"page":"chat","views":1},{"page":"moons","views":2}],"pageViewDays":30})
        );
    }

    /// ANA-003: in either order, and for the third shard as for the second.
    #[test]
    fn a_withheld_part_withholds_the_sum_of_the_statistics() {
        let of = |active: Value, returned: Value, features: Value| {
            json!({
                "days": [{"day": "2026-12-22", "registrations": 2, "active": active}],
                "months": [{"month": "2026-12", "registrations": 0, "active": 9}],
                "retention": [{"days": 7, "registered": 20, "returned": returned}],
                "features": features,
                "featureDays": 30, "smallestGroup": 5, "onlyWithConsent": ["active"],
            })
        };
        let parts = [
            of(
                json!(6),
                json!(null),
                json!([{"feature": "galaxy", "uses": 8}]),
            ),
            of(
                json!(null),
                json!(7),
                json!([{"feature": "galaxy", "uses": 9}, {"feature": "market", "uses": null}]),
            ),
            of(
                json!(8),
                json!(9),
                json!([{"feature": "chat", "uses": 5}, {"feature": "market", "uses": 5}]),
            ),
        ];
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
            let mut sum = parts[order[0]].clone();
            add_statistics(&mut sum, &parts[order[1]]);
            add_statistics(&mut sum, &parts[order[2]]);
            let features = sum["features"].as_array_mut().unwrap();
            features.sort_by_key(|row| row["feature"].to_string());
            assert_eq!(
                sum,
                json!({
                    "days": [{"day": "2026-12-22", "registrations": 6, "active": null}],
                    "months": [{"month": "2026-12", "registrations": 0, "active": 27}],
                    "retention": [{"days": 7, "registered": 60, "returned": null}],
                    "features": [{"feature": "chat", "uses": 5}, {"feature": "galaxy", "uses": 17},
                                 {"feature": "market", "uses": null}],
                    "featureDays": 30, "smallestGroup": 5, "onlyWithConsent": ["active"],
                }),
                "{order:?}"
            );
        }
        // Midnight came between the two answers: a day of one shard is no sum.
        let (mut before, mut after) = (parts[0].clone(), parts[2].clone());
        before["days"] = json!([{"day": "2026-12-21", "registrations": 1, "active": 6},
                                {"day": "2026-12-22", "registrations": 1, "active": 6}]);
        after["days"] = json!([{"day": "2026-12-22", "registrations": 1, "active": 6},
                               {"day": "2026-12-23", "registrations": 1, "active": 6}]);
        add_statistics(&mut before, &after);
        assert_eq!(
            before["days"],
            json!([{"day": "2026-12-22", "registrations": 2, "active": 12}])
        );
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
