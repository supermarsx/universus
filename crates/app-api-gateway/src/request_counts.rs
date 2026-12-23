//! Counts how accounts order things on the site, for the anti-cheat rule about
//! hidden programs (ANT-005): how many orders of which kinds, whether the page
//! for them was opened, how soon after its data they came, and how many had a
//! form that no page sends. Nothing else about a request is kept.
//!
//! What assistants do through MCP calls the router without an `Authorization`
//! header and is not counted (MCP-022). Requests never wait for this: the counts
//! are collected here and written down now and then on the side.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::MatchedPath;
use axum::http::{header, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use platform_db::{Database, RequestCounts};

use crate::accounts::AccountRepository;
use crate::authorization::own_numeric_id;
use crate::routes::staff_view::is_view;

const PAUSE: Duration = Duration::from_secs(30);
/// Faster than a person can read a page and click.
const PROMPT: Duration = Duration::from_millis(250);
/// Beyond this many accounts within a pause the others are not counted.
const LARGEST: usize = 50_000;

/// Orders, and what the page for them loads whenever it opens. The place in the
/// list is the bit in the database: add at the end only.
const KINDS: [(&[&str], &str); 5] = [
    (&["/api/fleet/send", "/api/acs/:group_id/join"], "/api/acs"),
    (
        &["/api/planets/:planet_id/build"],
        "/api/planets/:planet_id/buildings",
    ),
    (&["/api/research/start"], "/api/research"),
    (
        &["/api/shipyard/build"],
        "/api/shipyard/:planet_id/build-options",
    ),
    (
        &["/api/moons/:moon_id/build", "/api/moons/:moon_id/units"],
        "/api/moons/:moon_id/buildings",
    ),
];

/// On a refusal of something that the site does not send.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Malformed;

#[derive(Debug, Clone, Copy)]
enum Step {
    Opens(usize),
    Orders(usize),
}

fn step_of(method: &Method, path: &str) -> Option<Step> {
    KINDS
        .iter()
        .enumerate()
        .find_map(|(kind, (orders, page))| match *method {
            Method::GET => (*page == path).then_some(Step::Opens(kind)),
            Method::POST => orders.contains(&path).then_some(Step::Orders(kind)),
            _ => None,
        })
}

#[derive(Default)]
struct Shard {
    database: Option<Database>,
    counts: HashMap<(i32, i32), RequestCounts>,
    /// When the data of a page was sent last.
    sent: HashMap<(i32, usize), Instant>,
}

struct Collected {
    shards: HashMap<String, Shard>,
    written_at: Instant,
}

/// The counts that are not written down yet. A gateway that stops loses at most
/// the last half minute.
#[derive(Clone)]
pub struct RequestCounter {
    collected: Arc<Mutex<Collected>>,
    writing: Arc<tokio::sync::Mutex<()>>,
}

impl Default for RequestCounter {
    fn default() -> Self {
        Self {
            collected: Arc::new(Mutex::new(Collected {
                shards: HashMap::new(),
                written_at: Instant::now(),
            })),
            writing: Arc::default(),
        }
    }
}

impl RequestCounter {
    fn collected(&self) -> MutexGuard<'_, Collected> {
        // Counts are whole after every line, so a panic elsewhere spoils nothing.
        self.collected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, who: &Caller, step: Step, asked_at: Instant, response: &Response) {
        let day = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() / 86_400) as i32;
        let mut collected = self.collected();
        let known: usize = collected.shards.values().map(|one| one.counts.len()).sum();
        let shard = collected.shards.entry(who.shard.clone()).or_default();
        shard.database.get_or_insert_with(|| who.database.clone());
        if known >= LARGEST && !shard.counts.contains_key(&(who.user_id, day)) {
            return;
        }
        let counts = shard
            .counts
            .entry((who.user_id, day))
            .or_insert(RequestCounts {
                user_id: who.user_id,
                day,
                ..RequestCounts::default()
            });
        match step {
            Step::Opens(kind) if response.status().is_success() => {
                counts.opened |= 1 << kind;
                shard.sent.insert((who.user_id, kind), Instant::now());
            }
            Step::Opens(_) => {}
            Step::Orders(_) if is_malformed(response) => counts.malformed += 1,
            // Refused for a reason of the game is ordered all the same, but a
            // request that got nowhere is not.
            Step::Orders(_) if !is_order(response.status()) => {}
            Step::Orders(kind) => {
                counts.orders += 1;
                counts.ordered |= 1 << kind;
                let sent = shard.sent.get(&(who.user_id, kind));
                let is_prompt = sent
                    .and_then(|sent| asked_at.checked_duration_since(*sent))
                    .is_some_and(|after| after < PROMPT);
                counts.prompt += i64::from(is_prompt);
            }
        }
    }

    /// Writes down what was collected. What could not be written is kept.
    pub async fn write_down(&self) {
        let turn = self.writing.clone().lock_owned().await;
        self.write_in_turn(turn).await;
    }

    async fn write_in_turn(&self, _turn: tokio::sync::OwnedMutexGuard<()>) {
        let shards = {
            let mut collected = self.collected();
            collected.written_at = Instant::now();
            std::mem::take(&mut collected.shards)
        };
        for (name, shard) in shards {
            let counts: Vec<RequestCounts> = shard.counts.into_values().collect();
            let Some(database) = shard.database.filter(|_| !counts.is_empty()) else {
                continue;
            };
            if let Err(error) = database.add_request_counts(&counts).await {
                tracing::warn!(%error, "the counts of requests are written down later");
                self.put_back(name, database, counts);
            }
        }
    }

    fn put_back(&self, name: String, database: Database, counts: Vec<RequestCounts>) {
        let mut collected = self.collected();
        let shard = collected.shards.entry(name).or_default();
        shard.database.get_or_insert(database);
        for old in counts {
            let new = shard
                .counts
                .entry((old.user_id, old.day))
                .or_insert(RequestCounts {
                    user_id: old.user_id,
                    day: old.day,
                    ..RequestCounts::default()
                });
            new.orders += old.orders;
            new.ordered |= old.ordered;
            new.opened |= old.opened;
            new.prompt += old.prompt;
            new.malformed += old.malformed;
        }
    }

    fn write_down_if_due(&self) {
        if self.collected().written_at.elapsed() < PAUSE {
            return;
        }
        // A database that does not answer must not gather tasks that wait for it.
        let Ok(turn) = self.writing.clone().try_lock_owned() else {
            return;
        };
        let counter = self.clone();
        tokio::spawn(async move { counter.write_in_turn(turn).await });
    }
}

