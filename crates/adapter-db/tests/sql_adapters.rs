use adapter_db::bootstrap_from_json;
use anyhow::Result;
use serde_json::json;
use std::env::temp_dir;
use std::process::{Child, Command, Output, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

/// A throwaway server on a random loopback port, started with the Docker CLI
/// because testcontainers 0.17 cannot open Docker's named pipe on Windows. The
/// container ends when this process closes its stdin, however it ends.
struct Server {
    process: Child,
    address: String,
}

impl Server {
    /// Panics if Docker or the server is unavailable; these tests never skip.
    fn start(image: &str, port: u16, env: &[&str], daemon: &[&str], ready: &[&str]) -> Self {
        let name = format!("universus-adapter-{}-{}", std::process::id(), port);
        let mut command = Command::new("docker");
        command.args(["run", "--rm", "-i", "--name", &name, "--entrypoint", "sh"]);
        command.args(["-p", &format!("127.0.0.1::{port}")]);
        for value in env {
            command.args(["-e", value]);
        }
        let process = command
            .args([
                image,
                "-c",
                "(docker-entrypoint.sh \"$@\" </dev/null &) && cat >/dev/null",
                "sh",
            ])
            .args(daemon)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("docker is required for this test");
        // Dropped, and so stopped, if the wait below panics.
        let mut server = Self {
            process,
            address: String::new(),
        };
        let deadline = Instant::now() + Duration::from_secs(300);
        while !docker(&[&["exec", &name], ready].concat()).status.success() {
            if let Some(status) = server.process.try_wait().unwrap() {
                panic!("docker could not run {image}: {status}");
            }
            assert!(Instant::now() < deadline, "{image} did not become ready");
            sleep(Duration::from_millis(500));
        }
        let published = docker(&["port", &name, &port.to_string()]).stdout;
        server.address = String::from_utf8(published).unwrap().trim().to_string();
        assert!(server.address.starts_with("127.0.0.1:"));
        server
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.process.stdin.take());
        let _ = self.process.wait();
    }
}

fn docker(args: &[&str]) -> Output {
    Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("docker is required for this test")
}

#[tokio::test]
async fn postgres_adapter_executes_script_and_logs() -> Result<()> {
    let unique = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = temp_dir().join(format!("adapter-db-postgres-{unique}"));
    let log_path = dir.join("tenant-pg.log.sql");
    tokio::fs::create_dir_all(&dir).await?;
    // A log written to the default relative path must not land in the repository.
    std::env::set_current_dir(&dir)?;

    let server = Server::start(
        "postgres:16-alpine",
        5432,
        &["POSTGRES_PASSWORD=docker"],
        &["postgres"],
        &["pg_isready", "-h", "127.0.0.1", "-U", "postgres"],
    );
    let url = format!("postgres://postgres:docker@{}/postgres", server.address);

    let config = json!([
        {
            "name": "pg-adapter",
            "driver": "postgres",
            "tenant": "tenant-pg",
            "url": url,
            "logPath": log_path.to_string_lossy()
        }
    ])
    .to_string();

    let registry = bootstrap_from_json(&config).await?;
    let adapter = registry
        .get("pg-adapter")
        .await
        .expect("adapter registered");

    adapter
        .execute_script(
            "CREATE TABLE mig_pg (id SERIAL PRIMARY KEY);\nINSERT INTO mig_pg (id) VALUES (1);",
        )
        .await?;

    let contents = tokio::fs::read_to_string(&log_path).await?;
    assert!(contents.contains("CREATE TABLE"));

    Ok(())
}

#[tokio::test]
async fn mysql_adapter_executes_script_and_logs() -> Result<()> {
    let unique = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = temp_dir().join(format!("adapter-db-mysql-{unique}"));
    let log_path = dir.join("tenant-mysql.log.sql");
    tokio::fs::create_dir_all(&dir).await?;
    // A log written to the default relative path must not land in the repository.
    std::env::set_current_dir(&dir)?;

    let server = Server::start(
        "mysql:8",
        3306,
        &["MYSQL_ROOT_PASSWORD=root"],
        &["mysqld"],
        &["mysqladmin", "ping", "-h127.0.0.1", "-uroot", "-proot"],
    );
    let url = format!("mysql://root:root@{}/mysql", server.address);

    let config = json!([
        {
            "name": "mysql-adapter",
            "driver": "mysql",
            "tenant": "tenant-mysql",
            "url": url,
            "logPath": log_path.to_string_lossy()
        }
    ])
    .to_string();

    let registry = bootstrap_from_json(&config).await?;
    let adapter = registry
        .get("mysql-adapter")
        .await
        .expect("adapter registered");

    adapter
        .execute_script(
            "CREATE TABLE mig_mysql (id INT PRIMARY KEY AUTO_INCREMENT);\nINSERT INTO mig_mysql (id) VALUES (1);",
        )
        .await?;

    let contents = tokio::fs::read_to_string(&log_path).await?;
    assert!(contents.contains("CREATE TABLE"));

    Ok(())
}
