//! Publishes analytics events to the message broker.
//!
//! The connection is made on first use and remade after a failure, but not more
//! often than every few seconds: in between, callers get an error at once and
//! store the event themselves. An event counts as published only when the
//! broker has confirmed it.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use lapin::options::{BasicPublishOptions, ConfirmSelectOptions, QueueDeclareOptions};
use lapin::types::{FieldTable, ShortString};
use lapin::{BasicProperties, Channel, Confirmation, Connection, ConnectionProperties};
use platform_db::{analytics_queue_of_shard, AnalyticsEvent, ANALYTICS_QUEUE_NAME};
use tokio::time::{timeout, Instant};

use super::AppState;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(2);
const RETRY_PAUSE: Duration = Duration::from_secs(5);
const PERSISTENT: u8 = 2;

pub(super) struct AnalyticsState {
    publisher: Option<Arc<AnalyticsPublisher>>,
}

impl Default for AnalyticsState {
    /// Without `MESSAGE_BROKER_URL` there is no broker and events are stored
    /// directly. The program does not start with an unclear one, see `main`.
    fn default() -> Self {
        let text = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let url = platform_tls::message_broker_url().unwrap_or_else(|error| {
            tracing::error!(%error, "events are stored without the message broker");
            None
        });
        Self {
            publisher: url.map(|url| {
                Arc::new(AnalyticsPublisher {
                    url,
                    queue: text("ANALYTICS_QUEUE_NAME")
                        .unwrap_or_else(|| ANALYTICS_QUEUE_NAME.to_string()),
                    link: RwLock::new(None),
                    retry_at: tokio::sync::Mutex::new(None),
                })
            }),
        }
    }
}

impl AnalyticsState {
    /// Every shard has a queue of its own.
    pub(super) fn of_shard(shard_id: &str) -> Self {
        let mut state = Self::default();
        if let Some(publisher) = state.publisher.as_mut().and_then(Arc::get_mut) {
            publisher.queue = analytics_queue_of_shard(&publisher.queue, shard_id, false);
        }
        state
    }
}

/// The connection is kept because dropping it closes the channel.
struct Link {
    _connection: Connection,
    channel: Channel,
}

pub struct AnalyticsPublisher {
    url: String,
    queue: String,
    link: RwLock<Option<Arc<Link>>>,
    /// Held while connecting. When the next attempt may be made.
    retry_at: tokio::sync::Mutex<Option<Instant>>,
}

impl AppState {
    pub fn analytics_publisher(&self) -> Option<Arc<AnalyticsPublisher>> {
        self.analytics_inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .publisher
            .clone()
    }
}

impl AnalyticsPublisher {
    /// `Ok` means that the event is in the durable queue. After an error it may
    /// be there too, so whoever stores it directly must use the same event id.
    pub async fn publish(&self, event: &AnalyticsEvent) -> Result<(), String> {
        let link = self.link().await?;
        let result = timeout(CONFIRM_TIMEOUT, self.send(&link.channel, event))
            .await
            .unwrap_or_else(|_| Err("the broker did not confirm in time".to_string()));
        if result.is_err() {
            self.discard(&link).await;
        }
        result
    }

    async fn send(&self, channel: &Channel, event: &AnalyticsEvent) -> Result<(), String> {
        let confirmation = channel
            .basic_publish(
                "".into(),
                self.queue_name().map_err(|error| error.to_string())?,
                // Without `mandatory` the broker would confirm an event for a
                // queue that no longer exists, and drop it.
                BasicPublishOptions {
                    mandatory: true,
                    ..BasicPublishOptions::default()
                },
                &event.to_message(),
                BasicProperties::default()
                    .with_delivery_mode(PERSISTENT)
                    .with_content_type("application/json".into())
                    .with_message_id(event.event_id().into()),
            )
            .await
            .map_err(|error| error.to_string())?
            .await
            .map_err(|error| error.to_string())?;
        match confirmation {
            Confirmation::Ack(None) => Ok(()),
            Confirmation::Ack(Some(_)) => Err("the queue does not exist".to_string()),
            Confirmation::Nack(_) => Err("the broker refused the event".to_string()),
            Confirmation::NotRequested => Err("the broker does not confirm".to_string()),
        }
    }

    fn current(&self) -> Option<Arc<Link>> {
        self.link
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|link| link.channel.status().connected())
    }

    async fn link(&self) -> Result<Arc<Link>, String> {
        if let Some(link) = self.current() {
            return Ok(link);
        }
        // One caller connects; the others do not wait for it.
        let Ok(mut retry_at) = self.retry_at.try_lock() else {
            return Err("connecting to the broker".to_string());
        };
        if let Some(link) = self.current() {
            return Ok(link);
        }
        if retry_at.is_some_and(|at| Instant::now() < at) {
            return Err("the broker was unreachable a moment ago".to_string());
        }
        *retry_at = Some(Instant::now() + RETRY_PAUSE);
        let link = timeout(CONNECT_TIMEOUT, self.connect())
            .await
            .map_err(|_| "connecting to the broker took too long".to_string())?
            .map_err(|error| error.to_string())?;
        let link = Arc::new(link);
        *self.link.write().unwrap_or_else(PoisonError::into_inner) = Some(link.clone());
        *retry_at = None;
        Ok(link)
    }

    /// An error if the configured name is too long for the protocol.
    fn queue_name(&self) -> std::io::Result<ShortString> {
        ShortString::try_new(self.queue.as_str()).map_err(std::io::Error::other)
    }

    async fn connect(&self) -> lapin::Result<Link> {
        let tls = platform_tls::amqp_config().map_err(std::io::Error::other)?;
        let connection = Connection::connect_with_config(
            &self.url,
            ConnectionProperties::default(),
            tls,
            lapin::runtime::default_runtime()?,
        )
        .await?;
        let channel = connection.create_channel().await?;
        channel
            .queue_declare(
                self.queue_name()?,
                QueueDeclareOptions {
                    durable: true,
                    ..QueueDeclareOptions::default()
                },
                FieldTable::default(),
            )
            .await?;
        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await?;
        Ok(Link {
            _connection: connection,
            channel,
        })
    }

    /// Give up a link that failed, unless another caller has replaced it.
    async fn discard(&self, failed: &Arc<Link>) {
        {
            let mut link = self.link.write().unwrap_or_else(PoisonError::into_inner);
            if !link
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, failed))
            {
                return;
            }
            *link = None;
        }
        *self.retry_at.lock().await = Some(Instant::now() + RETRY_PAUSE);
    }
}
