//! Moves analytics events from the message broker to PostgreSQL in batches.
//!
//! A message is acknowledged only after its event is committed. While the
//! database is down the batch is kept and tried again; while the broker is down
//! the worker reconnects. Either way messages stay in the queue. An event that
//! is delivered twice is stored once, because its id is unique.
//!
//! Only a message that can never be stored is dropped: one that is not a valid
//! event. It is counted and logged without its content.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use lapin::message::Delivery;
use lapin::options::{
    BasicAckOptions, BasicConsumeOptions, BasicQosOptions, BasicRejectOptions, QueueDeclareOptions,
};
use lapin::types::{FieldTable, ShortString};
use lapin::{Channel, Connection, ConnectionProperties, Consumer};
use platform_db::{AnalyticsEvent, AnalyticsStoreResult, Database, ShardRouter};
use platform_observability::metrics::{Counter, Gauge};
use platform_observability::work::on_this_shard;
use tokio::sync::watch;
use tokio::time::{sleep, timeout, timeout_at, Instant};

pub const SERVICE_NAME: &str = "app-analytics-worker";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

static EVENTS: Counter = Counter::new(
    "universus_analytics_events_total",
    "Events from the queue: stored, duplicate, refused without consent, or invalid",
    &["result"],
);
static STORE_FAILURES: Counter = Counter::new(
    "universus_analytics_store_failures_total",
    "Attempts to store a batch that failed. It is tried again",
    &[],
);
static CONNECTED: AtomicBool = AtomicBool::new(false);
static WAITING: Gauge = Gauge::new(
    "universus_broker_messages_waiting",
    "Messages in the queue of the broker after the last batch",
    &["queue"],
);

#[derive(Clone)]
pub struct ConsumerConfig {
    pub broker_url: String,
    pub queue_name: String,
    /// Most events in one insert.
    pub batch_size: u16,
    /// Longest time the first event of a batch waits for others.
    pub batch_wait: Duration,
    /// First pause after a failure. It doubles up to `retry_max`.
    pub retry_initial: Duration,
    pub retry_max: Duration,
    /// Where failures are announced, if anywhere.
    pub realtime_url: Option<String>,
}

#[derive(Default)]
pub struct WorkerMetrics {
    pub stored: AtomicU64,
    pub duplicates: AtomicU64,
    /// Without consent when they arrived here.
    pub refused: AtomicU64,
    /// Not a valid event; dropped.
    pub invalid: AtomicU64,
    /// Failed attempts to store a batch. The batch is tried again.
    pub store_failures: AtomicU64,
}

impl fmt::Display for WorkerMetrics {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "stored={} duplicates={} refused={} invalid={} store_failures={}",
            self.stored.load(Ordering::Relaxed),
            self.duplicates.load(Ordering::Relaxed),
            self.refused.load(Ordering::Relaxed),
            self.invalid.load(Ordering::Relaxed),
            self.store_failures.load(Ordering::Relaxed),
        )
    }
}

struct Backoff {
    next: Duration,
    initial: Duration,
    max: Duration,
}

impl Backoff {
    fn new(config: &ConsumerConfig) -> Self {
        Self {
            next: config.retry_initial,
            initial: config.retry_initial,
            max: config.retry_max,
        }
    }

    fn step(&mut self) -> Duration {
        let current = self.next;
        self.next = (current * 2).min(self.max);
        current
    }

    fn reset(&mut self) {
        self.next = self.initial;
    }
}

/// Whether the queue of the broker is being read.
pub fn broker_answers() -> Result<(), String> {
    CONNECTED
        .load(Ordering::Acquire)
        .then_some(())
        .ok_or_else(|| "there is no connection to the broker".to_string())
}

/// Consume until `stop` becomes true. Never returns because of a failure.
pub async fn run(
    config: &ConsumerConfig,
    database: &Database,
    metrics: &WorkerMetrics,
    stop: watch::Receiver<bool>,
) {
    run_on_shards(config, &database.clone().into(), metrics, stop).await;
}

