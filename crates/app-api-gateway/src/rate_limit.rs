//! Request rate limits (SEC-008, SEC-009), shared by all instances through
//! the cache, and with the MCP gateway, which sends its requests through here too.
//!
//! Runs after authorization, so validated claims are in the request extensions,
//! and before shard selection, so a refused request never touches a shard.
//!
//! What must hold even when nothing but PostgreSQL is there is counted in
//! PostgreSQL: failed logins, registrations, probes, listings and messages that
//! were sent. The limits here come on top. When the cache is away, each instance
//! goes on with a count of its own (SEC-010).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, FromRequest, MatchedPath};
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use platform_auth::Claims;
use platform_db::{Database, RepeatableCommand, StaffError};
use platform_policy::{Limit, RateLimiter};
use serde_json::{json, Value};

use crate::accounts::AccountRepository;
use crate::response::{refused, service_unavailable};

/// SEC-007. Routes with another need set their own limit.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// How long a changed setting takes to count.
const SETTINGS_FOR: Duration = Duration::from_secs(10);
const SETTINGS_TIMEOUT: Duration = Duration::from_secs(2);

/// Watched by machines, which must never be refused.
const UNLIMITED: &[&str] = &["/health", "/api/health", "/ready"];

const LAUNCHES: &str = "fleet.launches_per_hour";
const MESSAGES: &str = "messages.per_minute";
const CHAT: &str = "chat.attempts_per_minute";
const REQUESTS: &str = "limits.requests_per_minute";
const CHANGES: &str = "limits.changes_per_minute";
const PUBLIC: &str = "limits.public_requests_per_minute";
const SIGN_IN: &str = "limits.sign_in_requests_per_minute";

/// Settings with the values that count until the database has answered.
const DEFAULTS: &[(&str, u32)] = &[
    (LAUNCHES, 30),
    (MESSAGES, 10),
    (CHAT, 30),
    (REQUESTS, 600),
    (CHANGES, 120),
    (PUBLIC, 3_000),
    (SIGN_IN, 60),
];

/// Routes with a limit of their own, on top of the general ones: the name of
/// what is counted, requests and seconds. Routes with the same name count
/// together, per player, or per address where nobody is signed in. Every
/// request counts, also a refused one.
#[rustfmt::skip]
const ROUTES: &[(&Method, &str, &str, u32, u32)] = &[
    // The gateways are asked for a page each time.
    (&Method::POST, "/api/funding/checkout", "checkout", 10, 60),
    (&Method::POST, "/api/funding/portal", "funding-portal", 10, 60),
    (&Method::PUT, "/api/funding/currency", "funding-currency", 20, 60),
    (&Method::POST, "/api/payments/orders", "checkout", 10, 60),
    (&Method::POST, "/api/payments/orders/:id/checkout", "checkout", 10, 60),
    (&Method::POST, "/api/payments/orders/:id/check", "payment-check", 30, 60),
    (&Method::POST, "/api/shop/quote", "shop-quote", 60, 60),
    (&Method::POST, "/api/shop/custom-purchases", "purchases", 30, 60),
    (&Method::POST, "/api/shop/purchases", "purchases", 30, 60),
    (&Method::POST, "/api/shop/gifts/:id", "purchases", 30, 60),
    // Names can be guessed here.
    (&Method::POST, "/api/acs/:group_id/invitations", "invitations", 30, 60),
    // The holder of an appeal token has no session.
    (&Method::POST, "/api/appeals", "appeals", 5, 3_600),
    (&Method::POST, "/api/appeals/status", "appeal-status", 30, 60),
    // Every page of the game asks once.
    (&Method::GET, "/api/status", "status", 120, 60),
    (&Method::POST, "/api/account/household", "household", 10, 3_600),
    (&Method::DELETE, "/api/account/household", "household", 10, 3_600),
    (&Method::GET, "/api/leaderboard", "rankings", 60, 60),
    (&Method::GET, "/api/leaderboard/players", "rankings", 60, 60),
    (&Method::GET, "/api/leaderboard/alliances", "rankings", 60, 60),
    (&Method::GET, "/api/leaderboard/global", "rankings", 60, 60),
    (&Method::GET, "/api/leaderboard/history", "rankings", 60, 60),
    (&Method::GET, "/api/users/leaderboard", "rankings", 60, 60),
    (&Method::GET, "/api/users/:user_id/profile", "rankings", 60, 60),
    (&Method::POST, "/api/users/:user_id/profile-view", "profile-views", 60, 60),
    (&Method::PUT, "/api/users/me/profile-visibility", "profile-visibility", 20, 60),
    (&Method::PUT, "/api/achievements/badges/shown", "badges", 10, 60),
    // Each names a code somebody may be guessing. Wrong ones are also counted in
    // the database, 10 an hour.
    (&Method::POST, "/api/shop-enhanced/promotions/validate", "promotions", 20, 60),
    (&Method::POST, "/api/shop-enhanced/promotions/redeem", "promotions", 20, 60),
    (&Method::POST, "/api/shop-enhanced/purchases", "purchases", 30, 60),
    (&Method::GET, "/api/shop-enhanced/matrix/progress", "matrix", 30, 60),
    (&Method::POST, "/api/shop-enhanced/matrix/visit", "matrix", 30, 60),
    (&Method::POST, "/api/shop-enhanced/matrix/claim", "matrix", 30, 60),
    (&Method::GET, "/api/shop-enhanced/worn", "worn", 120, 60),
    (&Method::GET, "/api/ads/page", "ad-pages", 120, 60),
    (&Method::POST, "/api/ads/slots", "ad-slots", 60, 60),
    // Clicks are counted for the advertiser.
    (&Method::POST, "/api/ads/clicks", "ad-clicks", 20, 60),
    (&Method::PUT, "/api/privacy/advertising", "ad-consent", 20, 60),
    // The largest battles keep a processor busy for a moment.
    (&Method::POST, "/api/combat/simulate", "simulator", 10, 60),
    (&Method::POST, "/api/fleet/expedition-calculator", "expedition-plan", 30, 60),
];

