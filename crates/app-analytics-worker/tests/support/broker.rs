//! A disposable message broker: the image that Compose builds from
//! `message-broker/`, with the same rights. Also included by the API gateway's
//! tests.
//!
//! Like the PostgreSQL of `platform-testkit`, the container ends when this
//! process does, because its first process waits on our end of a pipe. For that
//! reason "stopping the broker" stops LavinMQ inside the container.
#![allow(dead_code)]

use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use lapin::options::{BasicPublishOptions, QueueDeclareOptions, QueuePurgeOptions};
use lapin::types::FieldTable;
use lapin::{BasicProperties, Channel, Connection, ConnectionProperties};

/// Starts the broker again whenever it has ended, unless /tmp/down is there.
const ENTRYPOINT: &str = "sed \"$TEST_SETTINGS\" /etc/lavinmq/lavinmq.ini >/tmp/test.ini
    while :; do
        if [ ! -e /tmp/down ]; then
            /usr/local/bin/entrypoint.sh --config=/tmp/test.ini </dev/null >>/tmp/log 2>&1 & echo $! >/tmp/pid
            wait $!; echo ended >>/tmp/ends
        fi
        sleep 0.1
    done & cat >/dev/null";

pub const USER: &str = "test";

/// What a test wants to be different.
#[derive(Default)]
pub struct Wishes<'a> {
    /// A volume instead of memory for the data. The test removes it.
    pub volume: Option<&'a str>,
    /// Size of the data in memory, such as `100m`.
    pub size: Option<&'a str>,
    pub password: Option<&'a str>,
    /// Changes to `lavinmq.ini`, in the words of `sed`.
    pub settings: Option<&'a str>,
}

pub struct TestBroker {
    pub name: String,
    pub password: String,
    child: Mutex<Child>,
    port: u16,
}

pub fn docker(args: &[&str]) -> Result<String, String> {
    let output = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run docker: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        Err(format!("{}: {}", output.status, said.trim()))
    }
}

/// The image of this checkout. Docker has built it in a moment if nothing changed.
fn image() -> &'static str {
    static IMAGE: OnceLock<String> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let files = concat!(env!("CARGO_MANIFEST_DIR"), "/../../message-broker");
        docker(&["build", "-q", files]).expect("the image of the broker")
    })
}

pub fn unique(prefix: &str) -> String {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}-{}-{nonce}", std::process::id())
}

impl TestBroker {
    pub async fn start() -> Self {
        Self::start_with(Wishes::default()).await
    }

