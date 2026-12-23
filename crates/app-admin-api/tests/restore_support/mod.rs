//! A directory and two shards that are backed up and restored inside of one test
//! server, and the real recovery program for them.

use std::io::Write;
use std::ops::Deref;
use std::path::Path;
use std::process::{Command, Stdio};

use platform_testkit::TestDatabase;

/// The databases, by their place in [`Databases`].
pub const DIRECTORY: usize = 0;
pub const SHARDS: [(usize, &str, i64); 2] = [(1, "shard-1", 1), (2, "shard-2", 1_000_001)];
/// Thirty-two times the byte 7.
const EVIDENCE_KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

pub struct Databases([TestDatabase; 3]);

impl Deref for Databases {
    type Target = [TestDatabase; 3];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Databases {
    pub async fn create() -> Self {
        Self([
            TestDatabase::create().await,
            TestDatabase::create().await,
            TestDatabase::create().await,
        ])
    }

    async fn server(&self) -> tokio_postgres::Client {
        let url = self[0].owner_url().replace(self[0].name(), "postgres");
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        client
    }

    async fn disconnect(&self, name: &str) {
        self.server()
            .await
            .query(
                "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity WHERE datname = $1",
                &[&name],
            )
            .await
            .unwrap();
    }

    /// The backup. A copy inside of the server has the counters exactly as they are.
    pub async fn back_up(&self) -> String {
        for db in self.iter() {
            let name = db.name();
            self.disconnect(name).await;
            let copy = format!("CREATE DATABASE {name}_backup TEMPLATE {name}");
            self.server().await.batch_execute(&copy).await.unwrap();
        }
        let now = "SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')";
        self.server()
            .await
            .query_one(now, &[])
            .await
            .unwrap()
            .get(0)
    }

    /// Puts the backup in the place of the database, which stays as `_lost`.
    /// `erased` is the list that the backup service keeps, a line per account.
    pub async fn restore(&self, at: usize, to: &str, erased: &str) {
        let db = &self[at];
        let name = db.name();
        self.disconnect(name).await;
        let server = self.server().await;
        let comment: String = server
            .query_one(
                "SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = $1",
                &[&name],
            )
            .await
            .unwrap()
            .get(0);
        for statement in [
            format!("ALTER DATABASE {name} RENAME TO {name}_lost"),
            format!("ALTER DATABASE {name}_backup RENAME TO {name}"),
            // The test may only remove what carries this.
            format!("COMMENT ON DATABASE {name} IS '{comment}'"),
        ] {
            server.batch_execute(&statement).await.unwrap();
        }
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../database/scripts/backup/mark-restored.sql");
        let container = db.server().container_name();
        docker(
            &[
                "cp",
                script.to_str().unwrap(),
                &format!("{container}:/tmp/mark-{name}.sql"),
            ],
            "",
        );
        let until = "now() AT TIME ZONE 'UTC'";
        let until: String = server
            .query_one(&format!("SELECT ({until})::TEXT || 'Z'"), &[])
            .await
            .unwrap()
            .get(0);
        docker(
            &[
                "exec",
                "-i",
                container,
                "psql",
                "-X",
                "-q",
                "-U",
                "postgres",
                "-d",
                name,
                "-v",
                &format!("to={to}"),
                "-v",
                &format!("until={until}"),
                "-f",
                &format!("/tmp/mark-{name}.sql"),
            ],
            erased,
        );
    }

    pub async fn clean(&self) {
        let server = self.server().await;
        for db in self.iter() {
            for rest in ["lost", "backup"] {
                let drop = format!("DROP DATABASE IF EXISTS {}_{rest} WITH (FORCE)", db.name());
                server.batch_execute(&drop).await.unwrap();
            }
        }
    }

    /// Runs `app-admin-api recovery` and returns its report.
    pub fn recovery(
        &self,
        command: &str,
        with_copy: bool,
        gateways: &[(String, String)],
    ) -> String {
        let owner = |at: usize| self[at].owner_url();
        let mut program = Command::new(env!("CARGO_BIN_EXE_app-admin-api"));
        program
            .args(["recovery", command])
            .env("UNIVERSUS_ENV", "test")
            .env("DIRECTORY_OWNER_DATABASE_URL", owner(DIRECTORY))
            .env(
                "SHARD_OWNER_DATABASES",
                format!("shard-1={};shard-2={}", owner(1), owner(2)),
            )
            .env("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64", EVIDENCE_KEY)
            .envs(gateways.iter().map(|(name, value)| (name, value)));
        if with_copy {
            program.env("LOST_DATABASE_FORMAT", "{}_lost");
        }
        let output = program.output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{command}: {text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        text
    }
}

fn docker(arguments: &[&str], input: &str) {
    let mut program = Command::new("docker")
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Dropped at the end of the statement, which is the end of the input.
    let written = program.stdin.take().unwrap().write_all(input.as_bytes());
    let output = program.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "docker {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    written.unwrap();
}