/// Requests that change nothing although they are no GET, because the question
/// is in their body, and those that the pages send by themselves. Looking at a
/// page must never use up the changes of a player. They count as requests.
const NO_CHANGES: &[(&Method, &str)] = &[
    // Prices, previews and searches.
    (&Method::POST, "/api/acs/:group_id/preview"),
    (&Method::POST, "/api/combat/simulate"),
    (&Method::POST, "/api/debris/search"),
    (&Method::POST, "/api/fleet/preview"),
    (&Method::POST, "/api/fleet/expedition-calculator"),
    (&Method::POST, "/api/marketplace/listings/quote"),
    (&Method::POST, "/api/marketplace/listings/auto-match/quote"),
    (&Method::POST, "/api/marketplace/listings/:id/quote"),
    (&Method::POST, "/api/mcp/oauth/check"),
    (&Method::POST, "/api/missiles/preview"),
    (&Method::POST, "/api/planets/:planet_id/build-quote"),
    (&Method::POST, "/api/planets/:planet_id/scrap/quote"),
    (&Method::POST, "/api/planets/:planet_id/production-preview"),
    (&Method::POST, "/api/privacy/requests/:request_id/download"),
    (&Method::POST, "/api/research/:tech_id/cost"),
    (&Method::POST, "/api/shipyard/:planet_id/build-preview"),
    (&Method::POST, "/api/shop/quote"),
    (&Method::POST, "/api/shop-enhanced/promotions/validate"),
    // Sent by a page that is only looked at.
    (&Method::POST, "/api/ads/slots"),
    (&Method::POST, "/api/analytics/events"),
    (&Method::POST, "/api/auth/refresh"),
    (&Method::POST, "/api/messages/read"),
    (&Method::POST, "/api/payments/orders/:id/check"),
    (&Method::POST, "/api/shop-enhanced/matrix/visit"),
];

/// Payment gateways send their notices in bursts from few addresses. They have
/// a count of their own, and always at least this many a minute.
const NOTICES: &str = "/api/webhooks/payments/:provider";
const NOTICES_PER_MINUTE: u32 = 600;

type Values = Arc<HashMap<String, u32>>;
/// By shard, because each has its own settings, and when they were read.
type KnownValues = HashMap<Option<String>, (Instant, Values)>;

#[derive(Clone)]
pub struct RateLimits {
    limiter: RateLimiter,
    settings: Arc<Mutex<KnownValues>>,
}

impl RateLimits {
    pub fn new(limiter: RateLimiter) -> Self {
        Self {
            limiter,
            settings: Arc::default(),
        }
    }

