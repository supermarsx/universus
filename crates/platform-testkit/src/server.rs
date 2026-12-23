use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio_postgres::{Client, NoTls};

use crate::docker::{self, Container, TOKEN_LABEL};
use crate::{migrations, random_token, run_isolated, Result, TestDatabase};

/// Set by `pg-harness` for the command it runs. It names a container, never an
/// address, and the container must carry this crate's label and token.
pub const CONTAINER_ENV: &str = "UNIVERSUS_TESTKIT_CONTAINER";

const TEMPLATE: &str = "universus_template";
const NAME_PREFIX: &str = "universus_test_";
const SERVICE_ROLE: &str = "universus_service";

/// A PostgreSQL server that exists only for tests.
pub struct TestServer {
    container_name: String,
    address: SocketAddr,
    password: String,
    token: String,
    /// Databases this process created here, with the token in their comment.
    created: Mutex<HashMap<String, String>>,
    /// Present if this process started the container; dropping it stops it.
    _container: Option<Container>,
}

impl TestServer {
    /// The server used by [`TestDatabase::create`]: the runner's if there is
    /// one, otherwise one container for this process.
    pub async fn shared() -> Arc<Self> {
        static SHARED: OnceLock<Result<Arc<TestServer>>> = OnceLock::new();
        tokio::task::spawn_blocking(|| {
            SHARED
                .get_or_init(|| match std::env::var(CONTAINER_ENV) {
                    Ok(name) => Self::attach(&name).map(Arc::new),
                    Err(_) => Self::start_blocking().map(Arc::new),
                })
                .clone()
        })
        .await
        .expect("testkit server task")
        .unwrap_or_else(|error| panic!("disposable PostgreSQL is required: {error}"))
    }

    /// Start another, separate server, for tests that need two (sharding).
    pub async fn start() -> Arc<Self> {
        tokio::task::spawn_blocking(Self::start_blocking)
            .await
            .expect("testkit server task")
            .map(Arc::new)
            .unwrap_or_else(|error| panic!("disposable PostgreSQL is required: {error}"))
    }

    /// Start a server and build the migrated template database.
    pub fn start_blocking() -> Result<Self> {
        let token = random_token();
        let password = random_token();
        let mut container = Container::start(&token, &password, true)?;
        let address = container.address()?;
        let server = Self {
            container_name: container.name.clone(),
            address,
            password,
            token,
            created: Mutex::default(),
            _container: Some(container),
        };
        server.prepare().map_err(|error| {
            let log = server._container.as_ref().map(Container::log);
            format!("{error}\n{}", log.unwrap_or_default())
        })?;
        Ok(server)
    }

    pub(crate) fn attach(container_name: &str) -> Result<Self> {
        let label = docker::run(&[
            "inspect",
            "--type=container",
            "-f",
            &format!("{{{{index .Config.Labels \"{TOKEN_LABEL}\"}}}}"),
            container_name,
        ])?;
        if label.len() != 32 {
            return Err(format!(
                "refusing container {container_name}: it was not started by platform-testkit"
            ));
        }
        let environment = docker::run(&[
            "inspect",
            "--type=container",
            "-f",
            "{{range .Config.Env}}{{println .}}{{end}}",
            container_name,
        ])?;
        let password = environment
            .lines()
            .find_map(|line| line.strip_prefix("POSTGRES_PASSWORD="))
            .ok_or("testkit container has no password")?
            .to_string();
        let server = Self {
            container_name: container_name.to_string(),
            address: docker::published_address(container_name)?,
            password,
            token: label,
            created: Mutex::default(),
            _container: None,
        };
        run_isolated(server.check_template())?;
        Ok(server)
    }

    pub fn container_name(&self) -> &str {
        &self.container_name
    }

    pub(crate) fn url(&self, database: &str) -> String {
        format!(
            "postgres://postgres:{}@{}/{database}",
            self.password, self.address
        )
    }

    /// As a service in production: a login role that is a member of
    /// `universus_app` and owns nothing.
    pub(crate) fn service_url(&self, database: &str) -> String {
        format!(
            "postgres://{SERVICE_ROLE}:{}@{}/{database}",
            self.password, self.address
        )
    }

    /// Open a verified connection. Every connection this crate makes for its
    /// own work comes through here, so the checks cannot be bypassed.
    pub(crate) async fn connect(&self, database: &str) -> Result<Client> {
        connect_verified(self.address, &self.password, &self.token, database).await
    }