    pub async fn start_with(wishes: Wishes<'_>) -> Self {
        let name = unique("universus-testbroker");
        let password = wishes
            .password
            .map_or_else(|| unique("p"), ToString::to_string);
        let data = match wishes.volume {
            Some(volume) => ["-v".to_string(), format!("{volume}:/var/lib/lavinmq")],
            None => [
                "--tmpfs".to_string(),
                format!(
                    "/var/lib/lavinmq:uid=10001,gid=10001,mode=0700,size={}",
                    // Only what is written takes memory. It has to look larger than
                    // the reserve of `lavinmq.ini`.
                    wishes.size.unwrap_or("4g")
                ),
            ],
        };
        let child = Command::new("docker")
            .args(["run", "--rm", "-i", "--name", &name])
            .args(["-p", "127.0.0.1::5672", "-p", "127.0.0.1::15672"])
            // As in docker-compose.yml.
            .args(["--read-only", "--tmpfs", "/tmp", "--cap-drop", "ALL"])
            .args(["--security-opt", "no-new-privileges", "--memory", "256m"])
            .args(data)
            .args(["-e", &format!("MESSAGE_BROKER_USER={USER}")])
            .env("MESSAGE_BROKER_PASSWORD", &password)
            .args(["-e", "MESSAGE_BROKER_PASSWORD"])
            .args([
                "-e",
                &format!("TEST_SETTINGS={}", wishes.settings.unwrap_or("")),
            ])
            .args(["--entrypoint", "sh", image(), "-c", ENTRYPOINT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            // What Docker says if it gives up belongs into the output of the test.
            .stderr(Stdio::inherit())
            .spawn()
            .expect("docker is required");
        let mut broker = Self {
            name,
            password,
            child: Mutex::new(child),
            port: 0,
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        broker.port = loop {
            match broker.published("5672") {
                Ok(port) => break port,
                Err(error) if Instant::now() > deadline => panic!("no broker port: {error}"),
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        };
        broker.wait_until_up().await;
        broker
    }

    /// The port of this machine that leads to one of the container.
    pub fn published(&self, port: &str) -> Result<u16, String> {
        let text = docker(&["port", &self.name, &format!("{port}/tcp")])?;
        text.lines()
            .next()
            .and_then(|line| line.rsplit(':').next())
            .and_then(|port| port.parse().ok())
            .ok_or(text)
    }

    pub fn url(&self) -> String {
        self.url_as(USER, &self.password)
    }

    pub fn url_as(&self, user: &str, password: &str) -> String {
        format!("amqp://{user}:{password}@127.0.0.1:{}", self.port)
    }

    pub async fn try_connect(&self) -> Result<Connection, String> {
        try_connect_to(&self.url()).await
    }

    pub async fn wait_until_up(&self) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            match self.try_connect().await {
                Ok(connection) => {
                    connection.close(200, "".into()).await.unwrap();
                    return;
                }
                Err(error) if Instant::now() > deadline || self.ended().is_some() => {
                    let log = self.inside("tail -n 30 /tmp/log");
                    let ended = self.ended();
                    panic!("broker is not up: {error}; `docker run` ended: {ended:?}; its log: {log:?}")
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(300)).await,
            }
        }
    }

    /// How the container ended, if it has. Nothing in a test ends it but `docker kill`.
    fn ended(&self) -> Option<std::process::ExitStatus> {
        self.child.lock().unwrap().try_wait().unwrap()
    }

    /// Runs a line of shell in the container.
    pub fn inside(&self, line: &str) -> Result<String, String> {
        docker(&["exec", &self.name, "sh", "-c", line])
    }

    pub async fn go_down(&self) {
        // Ends as after `docker stop`.
        self.inside("touch /tmp/down; kill -TERM $(cat /tmp/pid); while kill -0 $(cat /tmp/pid); do sleep 0.1; done 2>/dev/null")
            .unwrap();
        assert!(self.try_connect().await.is_err(), "the broker is down");
    }

    pub async fn come_back(&self) {
        self.inside("rm /tmp/down").unwrap();
        self.wait_until_up().await;
    }

    /// Accepts connections but answers nothing.
    pub fn freeze(&self) {
        docker(&["pause", &self.name]).unwrap();
    }

    pub fn thaw(&self) {
        docker(&["unpause", &self.name]).unwrap();
    }

    pub async fn channel(&self) -> (Connection, Channel) {
        let connection = self.try_connect().await.unwrap();
        let channel = connection.create_channel().await.unwrap();
        (connection, channel)
    }

    /// Messages waiting for a consumer. Declares the queue if it is missing.
    pub async fn waiting(&self, queue: &str) -> u32 {
        let (connection, channel) = self.channel().await;
        let declared = declare(&channel, queue).await;
        connection.close(200, "".into()).await.unwrap();
        declared
    }

    pub async fn purge(&self, queue: &str) {
        let (connection, channel) = self.channel().await;
        channel
            .queue_purge(queue.into(), QueuePurgeOptions::default())
            .await
            .unwrap();
        connection.close(200, "".into()).await.unwrap();
    }

    pub async fn publish(&self, queue: &str, bodies: &[Vec<u8>]) {
        let (connection, channel) = self.channel().await;
        declare(&channel, queue).await;
        for body in bodies {
            channel
                .basic_publish(
                    "".into(),
                    queue.into(),
                    BasicPublishOptions::default(),
                    body,
                    BasicProperties::default().with_delivery_mode(2),
                )
                .await
                .unwrap();
        }
        // Closing waits until the broker has processed what was sent before.
        connection.close(200, "".into()).await.unwrap();
    }
}

pub async fn try_connect_to(url: &str) -> Result<Connection, String> {
    tokio::time::timeout(
        Duration::from_secs(5),
        Connection::connect(url, ConnectionProperties::default()),
    )
    .await
    .map_err(|_| "timeout".to_string())?
    .map_err(|error| error.to_string())
}

pub async fn declare(channel: &Channel, queue: &str) -> u32 {
    channel
        .queue_declare(
            queue.into(),
            QueueDeclareOptions {
                durable: true,
                ..QueueDeclareOptions::default()
            },
            FieldTable::default(),
        )
        .await
        .unwrap()
        .message_count()
}

impl Drop for TestBroker {
    fn drop(&mut self) {
        let _ = docker(&["unpause", &self.name]);
        let child = self
            .child
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop(child.stdin.take());
        let _ = child.wait();
    }
}