    /// Counts in the cache if `CACHE_URL` is set. Does not start with an address
    /// that cannot be one.
    pub fn from_environment() -> Self {
        Self::new(RateLimiter::from_env().expect("invalid rate limit configuration"))
    }

    pub(crate) fn limiter(&self) -> &RateLimiter {
        &self.limiter
    }

    async fn values(&self, accounts: Option<&AccountRepository>) -> Values {
        let shard = accounts
            .and_then(AccountRepository::shard)
            .map(|shard| shard.shard_id().to_string());
        let known = {
            let mut settings = self.locked();
            match settings.get_mut(&shard) {
                Some((read_at, values)) if read_at.elapsed() < SETTINGS_FOR => {
                    return values.clone();
                }
                Some((read_at, values)) => {
                    // The others go on with these while this request asks.
                    *read_at = Instant::now();
                    values.clone()
                }
                None => Arc::default(),
            }
        };
        let database = accounts.and_then(|accounts| {
            accounts
                .durable()
                .or_else(|_| accounts.directory())
                .ok()
                .cloned()
        });
        let Some(database) = database else {
            return known;
        };
        let values = match read_settings(&database).await {
            Ok(values) => Arc::new(values),
            Err(error) => {
                tracing::warn!(%error, "rate limit settings not read: the last known ones count");
                known
            }
        };
        self.locked()
            .insert(shard, (Instant::now(), values.clone()));
        values
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, KnownValues> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn read_settings(database: &Database) -> Result<HashMap<String, u32>, String> {
    let keys: Vec<&str> = DEFAULTS.iter().map(|(key, _)| *key).collect();
    tokio::time::timeout(SETTINGS_TIMEOUT, database.whole_settings(&keys))
        .await
        .map_err(|_| "no answer in time".to_string())?
        .map_err(|error| error.to_string())
}

/// What a request counts towards: a name, who, and the setting with its window.
struct Counted {
    key: String,
    setting: &'static str,
    seconds: u32,
}

/// A request that counts as an attempt of one kind of action.
#[derive(Clone, Copy)]
struct Action {
    command: RepeatableCommand,
    setting: &'static str,
    seconds: u32,
    /// Whether an attempt that the game refused counts. One that was only
    /// repeated, that failed with 503, or that was no valid request in the
    /// first place never does.
    counts_refusals: bool,
    /// Says in the answer that nothing new happened.
    replay_flag: &'static str,
    /// What the route says when the database does not answer.
    unavailable: &'static str,
}

fn action_of(method: &Method, path: &str) -> Option<Action> {
    if *method != Method::POST {
        return None;
    }
    match path {
        // Joining an attack launches a fleet like any other.
        "/api/fleet/send" | "/api/acs/:group_id/join" => Some(Action {
            command: RepeatableCommand::FleetLaunch,
            setting: LAUNCHES,
            seconds: 3_600,
            counts_refusals: false,
            replay_flag: "idempotentReplay",
            unavailable: "Fleet repository is unavailable",
        }),
        "/api/messages/send" | "/api/messages/:message_id/edit" => Some(Action {
            command: RepeatableCommand::Message,
            setting: MESSAGES,
            seconds: 60,
            counts_refusals: true,
            replay_flag: "alreadySent",
            unavailable: "Messages are unavailable",
        }),
        "/api/chat/channels/:channel_id/lines" | "/api/chat/lines/:line_id/edit" => Some(Action {
            command: RepeatableCommand::ChatLine,
            setting: CHAT,
            seconds: 60,
            counts_refusals: true,
            replay_flag: "alreadySent",
            unavailable: "Chat is unavailable",
        }),
        _ => None,
    }
}

fn who_of(request: &Request<Body>) -> String {
    match request.extensions().get::<Claims>() {
        Some(claims) => person(claims),
        None => request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map_or_else(|| "unknown".to_string(), |peer| network(&peer.0)),
    }
}

fn route_limit(method: &Method, path: &str, who: &str) -> Option<(String, Limit)> {
    let (_, _, name, calls, seconds) = ROUTES
        .iter()
        .find(|(of, route, ..)| *of == method && *route == path)?;
    let limit = Limit {
        calls: *calls,
        seconds: *seconds,
    };
    Some((format!("{name}:{who}"), limit))
}

fn counted(request: &Request<Body>, path: &str) -> Vec<Counted> {
    let who = who_of(request);
    let changes = !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) && !NO_CHANGES.contains(&(request.method(), path));
    if let Some(claims) = request.extensions().get::<Claims>() {
        if claims.is_service_token() {
            return Vec::new();
        }
        let mut counted = vec![Counted {
            key: format!("requests:{who}"),
            setting: REQUESTS,
            seconds: 60,
        }];
        if changes {
            counted.push(Counted {
                key: format!("changes:{who}"),
                setting: CHANGES,
                seconds: 60,
            });
        }
        return counted;
    }
    if path == NOTICES {
        return vec![Counted {
            key: format!("payment-notices:{who}"),
            setting: PUBLIC,
            seconds: 60,
        }];
    }
    let mut counted = vec![Counted {
        key: format!("public:{who}"),
        setting: PUBLIC,
        seconds: 60,
    }];
    // Every open page refreshes its session by itself.
    if changes && path.starts_with("/api/auth/") {
        counted.push(Counted {
            key: format!("sign-in:{who}"),
            setting: SIGN_IN,
            seconds: 60,
        });
    }
    counted
}

/// Account numbers repeat between shards, so the universe is part of the name.
fn person(claims: &Claims) -> String {
    format!("{}:{}", claims.universe_id.unwrap_or_default(), claims.sub)
}

/// One household has a /64 of IPv6 addresses to itself.
fn network(address: &SocketAddr) -> String {
    match address.ip().to_canonical() {
        std::net::IpAddr::V4(address) => address.to_string(),
        std::net::IpAddr::V6(address) => {
            let parts = address.segments();
            format!(
                "{:x}:{:x}:{:x}:{:x}",
                parts[0], parts[1], parts[2], parts[3]
            )
        }
    }
}

pub async fn enforce_rate_limits(mut request: Request<Body>, next: Next<Body>) -> Response {
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_string())
        .unwrap_or_default();
    if UNLIMITED.contains(&path.as_str()) {
        return next.run(request).await;
    }
    // One that does not say how long it is ends at the limit of the router.
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|length| length.to_str().ok()?.parse::<usize>().ok());
    if declared.is_some_and(|length| length > MAX_BODY_BYTES) {
        return refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The request is larger than 1 MiB",
        );
    }
    let Some(limits) = request.extensions().get::<RateLimits>().cloned() else {
        tracing::error!("the router has no rate limits");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let counted = counted(&request, &path);
    if counted.is_empty() {
        return next.run(request).await;
    }
    let accounts = request.extensions().get::<AccountRepository>().cloned();
    let values = limits.values(accounts.as_ref()).await;
    let limit = |setting: &str, seconds: u32| {
        let default = DEFAULTS
            .iter()
            .find(|(key, _)| *key == setting)
            .map_or(1, |(_, value)| *value);
        Limit {
            calls: values.get(setting).copied().unwrap_or(default),
            seconds,
        }
    };
    let mut wanted: Vec<_> = counted
        .into_iter()
        .map(|counted| (counted.key, limit(counted.setting, counted.seconds)))
        .collect();
    if path == NOTICES {
        for (_, limit) in &mut wanted {
            limit.calls = limit.calls.max(NOTICES_PER_MINUTE);
        }
    }
    wanted.extend(route_limit(request.method(), &path, &who_of(&request)));
    let mut receipts = match limits.limiter.take_all(&wanted).await {
        Ok(receipts) => receipts,
        Err(retry_after) => return too_many(retry_after),
    };

    let person = request.extensions().get::<Claims>().map(person);
    let action = action_of(request.method(), &path).zip(person);
    let mut attempt = None;
    if let Some((action, person)) = &action {
        let key = format!("{}:{person}", action.setting);
        match limits
            .limiter
            .take(&key, limit(action.setting, action.seconds))
            .await
        {
            platform_policy::Taken::Granted(receipt) => attempt = Some(receipt),
            platform_policy::Taken::Refused { retry_after } => {
                // Somebody whose connection broke may ask again for the answer
                // to what was already done.
                match was_done_before(action.command, request, accounts).await {
                    Ok(Some(same)) => request = same,
                    Ok(None) => return too_many(retry_after),
                    Err(error) => {
                        tracing::error!(%error, "a repeated command was not looked up");
                        return service_unavailable(action.unavailable);
                    }
                }
            }
        }
    }

    let response = next.run(request).await;
    if response.status() == StatusCode::SERVICE_UNAVAILABLE {
        receipts.extend(attempt);
        limits.limiter.give_back(receipts).await;
        return response;
    }
    let (Some((action, _)), Some(attempt)) = (action, attempt) else {
        return response;
    };
    let (happened, response) = if response.status().is_success() {
        did_something_new(response, action.replay_flag).await
    } else {
        let malformed = matches!(
            response.status(),
            StatusCode::BAD_REQUEST
                | StatusCode::PAYLOAD_TOO_LARGE
                | StatusCode::UNSUPPORTED_MEDIA_TYPE
                | StatusCode::UNPROCESSABLE_ENTITY
        );
        (action.counts_refusals && !malformed, response)
    };
    if !happened {
        limits.limiter.give_back([attempt]).await;
    }
    response
}

