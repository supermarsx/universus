//! Disposable cache server, for tests of what instances share: the image that
//! Compose builds from `cache/`, which holds Valkey.

use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::docker::{run, TOKEN_LABEL};
use crate::random_token;

/// Ends with this process, like the PostgreSQL container.
const ENTRYPOINT: &str =
    "(universus-cache --save '' --appendonly no </dev/null &) && cat >/dev/null";

/// A cache that only this process uses. Fails the test if Docker is missing.
pub struct TestCache {
    name: String,
    url: String,
    child: Child,
}

/// The image of this checkout. Docker has built it in a moment if nothing changed.
fn image() -> &'static str {
    static IMAGE: OnceLock<String> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let files = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cache");
        run(&["build", "-q", files]).expect("the image of the cache")
    })
}

impl TestCache {
    pub fn start() -> Self {
        let name = format!("universus-testkit-cache-{}", random_token());
        let child = Command::new("docker")
            .args(["run", "--rm", "-i", "--name", &name])
            .args(["--label", &format!("{TOKEN_LABEL}={}", random_token())])
            .args(["-p", "127.0.0.1::6379"])
            // As in docker-compose.yml.
            .args(["--read-only", "--cap-drop", "ALL"])
            .args(["--security-opt", "no-new-privileges", "--memory", "640m"])
            .args(["--tmpfs", "/data:uid=10001,gid=10001,mode=0700"])
            .args(["--entrypoint", "sh", image(), "-c", ENTRYPOINT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("docker");
        let mut cache = Self {
            name,
            url: String::new(),
            child,
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while !cache.cli(&["PING"]).is_ok_and(|pong| pong == "PONG") {
            assert!(Instant::now() < deadline, "the cache did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        let address = run(&["port", &cache.name, "6379/tcp"]).expect("cache port");
        cache.url = format!("redis://{address}");
        cache
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Runs one command of the server and returns its answer as text.
    pub fn cli(&self, arguments: &[&str]) -> crate::Result<String> {
        run(&[&["exec", &self.name, "valkey-cli"], arguments].concat())
    }

    /// Stops answering, as when the machine hangs. Connections stay open.
    pub fn pause(&self) {
        run(&["pause", &self.name]).expect("docker pause");
    }

    pub fn resume(&self) {
        run(&["unpause", &self.name]).expect("docker unpause");
    }
}

impl Drop for TestCache {
    fn drop(&mut self) {
        // A paused container cannot notice that its pipe closed.
        let _ = run(&["unpause", &self.name]);
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}