/// The same with several shards. An event is stored where its universe is by
/// then, so those in the queue of a shard follow a universe that has moved.
pub async fn run_on_shards(
    config: &ConsumerConfig,
    database: &ShardRouter,
    metrics: &WorkerMetrics,
    mut stop: watch::Receiver<bool>,
) {
    let mut backoff = Backoff::new(config);
    while !*stop.borrow() {
        match consume(config, database, metrics, &mut stop, &mut backoff).await {
            Ok(()) => return,
            Err(error) => {
                CONNECTED.store(false, Ordering::Release);
                let pause = backoff.step();
                tracing::warn!(
                    service = SERVICE_NAME,
                    %error,
                    retry_in_ms = pause.as_millis() as u64,
                    "analytics queue connection lost"
                );
                unless_stopped(&mut stop, sleep(pause)).await;
            }
        }
    }
}

/// `None` when the worker is to stop.
async fn unless_stopped<T>(
    stop: &mut watch::Receiver<bool>,
    work: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        // An error means that nobody can stop the worker any more.
        _ = stop.wait_for(|stopped| *stopped) => None,
        result = work => Some(result),
    }
}

/// One connection. `Ok` when the worker is to stop.
async fn consume(
    config: &ConsumerConfig,
    database: &ShardRouter,
    metrics: &WorkerMetrics,
    stop: &mut watch::Receiver<bool>,
    backoff: &mut Backoff,
) -> Result<(), String> {
    let opening = timeout(CONNECT_TIMEOUT, open(config));
    let Some(opened) = unless_stopped(stop, opening).await else {
        return Ok(());
    };
    let (connection, channel, mut consumer) = opened
        .map_err(|_| "connecting to the broker took too long".to_string())?
        .map_err(|error| error.to_string())?;
    backoff.reset();
    CONNECTED.store(true, Ordering::Release);
    tracing::info!(
        service = SERVICE_NAME,
        queue_name = %config.queue_name,
        batch_size = config.batch_size,
        "consuming analytics events"
    );

    let queue_name = ShortString::try_new(&config.queue_name).map_err(|error| error.to_string())?;
    while let Some(batch) = unless_stopped(stop, next_batch(config, &mut consumer)).await {
        store_batch(config, database, metrics, stop, &channel, batch?).await?;
        let queue = QueueDeclareOptions {
            passive: true,
            ..QueueDeclareOptions::default()
        };
        let declared = channel
            .queue_declare(queue_name.clone(), queue, FieldTable::default())
            .await
            .map_err(|error| error.to_string())?;
        WAITING.set(
            &[&on_this_shard("analytics")],
            f64::from(declared.message_count()),
        );
    }
    // Unacknowledged messages go back to the queue.
    if let Err(error) = connection.close(200, "shutdown".into()).await {
        tracing::debug!(service = SERVICE_NAME, %error, "the connection to the broker did not close cleanly");
    }
    Ok(())
}

