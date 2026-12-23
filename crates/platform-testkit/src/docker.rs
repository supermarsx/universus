//! Thin wrapper over the Docker CLI.

use std::io::Read;
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{random_token, Result};

/// Same image as `database/Dockerfile`.
pub(crate) const IMAGE: &str = "postgres:16-alpine";
pub(crate) const TOKEN_LABEL: &str = "universus.testkit.token";

/// PID 1 waits on stdin; when the owning process goes away the pipe closes and
/// the container exits. `--rm` and tmpfs then leave nothing behind.
const ENTRYPOINT: &str = "mkdir -p /universus && \
    (docker-entrypoint.sh postgres \"$@\" </dev/null &) && cat >/dev/null";

pub(crate) fn run(args: &[&str]) -> Result<String> {
    let output = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run docker: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(format!(
            "docker {} failed ({}): {}{}",
            args.first().unwrap_or(&""),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A container owned by this process.
pub(crate) struct Container {
    pub name: String,
    child: Child,
    log: Arc<Mutex<String>>,
}

impl Container {
    /// `marked` is false only in the test that proves unmarked servers are refused.
    pub fn start(token: &str, password: &str, marked: bool) -> Result<Self> {
        if run(&["image", "inspect", IMAGE]).is_err() {
            run(&["pull", IMAGE])?;
        }
        let name = format!("universus-testkit-{}", random_token());
        let mut command = Command::new("docker");
        command
            .args(["run", "--rm", "-i", "--name", &name])
            .args(["--label", &format!("{TOKEN_LABEL}={token}")])
            .args(["-p", "127.0.0.1::5432"])
            .args(["--tmpfs", "/var/lib/postgresql/data:rw,size=4g"])
            // Passed through the environment so it is not in the process list.
            .env("POSTGRES_PASSWORD", password)
            .args(["-e", "POSTGRES_PASSWORD"])
            .args(["--entrypoint", "sh", IMAGE, "-c", ENTRYPOINT, "sh"]);
        for setting in [
            "fsync=off",
            "synchronous_commit=off",
            "full_page_writes=off",
            "max_connections=500",
        ] {
            command.args(["-c", setting]);
        }
        if marked {
            command.args(["-c", "universus.disposable=on"]);
            command.args(["-c", &format!("universus.testkit_token={token}")]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot run docker: {error}"))?;
        let log = Arc::new(Mutex::new(String::new()));
        let mut stderr = child.stderr.take().expect("piped stderr");
        let sink = log.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read) = stderr.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let mut log = sink.lock().unwrap();
                // Startup diagnostics only; do not grow without bound.
                if log.len() < 64 * 1024 {
                    log.push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
            }
        });
        Ok(Self { name, child, log })
    }

    /// Wait for Docker to publish the port. A Docker that builds images at the
    /// same time can take more than a minute just to create the container. If
    /// `docker run` gives up, this ends at once.
    pub fn address(&mut self) -> Result<SocketAddr> {
        const PATIENCE: Duration = Duration::from_secs(300);
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.child.try_wait().map_err(|error| error.to_string())? {
                return Err(format!(
                    "PostgreSQL container ended ({status}):\n{}",
                    self.log()
                ));
            }
            match published_address(&self.name) {
                Ok(address) => return Ok(address),
                Err(error) if Instant::now() > deadline => {
                    return Err(format!(
                        "no container after {PATIENCE:?}: {error}\n{}",
                        self.log()
                    ))
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    pub fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

pub(crate) fn published_address(container: &str) -> Result<SocketAddr> {
    let output = run(&["port", container, "5432/tcp"])?;
    let mut addresses = output.lines();
    match (addresses.next(), addresses.next()) {
        (Some(address), None) => address
            .trim()
            .parse()
            .map_err(|error| format!("unexpected docker port output {output:?}: {error}")),
        _ => Err(format!(
            "expected exactly one published address for {container}, got {output:?}"
        )),
    }
}
