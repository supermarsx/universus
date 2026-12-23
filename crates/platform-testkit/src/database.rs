use std::sync::Arc;

use platform_db::Database;
use tokio_postgres::Client;

use crate::{run_isolated, TestServer};

/// A database that belongs to one test and is removed when dropped, including
/// when the test panics.
pub struct TestDatabase {
    server: Arc<TestServer>,
    name: String,
    /// Made from the migrated template, so that the role of the services has
    /// its rights. Upgrade tests start without them.
    migrated: bool,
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

    pub(crate) fn new(server: Arc<TestServer>, name: String, migrated: bool) -> Self {
        Self {
            server,
            name,
            migrated,
        }
    }

    pub(crate) fn with_migrated(mut self, migrated: bool) -> Self {
        self.migrated = migrated;
        self
    }

    /// Another database that holds the same, to go on from one state in several
    /// ways. Every connection to this one ends.
    pub async fn copy(&self) -> Self {
        self.server.copy_database(&self.name, self.migrated).await
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn server(&self) -> &Arc<TestServer> {
        &self.server
    }

    /// A raw connection as the owner of the tables, for preparing and looking.
    /// It is driven by the calling runtime.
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

    /// For handing to a service process or configuration under test. It signs in
    /// as services do in production, not as the owner of the tables.
    pub fn connection_url(&self) -> String {
        if self.migrated {
            self.server.service_url(&self.name)
        } else {
            self.server.url(&self.name)
        }
    }

    /// For the one service that signs in as the owner of the tables: the one
    /// that moves universes and runs migrations.
    pub fn owner_url(&self) -> String {
        self.server.url(&self.name)
    }

    /// Apply every step that is not applied yet, with `migrate-db.sh`.
    pub async fn migrate(&self) {
        self.migrate_with(None, &[]).await;
    }

    /// Apply every step as if those of `absent` had not been written yet.
    pub async fn migrate_without(&self, absent: &[u32]) {
        self.migrate_with(None, absent).await;
    }

    /// Apply steps up to and including `version`, with `migrate-db.sh`.
    pub async fn migrate_through(&self, version: u32) {
        self.migrate_with(Some(version), &[]).await;
    }

    /// See [`grant_staff_role`].
    pub async fn grant_staff_role(&self, user_id: i32, role: &str) {
        grant_staff_role(&self.client().await, user_id, role).await;
    }

    /// Lets a member of staff use tokens of their own on the staff MCP server,
    /// with a role that allows nothing else.
    pub async fn allow_staff_mcp_tokens(&self, user_id: i32) {
        self.client()
            .await
            .batch_execute(
                "INSERT INTO roles (name, description, protected)
                 VALUES ('mcp_user', 'test', FALSE) ON CONFLICT (name) DO NOTHING;
                 INSERT INTO role_permissions (role_id, permission_id)
                 SELECT roles.id, permissions.id FROM roles, permissions
                 WHERE roles.name = 'mcp_user' AND permissions.name = 'mcp:use'
                 ON CONFLICT DO NOTHING",
            )
            .await
            .expect("make a role for MCP tokens");
        self.grant_staff_role(user_id, "mcp_user").await;
    }

    /// Opens the admin site for a session, as if its owner had just signed in
    /// with an approved second factor.
    pub async fn open_staff_session(&self, session_id: &str) {
        let client = self.client().await;
        for statement in [
            "INSERT INTO auth_second_factors
                (user_id, secret_key_id, secret_nonce, secret_ciphertext, confirmed_at)
             SELECT user_id, 'test', decode(repeat('00', 12), 'hex'),
                    decode(repeat('00', 36), 'hex'), now() - interval '1 day'
             FROM auth_sessions WHERE session_id = $1
             ON CONFLICT DO NOTHING",
            "INSERT INTO staff_factor_approvals (user_id, factor_confirmed_at)
             SELECT factor.user_id, factor.confirmed_at
             FROM auth_second_factors AS factor
             JOIN auth_sessions AS session ON session.user_id = factor.user_id
             WHERE session.session_id = $1
             ON CONFLICT DO NOTHING",
            "UPDATE auth_sessions SET authenticated_at = now(), second_factor_at = now()
             WHERE session_id = $1",
            "INSERT INTO staff_sessions (session_id, user_id)
             SELECT session_id, user_id FROM auth_sessions WHERE session_id = $1
             ON CONFLICT (session_id) DO UPDATE SET opened_at = now(), last_used_at = now()",
        ] {
            client
                .execute(statement, &[&session_id])
                .await
                .expect("open a staff session");
        }
    }

    async fn migrate_with(&self, last: Option<u32>, absent: &[u32]) {
        let server = self.server.clone();
        let name = self.name.clone();
        let absent = absent.to_vec();
        tokio::task::spawn_blocking(move || server.migrate_blocking(&name, last, &absent))
            .await
            .expect("migration task")
            .unwrap_or_else(|error| panic!("{error}"));
    }
}

/// Gives an account a staff role, for every universe and without an end. The old
/// `users.is_admin` flag follows from the superadmin role and cannot be set.
pub async fn grant_staff_role(client: &Client, user_id: i32, role: &str) {
    let granted = client
        .execute(
            "INSERT INTO staff_role_grants (user_id, role_id, reason)
             SELECT $1, id, 'test' FROM roles WHERE name = $2",
            &[&user_id, &role],
        )
        .await
        .expect("grant a staff role");
    assert_eq!(granted, 1, "no role is called {role}");
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        if let Err(error) = run_isolated(self.server.drop_database(&self.name)) {
            eprintln!("disposable database {} was not removed: {error}", self.name);
        }
    }
}
