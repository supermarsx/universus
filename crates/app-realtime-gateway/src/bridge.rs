use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::Json;
use futures_util::StreamExt;
use redis::AsyncCommands;
use serde::{Deserialize, Serialize};

use crate::channels::authorize_channel;
use crate::sessions::ConnectionHub;
use crate::state::{AppState, RecentEventItem};
use crate::{Envelope, ErrorEnvelope, SERVICE_NAME};

const REDIS_BUS_CHANNEL: &str = "universus.realtime.events.v1";
const DEFAULT_QUEUE_CAPACITY: usize = 64;
const DEFAULT_MAX_SUBSCRIPTIONS: usize = 32;
const DEFAULT_HEARTBEAT_INTERVAL_SECONDS: usize = 30;
const DEFAULT_IDLE_TIMEOUT_SECONDS: usize = 90;

const REDIS_RECONNECT_DELAY: Duration = Duration::from_secs(1);
const REDIS_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct BusEvent {
    pub event_id: String,
    pub channel: String,
    pub event: String,
    pub sequence: u64,
}

#[derive(Clone)]
pub(crate) struct RealtimeRuntime {
    pub(crate) inner: Arc<RuntimeInner>,
}

pub(crate) struct RuntimeInner {
    pub(crate) hub: ConnectionHub,
    pub(crate) backend: FanoutBackend,
    pub(crate) redis_connected: Arc<AtomicBool>,
    pub(crate) queue_capacity: usize,
    pub(crate) max_subscriptions: usize,
    pub(crate) heartbeat_interval: Duration,
    pub(crate) idle_timeout: Duration,
}

pub(crate) struct PublishReceipt {
    pub delivered_to: Option<usize>,
    pub local_subscribers: usize,
    pub delivery_scope: &'static str,
}

#[derive(Clone)]
pub(crate) enum FanoutBackend {
    Local,
    Redis(redis::Client),
    RedisUnavailable,
}

impl RealtimeRuntime {
    pub(crate) fn local() -> Self {
        Self::with_backend(FanoutBackend::Local, true)
    }

    pub(crate) fn redis_unavailable() -> Self {
        Self::with_backend(FanoutBackend::RedisUnavailable, false)
    }

    pub(crate) async fn redis(url: &str, require_initial_connection: bool) -> Result<Self, String> {
        let client = redis::Client::open(url).map_err(|error| error.to_string())?;
        let initial = prepare_pubsub(&client).await;
        if require_initial_connection && initial.is_err() {
            return Err("Redis pub/sub is unavailable".to_string());
        }

        let runtime = Self::with_backend(FanoutBackend::Redis(client.clone()), initial.is_ok());
        let hub = runtime.inner.hub.clone();
        let connected = runtime.inner.redis_connected.clone();
        tokio::spawn(redis_listener_loop(client, initial.ok(), hub, connected));
        Ok(runtime)
    }

    fn with_backend(backend: FanoutBackend, connected: bool) -> Self {
        let queue_capacity =
            parse_positive_env("REALTIME_WS_QUEUE_CAPACITY", DEFAULT_QUEUE_CAPACITY);
        let max_subscriptions =
            parse_positive_env("REALTIME_WS_MAX_SUBSCRIPTIONS", DEFAULT_MAX_SUBSCRIPTIONS);
        let heartbeat_interval = Duration::from_secs(parse_positive_env(
            "REALTIME_WS_HEARTBEAT_INTERVAL_SECS",
            DEFAULT_HEARTBEAT_INTERVAL_SECONDS,
        ) as u64);
        let idle_timeout = Duration::from_secs(parse_positive_env(
            "REALTIME_WS_IDLE_TIMEOUT_SECS",
            DEFAULT_IDLE_TIMEOUT_SECONDS,
        ) as u64);
        Self {
            inner: Arc::new(RuntimeInner {
                hub: ConnectionHub::default(),
                backend,
                redis_connected: Arc::new(AtomicBool::new(connected)),
                queue_capacity,
                max_subscriptions,
                heartbeat_interval,
                idle_timeout,
            }),
        }
    }

