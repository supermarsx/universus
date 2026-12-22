use platform_auth::TrustedProxies;
use platform_db::Database;

/// Shared by every admin module. The service does not start without a
/// database, so handlers never need a fallback for a missing one.
#[derive(Clone)]
pub struct AppState {
    pub database: Database,
    /// Whose word about the client's address counts, for the address list and
    /// the audit log.
    pub proxies: TrustedProxies,
}

impl AppState {
    pub fn new(database: Database) -> Self {
        Self {
            database,
            proxies: TrustedProxies::default(),
        }
    }

    pub fn with_proxies(self, proxies: TrustedProxies) -> Self {
        Self { proxies, ..self }
    }
}