    fn prepare(&self) -> Result<()> {
        // The image's bootstrap server has no TCP listener, so a successful
        // connection means the real server is up.
        let deadline = Instant::now() + Duration::from_secs(90);
        while let Err(error) = run_isolated(self.connect("postgres")) {
            if error.starts_with("refusing") || Instant::now() > deadline {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let staged = std::env::temp_dir().join(format!("universus-testkit-{}", random_token()));
        let copied = migrations::stage(&staged).and_then(|()| {
            docker::run(&[
                "cp",
                &format!("{}/.", staged.display()),
                &format!("{}:/universus", self.container_name),
            ])
        });
        let _ = std::fs::remove_dir_all(&staged);
        copied?;

        run_isolated(async {
            let admin = self.connect("postgres").await?;
            execute(&admin, &format!("CREATE DATABASE {TEMPLATE}")).await?;
            execute(
                &admin,
                &format!("COMMENT ON DATABASE {TEMPLATE} IS '{}'", self.token),
            )
            .await
        })?;
        self.migrate_blocking(TEMPLATE, None, &[])?;
        run_isolated(async {
            let admin = self.connect("postgres").await?;
            execute(
                &admin,
                &format!(
                    "CREATE ROLE {SERVICE_ROLE} LOGIN PASSWORD '{}' IN ROLE universus_app",
                    self.password
                ),
            )
            .await?;
            // Copying needs a template nobody is connected to.
            execute(
                &admin,
                &format!("ALTER DATABASE {TEMPLATE} ALLOW_CONNECTIONS false"),
            )
            .await
        })
    }

    async fn check_template(&self) -> Result<()> {
        let admin = self.connect("postgres").await?;
        if database_comment(&admin, TEMPLATE).await?.as_deref() != Some(self.token.as_str()) {
            return Err(format!(
                "container {} has no testkit template database",
                self.container_name
            ));
        }
        Ok(())
    }

    /// Run the real `migrate-db.sh`, optionally stopping after `last_version`
    /// and as if the steps of `absent` did not exist yet, then check that every
    /// other step on disk was recorded.
    pub(crate) fn migrate_blocking(
        &self,
        database: &str,
        last_version: Option<u32>,
        absent: &[u32],
    ) -> Result<()> {
        let last = last_version.unwrap_or(u32::MAX);
        const SELECT_AND_RUN: &str = r#"set -eu
            selected=$(mktemp -d)
            for file in /universus/sql/steps/*.sql; do
                name=${file##*/}
                case " $2 " in *" ${name%%_*} "*) continue ;; esac
                if [ "${name%%_*}" -le "$1" ]; then ln -s "$file" "$selected/$name"; fi
            done
            status=0
            MIGRATION_SQL_DIR=$selected sh /universus/scripts/migrate-db.sh || status=$?
            rm -rf "$selected"
            exit "$status""#;
        docker::run(&[
            "exec",
            "-e",
            &format!("PGDATABASE={database}"),
            "-e",
            "PGUSER=postgres",
            &self.container_name,
            "sh",
            "-c",
            SELECT_AND_RUN,
            "sh",
            &last.to_string(),
            &absent
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        ])
        .map_err(|error| format!("migrate-db.sh on {database}: {error}"))?;

        let expected = migrations::steps_on_disk()
            .into_iter()
            .filter(|(version, _)| *version <= last && !absent.contains(version))
            .map(|(_, name)| name)
            .collect::<Vec<_>>();
        let applied = run_isolated(async {
            let client = self.connect(database).await?;
            let rows = client
                .query(
                    "SELECT filename FROM universus_schema_migrations ORDER BY version",
                    &[],
                )
                .await
                .map_err(|error| format!("read migration history: {error:?}"))?;
            Ok::<_, String>(
                rows.iter()
                    .map(|row| row.get::<_, String>(0))
                    .collect::<Vec<_>>(),
            )
        })?;
        if applied != expected {
            return Err(format!(
                "{database} records {} migrations, {} are on disk: {applied:?}",
                applied.len(),
                expected.len()
            ));
        }
        Ok(())
    }

    /// A new, fully migrated database.
    pub async fn create_database(self: &Arc<Self>) -> TestDatabase {
        self.new_database(TEMPLATE).await
    }

    /// A new database with no tables, for upgrade tests that apply the
    /// migrations in stages with [`TestDatabase::migrate_through`].
    pub async fn create_empty_database(self: &Arc<Self>) -> TestDatabase {
        self.new_database("template0").await
    }

    /// A copy of a database with all it holds. Ends every connection to it.
    pub(crate) async fn copy_database(
        self: &Arc<Self>,
        name: &str,
        migrated: bool,
    ) -> TestDatabase {
        assert!(
            self.created.lock().unwrap().contains_key(name),
            "this process did not create {name}"
        );
        let admin = self.connect("postgres").await.expect("connect to copy");
        let end = format!(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{name}'"
        );
        execute(&admin, &end).await.expect("end the connections");
        self.new_database(name).await.with_migrated(migrated)
    }