    pub(crate) fn transport_name(&self) -> &'static str {
        match self.inner.backend {
            FanoutBackend::Local => "local",
            FanoutBackend::Redis(_) | FanoutBackend::RedisUnavailable => "redis",
        }
    }

    pub(crate) fn redis_configured(&self) -> bool {
        !matches!(self.inner.backend, FanoutBackend::Local)
    }

    pub(crate) fn redis_connected(&self) -> bool {
        self.inner.redis_connected.load(Ordering::Acquire)
    }

    pub(crate) fn is_ready(&self) -> bool {
        !self.redis_configured() || self.redis_connected()
    }

    pub(crate) fn active_connections(&self) -> usize {
        self.inner.hub.active_connections()
    }

    pub(crate) fn dropped_events(&self) -> u64 {
        self.inner.hub.dropped_events.load(Ordering::Relaxed)
    }

    pub(crate) fn backpressure_disconnects(&self) -> u64 {
        self.inner
            .hub
            .backpressure_disconnects
            .load(Ordering::Relaxed)
    }

    pub(crate) fn queue_capacity(&self) -> usize {
        self.inner.queue_capacity
    }

    pub(crate) fn max_subscriptions(&self) -> usize {
        self.inner.max_subscriptions
    }

    pub(crate) fn heartbeat_interval_seconds(&self) -> u64 {
        self.inner.heartbeat_interval.as_secs()
    }

    pub(crate) fn idle_timeout_seconds(&self) -> u64 {
        self.inner.idle_timeout.as_secs()
    }

    pub(crate) fn channel_snapshot(&self) -> Vec<(String, usize)> {
        self.inner.hub.channel_snapshot()
    }

    pub(crate) async fn publish(&self, event: BusEvent) -> Result<PublishReceipt, String> {
        match &self.inner.backend {
            FanoutBackend::Local => {
                let local_subscribers = self.inner.hub.subscriber_count(&event.channel);
                let delivered_to = self.inner.hub.dispatch(event);
                Ok(PublishReceipt {
                    delivered_to: Some(delivered_to),
                    local_subscribers,
                    delivery_scope: "local_process",
                })
            }
            FanoutBackend::RedisUnavailable => Err("Redis pub/sub is unavailable".to_string()),
            FanoutBackend::Redis(client) => {
                if !self.redis_connected() {
                    return Err("Redis pub/sub is unavailable".to_string());
                }
                let payload = serde_json::to_string(&event).map_err(|error| error.to_string())?;
                let mut connection = tokio::time::timeout(
                    REDIS_CONNECT_TIMEOUT,
                    client.get_multiplexed_async_connection(),
                )
                .await
                .map_err(|_| "Redis publish connection timed out".to_string())?
                .map_err(|error| error.to_string())?;
                let _: usize = connection
                    .publish(REDIS_BUS_CHANNEL, payload)
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(PublishReceipt {
                    delivered_to: None,
                    local_subscribers: self.inner.hub.subscriber_count(&event.channel),
                    delivery_scope: "redis_cluster_accepted",
                })
            }
        }
    }
}

