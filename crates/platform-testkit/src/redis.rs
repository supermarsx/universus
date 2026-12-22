//! Disposable Redis, for tests of what instances share.

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::docker::{run, TOKEN_LABEL};
use crate::random_token;

const IMAGE: &str = "redis:7-alpine";
/// Ends with this process, like the PostgreSQL container.
const ENTRYPOINT: &str =
    "(redis-server --save '' --appendonly no --protected-mode no </dev/null &) && cat >/dev/null";

/// A Redis that only this process uses. Fails the test if Docker is missing.
pub struct TestRedis {
    name: String,
    url: String,
    child: Child,
}

impl TestRedis {
    pub fn start() -> Self {
        if run(&["image", "inspect", IMAGE]).is_err() {
            run(&["pull", IMAGE]).expect("Redis image");
        }
        let name = format!("universus-testkit-redis-{}", random_token());
        let child = Command::new("docker")
            .args(["run", "--rm", "-i", "--name", &name])
            .args(["--label", &format!("{TOKEN_LABEL}={}", random_token())])
            .args(["-p", "127.0.0.1::6379"])
            .args(["--entrypoint", "sh", IMAGE, "-c", ENTRYPOINT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("docker");
        let mut redis = Self {
            name,
            url: String::new(),
            child,
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if run(&["exec", &redis.name, "redis-cli", "ping"]).is_ok_and(|pong| pong == "PONG") {
                break;
            }
            assert!(Instant::now() < deadline, "Redis did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        let address = run(&["port", &redis.name, "6379/tcp"]).expect("Redis port");
        redis.url = format!("redis://{address}");
        redis
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Stops answering, as when the machine hangs. Connections stay open.
    pub fn pause(&self) {
        run(&["pause", &self.name]).expect("docker pause");
    }

    pub fn resume(&self) {
        run(&["unpause", &self.name]).expect("docker unpause");
    }
}

impl Drop for TestRedis {
    fn drop(&mut self) {
        // A paused container cannot notice that its pipe closed.
        let _ = run(&["unpause", &self.name]);
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}
