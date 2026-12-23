//! A disposable RabbitMQ. Also included by the API gateway's tests.
//!
//! Like the PostgreSQL of `platform-testkit`, the container ends when this
//! process does, because its first process waits on our end of a pipe. For that
//! reason "stopping the broker" stops RabbitMQ inside the container.
#![allow(dead_code)]

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use lapin::options::{BasicPublishOptions, QueueDeclareOptions, QueuePurgeOptions};
use lapin::types::FieldTable;
use lapin::{BasicProperties, Channel, Connection, ConnectionProperties};

/// Same image as `docker-compose.yml`.
const IMAGE: &str = "rabbitmq:3.13-management";
const ENTRYPOINT: &str = "(docker-entrypoint.sh rabbitmq-server </dev/null &) && cat >/dev/null";

pub struct RabbitMq {
    name: String,
    password: String,
    child: Child,
    port: u16,
}

fn docker(args: &[&str]) -> Result<String, String> {
    let output = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run docker: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

impl RabbitMq {
    pub async fn start() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!("universus-testrabbit-{}-{nonce}", std::process::id());
        let password = format!("p{nonce}");
        let child = Command::new("docker")
            .args(["run", "--rm", "-i", "--name", &name])
            .args(["-p", "127.0.0.1::5672", "--tmpfs", "/var/lib/rabbitmq"])
            .args(["-e", "RABBITMQ_DEFAULT_USER=test"])
            .env("RABBITMQ_DEFAULT_PASS", &password)
            .args(["-e", "RABBITMQ_DEFAULT_PASS"])
            .args(["--entrypoint", "sh", IMAGE, "-c", ENTRYPOINT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("docker is required");
        let mut broker = Self {
            name,
            password,
            child,
            port: 0,
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        broker.port = loop {
            let published = docker(&["port", &broker.name, "5672/tcp"]).and_then(|text| {
                text.lines()
                    .next()
                    .and_then(|line| line.rsplit(':').next())
                    .and_then(|port| port.parse().ok())
                    .ok_or(text)
            });
            match published {
                Ok(port) => break port,
                Err(error) if Instant::now() > deadline => panic!("no broker port: {error}"),
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        };
        broker.wait_until_up().await;
        broker
    }

    pub fn url(&self) -> String {
        format!("amqp://test:{}@127.0.0.1:{}", self.password, self.port)
    }

    async fn try_connect(&self) -> Result<Connection, String> {
        tokio::time::timeout(
            Duration::from_secs(5),
            Connection::connect(&self.url(), ConnectionProperties::default()),
        )
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|error| error.to_string())
    }

    async fn wait_until_up(&self) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            match self.try_connect().await {
                Ok(connection) => {
                    connection.close(200, "".into()).await.unwrap();
                    return;
                }
                Err(error) if Instant::now() > deadline => panic!("broker is not up: {error}"),
                Err(_) => tokio::time::sleep(Duration::from_millis(300)).await,
            }
        }
    }

    pub async fn go_down(&self) {
        docker(&["exec", &self.name, "rabbitmqctl", "stop_app"]).unwrap();
        assert!(self.try_connect().await.is_err(), "the broker is down");
    }

    pub async fn come_back(&self) {
        docker(&["exec", &self.name, "rabbitmqctl", "start_app"]).unwrap();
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

async fn declare(channel: &Channel, queue: &str) -> u32 {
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

impl Drop for RabbitMq {
    fn drop(&mut self) {
        let _ = docker(&["unpause", &self.name]);
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}