fn is_order(status: StatusCode) -> bool {
    status.is_success()
        || matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY
        )
}

/// Our own refusals carry the mark. A body that is no such order at all is
/// refused by the framework in plain text.
fn is_malformed(response: &Response) -> bool {
    let is_plain = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/plain"));
    response.extensions().get::<Malformed>().is_some()
        || (is_plain
            && matches!(
                response.status(),
                StatusCode::BAD_REQUEST
                    | StatusCode::UNSUPPORTED_MEDIA_TYPE
                    | StatusCode::UNPROCESSABLE_ENTITY
            ))
}

struct Caller {
    user_id: i32,
    shard: String,
    database: Database,
}

/// A player on the site, with the shard of the account.
fn caller(request: &Request<Body>) -> Option<Caller> {
    request.headers().get(header::AUTHORIZATION)?;
    let claims = request.extensions().get::<platform_auth::Claims>()?;
    if is_view(claims) || !claims.is_access_token() {
        return None;
    }
    let accounts = request.extensions().get::<AccountRepository>()?;
    Some(Caller {
        user_id: i32::try_from(own_numeric_id(&claims.sub)).ok()?,
        shard: accounts
            .shard()
            .map_or_else(String::new, |shard| shard.shard_id().to_string()),
        // Accounts in memory have no scan.
        database: accounts.durable().ok()?.clone(),
    })
}

/// Runs behind authorization, so the caller is known.
pub async fn count_requests(request: Request<Body>, next: Next<Body>) -> Response {
    let step = request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|path| step_of(request.method(), path.as_str()));
    let counter = request.extensions().get::<RequestCounter>().cloned();
    let (Some(step), Some(counter), Some(caller)) = (step, counter, caller(&request)) else {
        return next.run(request).await;
    };
    let asked_at = Instant::now();
    let response = next.run(request).await;
    counter.note(&caller, step, asked_at, &response);
    counter.write_down_if_due();
    response
}