/// The request again if the command in its body was carried out before.
async fn was_done_before(
    command: RepeatableCommand,
    request: Request<Body>,
    accounts: Option<AccountRepository>,
) -> Result<Option<Request<Body>>, StaffError> {
    let (parts, body) = request.into_parts();
    let Ok(body) = Bytes::from_request(Request::new(body), &()).await else {
        return Ok(None);
    };
    let command_id = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|body| Some(body.get("commandId")?.as_str()?.trim().to_string()));
    let person = parts
        .extensions
        .get::<Claims>()
        .and_then(|claims| Some((claims.universe_id?, claims.sub.parse().ok()?)));
    let database = accounts.and_then(|accounts| accounts.durable().ok().cloned());
    let (Some(command_id), Some((universe_id, user_id)), Some(database)) =
        (command_id, person, database)
    else {
        return Ok(None);
    };
    let done = database
        .command_was_accepted(command, universe_id, user_id, &command_id)
        .await?;
    Ok(done.then(|| Request::from_parts(parts, Body::from(body))))
}

/// Reads the answer of an action, which is small, and hands it on unchanged.
async fn did_something_new(response: Response, replay_flag: &str) -> (bool, Response) {
    let (parts, body) = response.into_parts();
    match Bytes::from_request(Request::new(body), &()).await {
        Ok(bytes) => {
            let replayed = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|body| body.get("data")?.get(replay_flag)?.as_bool())
                .unwrap_or(false);
            let body = axum::body::boxed(Body::from(bytes));
            (!replayed, Response::from_parts(parts, body))
        }
        Err(rejection) => (true, rejection.into_response()),
    }
}

