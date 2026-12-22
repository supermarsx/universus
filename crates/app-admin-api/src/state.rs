use platform_db::Database;

/// Shared by every admin module. The service does not start without a
/// database, so handlers never need a fallback for a missing one.
#[derive(Clone)]
pub struct AppState {
    pub database: Database,
}

impl AppState {
    pub fn new(database: Database) -> Self {
        Self { database }
    }
}

impl platform_auth::SessionLookup for AppState {
    async fn live_session(
        &self,
        token: &str,
        claims: &platform_auth::Claims,
    ) -> Result<Option<platform_auth::LiveSession>, String> {
        self.database.live_session(token, claims).await
    }

    /// Unit tests mount the routes without a database. A build of the service
    /// never accepts such tokens.
    fn accepts_sessionless_tokens(&self) -> bool {
        cfg!(test)
    }
}