    async fn new_database(self: &Arc<Self>, template: &str) -> TestDatabase {
        let name = format!("{NAME_PREFIX}{}", random_token());
        let token = random_token();
        let created = async {
            let admin = self.connect("postgres").await?;
            execute(
                &admin,
                &format!("CREATE DATABASE {name} TEMPLATE {template}"),
            )
            .await?;
            self.created
                .lock()
                .unwrap()
                .insert(name.clone(), token.clone());
            execute(&admin, &format!("COMMENT ON DATABASE {name} IS '{token}'")).await
        }
        .await;
        if let Err(error) = created {
            panic!("create disposable database: {error}");
        }
        TestDatabase::new(self.clone(), name, template == TEMPLATE)
    }

    /// Remove a database. Refused unless this process created it on this server
    /// and the token in its comment still matches.
    pub async fn drop_database(&self, name: &str) -> Result<()> {
        let expected = self
            .created
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .ok_or_else(|| format!("refusing to drop {name}: this process did not create it"))?;
        let admin = self.connect("postgres").await?;
        if database_comment(&admin, name).await? != Some(expected) {
            return Err(format!(
                "refusing to drop {name}: its ownership token does not match"
            ));
        }
        execute(&admin, &format!("DROP DATABASE {name} WITH (FORCE)")).await?;
        self.created.lock().unwrap().remove(name);
        Ok(())
    }
}

async fn execute(client: &Client, sql: &str) -> Result<()> {
    client
        .batch_execute(sql)
        .await
        .map_err(|error| format!("{sql}: {error:?}"))
}

async fn database_comment(admin: &Client, name: &str) -> Result<Option<String>> {
    admin
        .query_opt(
            "SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = $1",
            &[&name],
        )
        .await
        .map(|row| row.and_then(|row| row.get(0)))
        .map_err(|error| format!("read comment of {name}: {error:?}"))
}

/// Connect only to a loopback server that identifies itself as disposable and
/// as the container we expect. Must be called within a Tokio runtime.
pub(crate) async fn connect_verified(
    address: SocketAddr,
    password: &str,
    token: &str,
    database: &str,
) -> Result<Client> {
    if !address.ip().is_loopback() {
        return Err(format!("refusing {address}: not a loopback address"));
    }
    let mut config = tokio_postgres::Config::new();
    config
        .host(address.ip().to_string())
        .port(address.port())
        .user("postgres")
        .password(password)
        .dbname(database)
        .connect_timeout(Duration::from_secs(5));
    let (client, connection) = config
        .connect(NoTls)
        .await
        .map_err(|error| format!("connect to {address}/{database}: {error:?}"))?;
    tokio::spawn(async move {
        // Ends with an error when the database is dropped; nothing to report.
        let _ = connection.await;
    });
    let row = client
        .query_one(
            "SELECT current_setting('universus.disposable', true),
                    current_setting('universus.testkit_token', true)",
            &[],
        )
        .await
        .map_err(|error| format!("read disposable marker: {error:?}"))?;
    if row.get::<_, Option<String>>(0).as_deref() != Some("on") {
        return Err(format!(
            "refusing {address}: server does not report universus.disposable=on"
        ));
    }
    if row.get::<_, Option<String>>(1).as_deref() != Some(token) {
        return Err(format!(
            "refusing {address}: server is not the expected testkit container"
        ));
    }
    Ok(client)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_a_non_loopback_server_without_connecting() {
        // 192.0.2.0/24 is reserved for documentation; a connection attempt
        // would time out instead of returning this message at once.
        for address in ["192.0.2.1:5432", "0.0.0.0:5432", "[2001:db8::1]:5432"] {
            let started = Instant::now();
            let error = connect_verified(address.parse().unwrap(), "x", "x", "postgres")
                .await
                .expect_err("non-loopback server must be refused");
            assert!(error.contains("not a loopback address"), "{error}");
            assert!(started.elapsed() < Duration::from_secs(1));
        }
    }

    #[tokio::test]
    async fn refuses_a_server_without_the_marker() {
        let token = random_token();
        let mut container = Container::start(&token, "unmarked", false).unwrap();
        let address = container.address().unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        let error = loop {
            let error = connect_verified(address, "unmarked", &token, "postgres")
                .await
                .expect_err("unmarked server must be refused");
            if error.starts_with("refusing") || Instant::now() > deadline {
                break error;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        assert!(
            error.contains("does not report universus.disposable=on"),
            "{error}"
        );
        // Naming it through the environment does not help either.
        let error = TestServer::attach(&container.name).err().unwrap();
        assert!(
            error.contains("does not report universus.disposable=on"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn refuses_a_marked_server_with_another_token() {
        let server = TestServer::shared().await;
        let error = connect_verified(server.address, &server.password, "other", "postgres")
            .await
            .expect_err("another run's server must be refused");
        assert!(
            error.contains("not the expected testkit container"),
            "{error}"
        );
    }
}
