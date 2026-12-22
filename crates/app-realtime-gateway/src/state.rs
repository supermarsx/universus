use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;

use crate::bridge::RealtimeRuntime;
use crate::live::{read_journal, Journal};
use crate::SERVICE_NAME;

pub(crate) const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) inner: Arc<Mutex<RealtimeState>>,
    pub(crate) runtime: RealtimeRuntime,
    pub(crate) database: Option<platform_db::Database>,
    pub(crate) database_configured: bool,
    pub(crate) journal: Journal,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RealtimeState::default())),
            runtime: RealtimeRuntime::local(),
            database: None,
            database_configured: false,
            journal: Journal::default(),
        }
    }
}

impl AppState {
    pub(crate) fn with_dependencies(
        runtime: RealtimeRuntime,
        database: Option<platform_db::Database>,
        database_configured: bool,
    ) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RealtimeState::default())),
            runtime,
            database,
            database_configured,
            journal: Journal::default(),
        }
    }

    /// Starts reading the journal of the database, if there is one.
    pub(crate) fn follow_journal(&self, interval: Duration) {
        if let Some(database) = &self.database {
            tokio::spawn(read_journal(
                database.clone(),
                self.runtime.inner.hub.clone(),
                self.journal.clone(),
                interval,
                self.runtime.queue_capacity(),
            ));
        }
    }

    /// Without a database there is no journal: development only.
    pub(crate) fn journal_is_live(&self) -> bool {
        self.database.is_none() || self.journal.is_live()
    }
}

impl platform_auth::SessionLookup for AppState {
    async fn live_session(
        &self,
        token: &str,
        claims: &platform_auth::Claims,
    ) -> Result<Option<platform_auth::LiveSession>, String> {
        match &self.database {
            Some(database) => database.live_session(token, claims).await,
            None => Err("no database is configured".to_string()),
        }
    }

    /// Development without a database only. Production requires one.
    fn accepts_sessionless_tokens(&self) -> bool {
        self.database.is_none()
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

pub(crate) async fn app_state_from_env() -> Result<AppState, String> {
    let production = production_environment();
    let database_configured = std::env::var("DATABASE_URL")
        .ok()
        .is_some_and(|value| !value.trim().is_empty());
    let database = match platform_db::Database::try_from_env() {
        Ok(database) => database,
        Err(error) if production => return Err(error),
        Err(_) => {
            tracing::warn!(
                service = SERVICE_NAME,
                "database configuration is invalid; readiness will remain unavailable"
            );
            None
        }
    };
    if production && database.is_none() {
        return Err("DATABASE_URL is required for realtime persistence in production".to_string());
    }
    if production {
        let ping = tokio::time::timeout(
            Duration::from_secs(3),
            database
                .as_ref()
                .expect("production database configured")
                .ping(),
        )
        .await;
        if !matches!(ping, Ok(Ok(()))) {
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
    let state = AppState::with_dependencies(runtime, database, database_configured);
    let interval = std::env::var("REALTIME_POLL_INTERVAL_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map_or(DEFAULT_POLL_INTERVAL, |value| {
            Duration::from_millis(value.clamp(50, 5_000))
        });
    state.follow_journal(interval);
    Ok(state)
}
