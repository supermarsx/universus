use std::sync::Arc;

use platform_db::Database;
use tokio_postgres::Client;

use crate::{run_isolated, TestServer};

/// A database that belongs to one test and is removed when dropped, including
/// when the test panics.
pub struct TestDatabase {
    server: Arc<TestServer>,
    name: String,
}

impl TestDatabase {
    /// A database with every migration applied, on the shared server.
    pub async fn create() -> Self {
        TestServer::shared().await.create_database().await
    }

    /// A database with no tables, on the shared server.
    pub async fn create_empty() -> Self {
        TestServer::shared().await.create_empty_database().await
    }

    pub(crate) fn new(server: Arc<TestServer>, name: String) -> Self {
        Self { server, name }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn server(&self) -> &Arc<TestServer> {
        &self.server
    }

    /// A raw connection. It is driven by the calling runtime.
    pub async fn client(&self) -> Client {
        self.server
            .connect(&self.name)
            .await
            .unwrap_or_else(|error| panic!("connect to disposable database: {error}"))
    }

    /// A new repository with its own pool. Call again to simulate a restart or
    /// a second instance.
    pub fn database(&self) -> Database {
        Database::from_database_url(&self.connection_url()).expect("disposable database pool")
    }

    /// For handing to a service process or configuration under test.
    pub fn connection_url(&self) -> String {
        self.server.url(&self.name)
    }

    /// Apply every step that is not applied yet, with `migrate-db.sh`.
    pub async fn migrate(&self) {
        self.migrate_with(None).await;
    }

    /// Apply steps up to and including `version`, with `migrate-db.sh`.
    pub async fn migrate_through(&self, version: u32) {
        self.migrate_with(Some(version)).await;
    }

    async fn migrate_with(&self, last: Option<u32>) {
        let server = self.server.clone();
        let name = self.name.clone();
        tokio::task::spawn_blocking(move || server.migrate_blocking(&name, last))
            .await
            .expect("migration task")
            .unwrap_or_else(|error| panic!("{error}"));
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        if let Err(error) = run_isolated(self.server.drop_database(&self.name)) {
            eprintln!("disposable database {} was not removed: {error}", self.name);
        }
    }
}
