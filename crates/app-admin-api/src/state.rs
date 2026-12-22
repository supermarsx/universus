use platform_auth::TrustedProxies;
use platform_db::{CommunicationEvidenceKey, Database};
use platform_policy::RateLimiter;

/// Shared by every admin module. The service does not start without a
/// database, so handlers never need a fallback for a missing one.
#[derive(Clone)]
pub struct AppState {
    pub database: Database,
    /// Whose word about the client's address counts, for the address list and
    /// the audit log.
    pub proxies: TrustedProxies,
    /// The counts of the MCP servers, so that a policy test knows them.
    pub limiter: RateLimiter,
    /// The key of the delivery services, for the entry of a message that is
    /// queued again. Without it that is refused.
    pub evidence_key: Option<CommunicationEvidenceKey>,
}

impl AppState {
    pub fn new(database: Database) -> Self {
        Self {
            database,
            proxies: TrustedProxies::default(),
            limiter: RateLimiter::local(),
            evidence_key: None,
        }
    }

    pub fn with_proxies(self, proxies: TrustedProxies) -> Self {
        Self { proxies, ..self }
    }

    pub fn with_limiter(self, limiter: RateLimiter) -> Self {
        Self { limiter, ..self }
    }

    pub fn with_evidence_key(self, evidence_key: Option<CommunicationEvidenceKey>) -> Self {
        Self {
            evidence_key,
            ..self
        }
    }
}
