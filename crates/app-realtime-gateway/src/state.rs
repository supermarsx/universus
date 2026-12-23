use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use platform_db::{Shard, ShardRouter};
use serde::Serialize;

use crate::bridge::RealtimeRuntime;
use crate::live::{read_journal, Journal};
use crate::SERVICE_NAME;

pub(crate) const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) inner: Arc<Mutex<RealtimeState>>,
    pub(crate) runtime: RealtimeRuntime,
    pub(crate) shards: Option<ShardRouter>,
    pub(crate) database_configured: bool,
    /// By shard. A shard that is stopped ends the connections of its players only.
    pub(crate) journals: Arc<HashMap<String, Journal>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RealtimeState::default())),
            runtime: RealtimeRuntime::local(),
            shards: None,
            database_configured: false,
            journals: Arc::default(),
        }
    }
}

impl AppState {
    pub(crate) fn with_dependencies(
        runtime: RealtimeRuntime,
        shards: Option<ShardRouter>,
        database_configured: bool,
    ) -> Self {
        let journals = shards
            .iter()
            .flat_map(|shards| shards.shards())
            .map(|shard| (shard.shard_id().to_string(), Journal::default()))
            .collect();
        Self {
            inner: Arc::new(Mutex::new(RealtimeState::default())),
            runtime,
            shards,
            database_configured,
            journals: Arc::new(journals),
        }
    }

    /// Starts reading the journal of every shard, if there is a database.
    pub(crate) fn follow_journal(&self, interval: Duration) {
        let Some(shards) = self.shards.clone() else {
            return;
        };
        let state = self.clone();
        tokio::spawn(async move {
            // Until the process ends.
            let (_running, stop) = tokio::sync::watch::channel(false);
            shards
                .run_per_shard(stop, move |shard, _| {
                    let journal = state
                        .journals
                        .get(shard.shard_id())
                        .cloned()
                        .unwrap_or_default();
                    read_journal(
                        shard,
                        state.runtime.inner.hub.clone(),
                        journal,
                        interval,
                        state.runtime.queue_capacity(),
                    )
                })
                .await;
        });
    }

    /// Whether players of this shard are told what happens. Without a database
    /// there is no journal: development only.
    pub(crate) fn journal_is_live(&self, shard: Option<&Shard>) -> bool {
        shard.is_none_or(|shard| {
            self.journals
                .get(shard.shard_id())
                .is_some_and(Journal::is_live)
        })
    }

    /// How many shards there are, and how many of them have a live journal.
    pub(crate) fn live_journals(&self) -> (usize, usize) {
        let shards = self.shards.iter().flat_map(|shards| shards.shards());
        let live = shards
            .clone()
            .filter(|shard| self.journal_is_live(Some(shard)));
        (shards.count(), live.count())
    }

    /// Where the sessions of a token are. A token without a universe is one of a
    /// service or from before there were shards. `None` without a database, and
    /// if there is no such universe.
    pub(crate) async fn shard_of(
        &self,
        universe_id: Option<i64>,
    ) -> Result<Option<Arc<Shard>>, String> {
        let Some(shards) = &self.shards else {
            return Ok(None);
        };
        match universe_id {
            Some(universe_id) => shards
                .shard_of_universe(universe_id)
                .await
                .map_err(|error| error.to_string()),
            None => Ok(Some(shards.first_shard().clone())),
        }
    }
}

impl platform_auth::SessionLookup for AppState {
    async fn live_session(
        &self,
        token: &str,
        claims: &platform_auth::Claims,
    ) -> Result<Option<platform_auth::LiveSession>, String> {
        if self.shards.is_none() {
            return Err("no database is configured".to_string());
        }
        match self.shard_of(claims.universe_id).await? {
            Some(shard) => shard.database().live_session(token, claims).await,
            None => Ok(None),
        }
    }

    /// Development without a database only. Production requires one.
    fn accepts_sessionless_tokens(&self) -> bool {
        self.shards.is_none()
    }
}

#[derive(Default)]
pub(crate) struct RealtimeState {
    pub(crate) publish_sequence: u64,
    pub(crate) recent_events: Vec<RecentEventItem>,
}

#[derive(Clone, Serialize)]
pub(crate) struct RecentEventItem {
    pub(crate) channel: String,
    pub(crate) event: String,
    pub(crate) publish_sequence: u64,
}

fn production_environment() -> bool {
    ["UNIVERSUS_ENV", "APP_ENV", "ENVIRONMENT", "RUST_ENV"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok())
        .is_some_and(|environment| {
            matches!(
                environment.trim().to_ascii_lowercase().as_str(),
                "production" | "prod" | "staging" | "stage"
            )
        })
}

/// The shards that do not answer now.
pub(crate) async fn unavailable_shards(shards: &ShardRouter) -> Vec<String> {
    let mut asked = tokio::task::JoinSet::new();
    for shard in shards.shards() {
        let shard = shard.clone();
        asked.spawn(async move {
            let ping = tokio::time::timeout(Duration::from_secs(2), shard.database().ping()).await;
            (!matches!(ping, Ok(Ok(())))).then(|| shard.shard_id().to_string())
        });
    }
    let mut silent = Vec::new();
    while let Some(answer) = asked.join_next().await {
        silent.extend(answer.ok().flatten());
    }
    silent.sort();
    silent
}

pub(crate) async fn app_state_from_env() -> Result<AppState, String> {
    let production = production_environment();
    let database_configured = std::env::var("DATABASE_URL")
        .ok()
        .is_some_and(|value| !value.trim().is_empty());
    let shards = match (database_configured, ShardRouter::from_environment()) {
        (false, _) => None,
        (true, Ok(shards)) => Some(shards),
        (true, Err(error)) if production => return Err(error),
        (true, Err(_)) => {
            tracing::warn!(
                service = SERVICE_NAME,
                "database configuration is invalid; readiness will remain unavailable"
            );
            None
        }
    };
    if production {
        let shards = shards
            .as_ref()
            .ok_or("DATABASE_URL is required for realtime persistence in production")?;
        if unavailable_shards(shards).await.len() == shards.shards().len() {
            return Err("Postgres is unavailable for realtime persistence".to_string());
        }
    }

    let redis_url = std::env::var("REDIS_URL")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let runtime = match redis_url {
        Some(url) => match RealtimeRuntime::redis(&url).await {
            Ok(runtime) => runtime,
            Err(error) if production => return Err(error),
            Err(_) => {
                tracing::warn!(
                    service = SERVICE_NAME,
                    "Redis configuration is invalid; readiness will remain unavailable"
                );
                RealtimeRuntime::redis_unavailable()
            }
        },
        None if production => {
            return Err("REDIS_URL is required for realtime fanout in production".to_string())
        }
        None => {
            tracing::warn!(
                service = SERVICE_NAME,
                "using local in-process realtime fanout for development"
            );
            RealtimeRuntime::local()
        }
    };
    let state = AppState::with_dependencies(runtime, shards, database_configured);
    if let Some(shards) = &state.shards {
        shards.announce(SERVICE_NAME);
    }
    let interval = std::env::var("REALTIME_POLL_INTERVAL_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map_or(DEFAULT_POLL_INTERVAL, |value| {
            Duration::from_millis(value.clamp(50, 5_000))
        });
    state.follow_journal(interval);
    Ok(state)
}