pub(crate) fn too_many(retry_after: u64) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "success": false,
            "code": "rate_limited",
            "error": format!("Too many requests. Try again in {retry_after} seconds."),
            "retryAfterSeconds": retry_after,
        })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A route that was renamed would lose its limit without a word.
    #[test]
    fn every_limited_route_exists() {
        let exists = |method: &str, path: &str| {
            crate::routes::POLICY_GROUPS
                .iter()
                .flat_map(|group| group.iter())
                .any(|rule| rule.method == method && rule.path == path)
        };
        for (method, path, ..) in ROUTES {
            assert!(exists(method.as_str(), path), "{method} {path}");
        }
        for (method, path) in NO_CHANGES {
            assert!(exists(method.as_str(), path), "{method} {path}");
        }
        // A new price or preview is easily forgotten in that list.
        let asks = ["cost", "quote", "preview", "search", "simulate", "validate"];
        for rule in crate::routes::POLICY_GROUPS
            .iter()
            .flat_map(|group| group.iter())
            .filter(|rule| rule.method == "POST")
        {
            let last = rule.path.rsplit('/').next().unwrap_or_default();
            if last.split('-').any(|word| asks.contains(&word)) {
                let listed = NO_CHANGES.contains(&(&Method::POST, rule.path));
                assert!(listed, "{} counts as a change", rule.path);
            }
        }
        for path in [
            "/api/fleet/send",
            "/api/acs/:group_id/join",
            "/api/messages/send",
            "/api/chat/channels/:channel_id/lines",
            "/api/chat/lines/:line_id/edit",
            NOTICES,
        ] {
            assert!(exists("POST", path), "{path}");
        }
    }
}
