use std::sync::Arc;

use adapter_provider_llm::Reviewer;
use platform_auth::TrustedProxies;
use platform_db::{CommunicationEvidenceKey, Database, ShardRouter};
use platform_policy::RateLimiter;

use crate::figures::NamedShard;

/// Who gives an opinion on anti-cheat cases when staff ask for one.
#[derive(Clone, Debug, Default)]
pub enum Review {
    #[default]
    Off,
    /// The settings are not usable. The cause is in the log.
    Misconfigured,
    By(Arc<Reviewer>),
}

impl Review {
    /// Settings that are wrong switch only the opinions off.
    pub fn from_environment() -> Self {
        match Reviewer::from_environment() {
            Ok(None) => Self::Off,
            Ok(Some(reviewer)) => {
                tracing::info!(
                    provider = reviewer.provider(),
                    model = reviewer.model(),
                    "staff can ask a language model about anti-cheat cases"
                );
                Self::By(Arc::new(reviewer))
            }
            Err(problem) => {
                tracing::error!(%problem, "opinions on anti-cheat cases are off");
                Self::Misconfigured
            }
        }
    }
}

/// Shared by every admin module. The service does not start without a
/// database, so handlers never need a fallback for a missing one.
#[derive(Clone)]
pub struct AppState {
    /// Of the shard that a request is about.
    pub database: Database,
    /// The name of that shard.
    pub shard_id: String,
    /// All shards. The routes about the shards themselves need it.
    pub router: ShardRouter,
    /// Whose word about the client's address counts, for the address list and
    /// the audit log.
    pub proxies: TrustedProxies,
    /// The counts of the MCP servers, so that a policy test knows them.
    pub limiter: RateLimiter,
    pub review: Review,
    /// The key of the delivery services, for the entry of a message that is
    /// queued again. Without it that is refused.
    pub evidence_key: Option<CommunicationEvidenceKey>,
}

impl AppState {
    /// The game in one database.
    pub fn new(database: Database) -> Self {
        Self::sharded(ShardRouter::single("shard-1", database, Vec::new()))
    }

    pub fn sharded(router: ShardRouter) -> Self {
        let first = router.first_shard();
        Self {
            database: first.database().clone(),
            shard_id: first.shard_id().to_string(),
            router,
            proxies: TrustedProxies::default(),
            limiter: RateLimiter::local(),
            review: Review::Off,
            evidence_key: None,
        }
    }

    pub(crate) fn on(&self, shard_id: &str, database: Database) -> Self {
        Self {
            database,
            shard_id: shard_id.to_string(),
            ..self.clone()
        }
    }

    /// The databases whose state is shown.
    pub fn shards(&self) -> Vec<NamedShard> {
        self.router
            .shards()
            .iter()
            .map(|shard| (shard.shard_id().to_string(), shard.database().clone()))
            .collect()
    }

    pub fn with_proxies(self, proxies: TrustedProxies) -> Self {
        Self { proxies, ..self }
    }

    pub fn with_limiter(self, limiter: RateLimiter) -> Self {
        Self { limiter, ..self }
    }

    pub fn with_review(self, review: Review) -> Self {
        Self { review, ..self }
    }

    pub fn with_evidence_key(self, evidence_key: Option<CommunicationEvidenceKey>) -> Self {
        Self {
            evidence_key,
            ..self
        }
    }
}