fn parse_positive_env(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

async fn prepare_pubsub(client: &redis::Client) -> Result<redis::aio::PubSub, redis::RedisError> {
    let mut pubsub = tokio::time::timeout(REDIS_CONNECT_TIMEOUT, client.get_async_pubsub())
        .await
        .map_err(|_| redis_timeout_error())??;
    tokio::time::timeout(REDIS_CONNECT_TIMEOUT, pubsub.subscribe(REDIS_BUS_CHANNEL))
        .await
        .map_err(|_| redis_timeout_error())??;
    Ok(pubsub)
}

fn redis_timeout_error() -> redis::RedisError {
    redis::RedisError::from((redis::ErrorKind::IoError, "Redis connection timed out"))
}

async fn redis_listener_loop(
    client: redis::Client,
    mut pubsub: Option<redis::aio::PubSub>,
    hub: ConnectionHub,
    connected: Arc<AtomicBool>,
) {
    loop {
        if pubsub.is_none() {
            match prepare_pubsub(&client).await {
                Ok(new_pubsub) => pubsub = Some(new_pubsub),
                Err(error) => {
                    connected.store(false, Ordering::Release);
                    tracing::warn!(service = SERVICE_NAME, error_kind = ?error.kind(), "Redis pub/sub unavailable");
                    tokio::time::sleep(REDIS_RECONNECT_DELAY).await;
                    continue;
                }
            }
        }

        connected.store(true, Ordering::Release);
        let mut active = pubsub.take().expect("pubsub initialized");
        {
            let mut messages = active.on_message();
            while let Some(message) = messages.next().await {
                let payload = match message.get_payload::<String>() {
                    Ok(payload) => payload,
                    Err(_) => continue,
                };
                if let Ok(event) = serde_json::from_str::<BusEvent>(&payload) {
                    hub.dispatch(event);
                }
            }
        }
        connected.store(false, Ordering::Release);
        tokio::time::sleep(REDIS_RECONNECT_DELAY).await;
    }
}

#[derive(Deserialize)]
pub(crate) struct PublishRequest {
    channel: String,
    event: String,
}

#[derive(Serialize)]
struct PublishPayload {
    channel: String,
    event: String,
    delivered_to: Option<usize>,
    local_subscribers: usize,
    delivery_scope: &'static str,
    accepted: bool,
    publish_sequence: u64,
}

#[derive(Serialize)]
pub(crate) struct RecentEventsResponse {
    events: Vec<RecentEventItem>,
    total: usize,
}

#[derive(Default, Deserialize)]
pub(crate) struct RecentEventsQuery {
    limit: Option<usize>,
}

pub(crate) async fn publish(
    State(state): State<AppState>,
    Extension(auth_user): Extension<platform_auth::AuthUser>,
    Json(request): Json<PublishRequest>,
) -> (StatusCode, Json<serde_json::Value>) {
    if request.channel.trim().is_empty() || request.event.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: "channel and event are required".to_string(),
            })),
        );
    }
    let channel = match authorize_channel(&auth_user, &request.channel) {
        Ok(channel) => channel,
        Err(code) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!(ErrorEnvelope {
                    status: "error",
                    error: code.to_string(),
                })),
            )
        }
    };
    if request.event.len() > 64 * 1024 {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: "event exceeds 65536 bytes".to_string(),
            })),
        );
    }

    let publish_sequence = {
        let mut store = state.inner.lock().expect("state lock poisoned");
        store.publish_sequence = store.publish_sequence.saturating_add(1);
        store.publish_sequence
    };
    let instance = std::env::var("HOSTNAME").unwrap_or_else(|_| SERVICE_NAME.to_string());
    let bus_event = BusEvent {
        event_id: format!("{instance}:{}:{publish_sequence}", std::process::id()),
        channel: channel.clone(),
        event: request.event.clone(),
        sequence: publish_sequence,
    };
    let receipt = match state.runtime.publish(bus_event).await {
        Ok(receipt) => receipt,
        Err(_) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!(ErrorEnvelope {
                    status: "error",
                    error: "realtime fanout unavailable".to_string(),
                })),
            )
        }
    };

    {
        let mut store = state.inner.lock().expect("state lock poisoned");
        store.recent_events.push(RecentEventItem {
            channel: channel.clone(),
            event: request.event.clone(),
            publish_sequence,
        });
        if store.recent_events.len() > 200 {
            let drop_count = store.recent_events.len() - 200;
            store.recent_events.drain(0..drop_count);
        }
    }

    (
        StatusCode::OK,
        Json(serde_json::json!(Envelope {
            status: "ok",
            data: PublishPayload {
                channel,
                event: request.event,
                delivered_to: receipt.delivered_to,
                local_subscribers: receipt.local_subscribers,
                delivery_scope: receipt.delivery_scope,
                accepted: true,
                publish_sequence,
            },
        })),
    )
}

pub(crate) async fn recent_events(
    State(state): State<AppState>,
    Query(query): Query<RecentEventsQuery>,
) -> Json<RecentEventsResponse> {
    let store = state.inner.lock().expect("state lock poisoned");
    let limit = query.limit.unwrap_or(50).max(1);
    let total = store.recent_events.len();
    let events = store
        .recent_events
        .iter()
        .rev()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>();
    Json(RecentEventsResponse { events, total })
}
