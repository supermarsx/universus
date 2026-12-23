//! Two shards on two servers, and the real sharding program for them.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use platform_db::{ShardConnection, ShardRouter};
use platform_testkit::{TestDatabase, TestServer};

/// A program, killed when the test ends however it ends.
pub struct Program(pub Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Shards {
    pub dbs: [TestDatabase; 2],
    /// As the gateway has it: it keeps the directory.
    pub keeper: ShardRouter,
    steps: PathBuf,
    /// The same steps on the servers. Tests share the first server, so each
    /// has a folder of its own there.
    in_container: String,
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn docker(arguments: &[&str]) {
    let output = Command::new("docker").args(arguments).output().unwrap();
    assert!(
        output.status.success(),
        "docker {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn connection(shard_id: &str, database_url: String) -> ShardConnection {
    ShardConnection {
        shard_id: shard_id.to_string(),
        database_url,
    }
}

impl Shards {
    pub async fn open() -> Self {
        let dbs = [
            TestDatabase::create().await,
            TestServer::start().await.create_database().await,
        ];
        let keeper = ShardRouter::connect(
            Some(&dbs[0].connection_url()),
            &[
                connection("shard-1", dbs[0].connection_url()),
                connection("shard-2", dbs[1].connection_url()),
            ],
            vec![7; 32],
        )
        .unwrap();
        keeper.start().await.unwrap();
        let steps = std::env::temp_dir().join(format!("{}-steps", dbs[0].name()));
        std::fs::create_dir_all(&steps).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../database/sql/steps");
        for step in std::fs::read_dir(source).unwrap() {
            let step = step.unwrap();
            std::fs::copy(step.path(), steps.join(step.file_name())).unwrap();
        }
        let in_container = format!("/tmp/{}-steps", dbs[0].name());
        for db in &dbs {
            let container = db.server().container_name();
            docker(&[
                "exec",
                container,
                "cp",
                "-r",
                "/universus/sql/steps",
                &in_container,
            ]);
        }
        Self {
            dbs,
            keeper,
            steps,
            in_container,
        }
    }

    /// Adds a step to those that the program and a server know.
    pub fn write_step(&self, shard: usize, name: &str, sql: &str) {
        let file = self.steps.join(name);
        std::fs::write(&file, sql).unwrap();
        docker(&[
            "cp",
            file.to_str().unwrap(),
            &format!(
                "{}:{}/{name}",
                self.dbs[shard].server().container_name(),
                self.in_container
            ),
        ]);
    }

    /// The migrations run on the server of the second shard, which has `psql`.
    pub fn worker(&self, health_port: u16) -> Program {
        self.measured_worker(health_port, free_port())
    }

    pub fn measured_worker(&self, health_port: u16, metrics_port: u16) -> Program {
        let url = |shard: usize| self.dbs[shard].connection_url();
        let container = self.dbs[1].server().container_name();
        let command = format!(
            "docker exec -e PGDATABASE -e PGUSER -e PGPASSWORD \
             -e MIGRATION_SQL_DIR={} {container} sh /universus/scripts/migrate-db.sh",
            self.in_container
        );
        Program(
            Command::new(env!("CARGO_BIN_EXE_app-sharding-worker"))
                .env("DATABASE_URL", url(0))
                .env("DIRECTORY_DATABASE_URL", url(0))
                .env("SHARD_DATABASES", format!("shard-2={}", url(1)))
                .env(
                    "SHARD_OWNER_DATABASES",
                    format!(
                        "shard-1={};shard-2={}",
                        self.dbs[0].owner_url(),
                        self.dbs[1].owner_url()
                    ),
                )
                .env("MIGRATION_COMMAND", command)
                .env("MIGRATION_SQL_DIR", &self.steps)
                .env("SHARDING_WORKER_HEALTH_PORT", health_port.to_string())
                .env("METRICS_PORT", metrics_port.to_string())
                .env("RUST_LOG", "info")
                .env_remove("REALTIME_GATEWAY_URL")
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        )
    }

    pub async fn text(&self, shard: usize, sql: &str) -> Option<String> {
        self.dbs[shard]
            .client()
            .await
            .query_opt(sql, &[])
            .await
            .unwrap()
            .and_then(|row| row.get(0))
    }

    pub async fn until(
        &self,
        shard: usize,
        limit: Duration,
        sql: &str,
        expected: &str,
    ) -> Duration {
        let start = Instant::now();
        loop {
            let now = self.text(shard, sql).await;
            if now.as_deref() == Some(expected) {
                return start.elapsed();
            }
            assert!(
                start.elapsed() < limit,
                "not {expected} within {limit:?} but {now:?}: {sql}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Drop for Shards {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.steps);
    }
}
