use platform_auth::TrustedProxies;
use platform_db::Database;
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
}

impl AppState {
    pub fn new(database: Database) -> Self {
        Self {
            database,
            proxies: TrustedProxies::default(),
            limiter: RateLimiter::local(),
        }
    }

    pub fn with_proxies(self, proxies: TrustedProxies) -> Self {
        Self { proxies, ..self }
    }

    pub fn with_limiter(self, limiter: RateLimiter) -> Self {
        Self { limiter, ..self }
    }
}
