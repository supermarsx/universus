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