async fn open(config: &ConsumerConfig) -> lapin::Result<(Connection, Channel, Consumer)> {
    let queue = ShortString::try_new(&config.queue_name).map_err(std::io::Error::other)?;
    let tls = platform_tls::amqp_config().map_err(std::io::Error::other)?;
    let connection = Connection::connect_with_config(
        &config.broker_url,
        ConnectionProperties::default(),
        tls,
        lapin::runtime::default_runtime()?,
    )
    .await?;
    let channel = connection.create_channel().await?;
    channel
        .basic_qos(
            config.batch_size.max(1).saturating_mul(2),
            BasicQosOptions::default(),
        )
        .await?;
    channel
        .queue_declare(
            queue.clone(),
            QueueDeclareOptions {
                durable: true,
                ..QueueDeclareOptions::default()
            },
            FieldTable::default(),
        )
        .await?;
    let consumer = channel
        .basic_consume(
            queue,
            // The broker gives every consumer a tag of its own.
            "".into(),
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await?;
    Ok((connection, channel, consumer))
}

/// At least one message; more if they arrive within `batch_wait`.
async fn next_batch(
    config: &ConsumerConfig,
    consumer: &mut Consumer,
) -> Result<Vec<Delivery>, String> {
    let ended = || "the consumer was cancelled".to_string();
    let first = consumer.next().await.ok_or_else(ended)?;
    let mut batch = vec![first.map_err(|error| error.to_string())?];
    let deadline = Instant::now() + config.batch_wait;
    while batch.len() < usize::from(config.batch_size.max(1)) {
        match timeout_at(deadline, consumer.next()).await {
            Err(_) => break,
            Ok(delivery) => batch.push(
                delivery
                    .ok_or_else(ended)?
                    .map_err(|error| error.to_string())?,
            ),
        }
    }
    Ok(batch)
}

async fn store_batch(
    config: &ConsumerConfig,
    database: &ShardRouter,
    metrics: &WorkerMetrics,
    stop: &mut watch::Receiver<bool>,
    channel: &Channel,
    batch: Vec<Delivery>,
) -> Result<(), String> {
    let mut events = Vec::with_capacity(batch.len());
    let mut last_valid = None;
    let mut invalid = 0;
    for delivery in &batch {
        match AnalyticsEvent::from_message(&delivery.data) {
            Ok(event) => {
                events.push(event);
                last_valid = Some(delivery.delivery_tag);
            }
            Err(error) => {
                invalid += 1;
                tracing::warn!(
                    service = SERVICE_NAME,
                    %error,
                    bytes = delivery.data.len(),
                    "dropped an invalid analytics message"
                );
                delivery
                    .reject(BasicRejectOptions { requeue: false })
                    .await
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    if invalid > 0 {
        metrics.invalid.fetch_add(invalid, Ordering::Relaxed);
        EVENTS.add(&["invalid"], invalid);
        announce(
            config,
            "analytics.messages.invalid",
            serde_json::json!({ "count": invalid }),
        )
        .await;
    }
    let Some(last_valid) = last_valid else {
        return Ok(());
    };

    let mut backoff = Backoff::new(config);
    let mut announced = false;
    let result = loop {
        match store(database, &events).await {
            Ok(result) => break result,
            Err(error) => {
                metrics.store_failures.fetch_add(1, Ordering::Relaxed);
                STORE_FAILURES.add(&[], 1);
                let pause = backoff.step();
                tracing::error!(
                    service = SERVICE_NAME,
                    %error,
                    events = events.len(),
                    retry_in_ms = pause.as_millis() as u64,
                    "failed to store analytics events"
                );
                if !announced {
                    announced = true;
                    announce(
                        config,
                        "analytics.storage.failed",
                        serde_json::json!({ "events": events.len() }),
                    )
                    .await;
                }
                if unless_stopped(stop, sleep(pause)).await.is_none() {
                    // Not acknowledged, so the broker delivers it again.
                    return Ok(());
                }
                if !channel.status().connected() {
                    return Err("connection lost while the database was down".to_string());
                }
            }
        }
    };
    metrics.stored.fetch_add(result.stored, Ordering::Relaxed);
    metrics
        .duplicates
        .fetch_add(result.duplicates, Ordering::Relaxed);
    metrics.refused.fetch_add(result.refused, Ordering::Relaxed);
    EVENTS.add(&["stored"], result.stored);
    EVENTS.add(&["duplicate"], result.duplicates);
    EVENTS.add(&["refused"], result.refused);
    channel
        .basic_ack(last_valid, BasicAckOptions { multiple: true })
        .await
        .map_err(|error| error.to_string())?;
    tracing::debug!(service = SERVICE_NAME, %metrics, "stored a batch");
    Ok(())
}

async fn store(
    shards: &ShardRouter,
    events: &[AnalyticsEvent],
) -> Result<AnalyticsStoreResult, String> {
    if let Some(only) = shards.only_shard() {
        return only.database().store_analytics_events(events).await;
    }
    let mut total = AnalyticsStoreResult::default();
    let mut places: BTreeMap<String, (Database, Vec<AnalyticsEvent>)> = BTreeMap::new();
    for event in events {
        let shard = shards
            .shard_of_universe(event.universe_id())
            .await
            .map_err(|error| error.to_string())?;
        match shard {
            Some(shard) => places
                .entry(shard.shard_id().to_string())
                .or_insert_with(|| (shard.database().clone(), Vec::new()))
                .1
                .push(event.clone()),
            // As for a player who is not there any more.
            None => total.refused += 1,
        }
    }
    for (database, events) in places.into_values() {
        let result = database.store_analytics_events(&events).await?;
        total.stored += result.stored;
        total.duplicates += result.duplicates;
        total.refused += result.refused;
    }
    Ok(total)
}

async fn announce(config: &ConsumerConfig, event_type: &str, payload: serde_json::Value) {
    let Some(url) = &config.realtime_url else {
        return;
    };
    let event = platform_events::build_event(event_type, &payload);
    if let Err(error) = platform_events::publish_http(url, "ops.analytics", &event).await {
        tracing::warn!(service = SERVICE_NAME, event_type, %error, "failed to publish ops event");
    }
}
