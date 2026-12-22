use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{close_code, CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{
    header::{AUTHORIZATION, COOKIE, HOST, ORIGIN},
    HeaderMap, StatusCode, Uri,
};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use platform_auth::SessionLookup;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::bridge::BusEvent;
use crate::channels::{authorize_channel_inner, ChannelError};
use crate::state::AppState;
use crate::{auth_failure, session_failure};

const MAX_INBOUND_MESSAGE_BYTES: usize = 16 * 1024;
const MAX_PROTOCOL_ERRORS: u8 = 3;

#[derive(Clone, Default)]
pub(crate) struct ConnectionHub {
    inner: Arc<Mutex<HubState>>,
    pub(crate) dropped_events: Arc<AtomicU64>,
    pub(crate) backpressure_disconnects: Arc<AtomicU64>,
}

#[derive(Default)]
struct HubState {
    next_connection_id: u64,
    connections: HashMap<u64, ConnectionEntry>,
}

struct ConnectionEntry {
    user: platform_auth::AuthUser,
    subscriptions: HashSet<String>,
    outbound: mpsc::Sender<ServerFrame>,
    disconnect: watch::Sender<bool>,
}

struct ConnectionHandle {
    id: u64,
    outbound: mpsc::Receiver<ServerFrame>,
    disconnect: watch::Receiver<bool>,
    initial_subscriptions: Vec<String>,
}

impl ConnectionHub {
    fn register(&self, user: platform_auth::AuthUser, queue_capacity: usize) -> ConnectionHandle {
        let (outbound_tx, outbound_rx) = mpsc::channel(queue_capacity);
        let (disconnect_tx, disconnect_rx) = watch::channel(false);
        let mut subscriptions = HashSet::from([
            format!("player:{}", user.user_id),
            platform_events::user_notification_channel(&user.user_id),
        ]);
        if let Some(universe_id) = user.universe_id {
            subscriptions.insert(format!("universe:{universe_id}"));
        }
        subscriptions.insert("global".to_string());

        let mut state = self.inner.lock().expect("realtime hub lock poisoned");
        state.next_connection_id = state.next_connection_id.saturating_add(1);
        let id = state.next_connection_id;
        let mut initial_subscriptions = subscriptions.iter().cloned().collect::<Vec<_>>();
        initial_subscriptions.sort();
        state.connections.insert(
            id,
            ConnectionEntry {
                user,
                subscriptions,
                outbound: outbound_tx,
                disconnect: disconnect_tx,
            },
        );

        ConnectionHandle {
            id,
            outbound: outbound_rx,
            disconnect: disconnect_rx,
            initial_subscriptions,
        }
    }

    fn remove(&self, connection_id: u64) {
        self.inner
            .lock()
            .expect("realtime hub lock poisoned")
            .connections
            .remove(&connection_id);
    }

    fn subscribe(
        &self,
        connection_id: u64,
        channel: &str,
        max_subscriptions: usize,
    ) -> Result<String, ChannelError> {
        let mut state = self.inner.lock().expect("realtime hub lock poisoned");
        let entry = state
            .connections
            .get_mut(&connection_id)
            .ok_or(ChannelError::Disconnected)?;
        let channel = authorize_channel_inner(&entry.user, channel)?;
        if entry.subscriptions.len() >= max_subscriptions && !entry.subscriptions.contains(&channel)
        {
            return Err(ChannelError::TooManySubscriptions);
        }
        entry.subscriptions.insert(channel.clone());
        Ok(channel)
    }

    fn unsubscribe(&self, connection_id: u64, channel: &str) -> Result<String, ChannelError> {
        let mut state = self.inner.lock().expect("realtime hub lock poisoned");
        let entry = state
            .connections
            .get_mut(&connection_id)
            .ok_or(ChannelError::Disconnected)?;
        let channel = authorize_channel_inner(&entry.user, channel)?;
        entry.subscriptions.remove(&channel);
        Ok(channel)
    }

    pub(crate) fn dispatch(&self, event: BusEvent) -> usize {
        let mut state = self.inner.lock().expect("realtime hub lock poisoned");
        let mut delivered = 0;
        let mut disconnect = Vec::new();

        for (connection_id, entry) in &state.connections {
            if !entry.subscriptions.contains(&event.channel) {
                continue;
            }
            match entry.outbound.try_send(ServerFrame::Event {
                event_id: event.event_id.clone(),
                channel: event.channel.clone(),
                event: event.event.clone(),
                sequence: event.sequence,
            }) {
                Ok(()) => delivered += 1,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    self.dropped_events.fetch_add(1, Ordering::Relaxed);
                    self.backpressure_disconnects
                        .fetch_add(1, Ordering::Relaxed);
                    let _ = entry.disconnect.send(true);
                    disconnect.push(*connection_id);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => disconnect.push(*connection_id),
            }
        }

        for connection_id in disconnect {
            state.connections.remove(&connection_id);
        }
        delivered
    }

    pub(crate) fn subscriber_count(&self, channel: &str) -> usize {
        self.inner
            .lock()
            .expect("realtime hub lock poisoned")
            .connections
            .values()
            .filter(|entry| entry.subscriptions.contains(channel))
            .count()
    }

    pub(crate) fn active_connections(&self) -> usize {
        self.inner
            .lock()
            .expect("realtime hub lock poisoned")
            .connections
            .len()
    }

    pub(crate) fn channel_snapshot(&self) -> Vec<(String, usize)> {
        let state = self.inner.lock().expect("realtime hub lock poisoned");
        let mut channels = HashMap::<String, usize>::new();
        for entry in state.connections.values() {
            for channel in &entry.subscriptions {
                *channels.entry(channel.clone()).or_default() += 1;
            }
        }
        let mut channels = channels.into_iter().collect::<Vec<_>>();
        channels.sort_by(|left, right| left.0.cmp(&right.0));
        channels
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientFrame {
    Subscribe { channel: String },
    Unsubscribe { channel: String },
    Ping { nonce: Option<String> },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerFrame {
    Ready {
        connection_id: u64,
        user_id: String,
        transport: &'static str,
        subscriptions: Vec<String>,
    },
    Subscribed {
        channel: String,
    },
    Unsubscribed {
        channel: String,
    },
    Pong {
        nonce: Option<String>,
    },
    Event {
        event_id: String,
        channel: String,
        event: String,
        sequence: u64,
    },
    Error {
        code: &'static str,
        message: &'static str,
    },
}

pub(crate) async fn upgrade(
    State(state): State<AppState>,
    websocket: WebSocketUpgrade,
    headers: HeaderMap,
) -> Response {
    let (token, claims, source) = match authenticate_upgrade(&state, &headers).await {
        Ok(authenticated) => authenticated,
        Err(rejection) => return session_failure(rejection),
    };
    if !upgrade_origin_allowed(&headers, source) {
        return auth_failure(StatusCode::FORBIDDEN, "Forbidden origin");
    }
    websocket
        .max_message_size(MAX_INBOUND_MESSAGE_BYTES)
        .max_frame_size(MAX_INBOUND_MESSAGE_BYTES)
        .on_upgrade(move |socket| connection_loop(socket, state, token, claims))
        .into_response()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuthSource {
    Authorization,
    Cookie,
}

async fn authenticate_upgrade(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(String, platform_auth::Claims, AuthSource), platform_auth::SessionRejection> {
    let text = |name| {
        headers
            .get(name)
            .and_then(|value: &axum::http::HeaderValue| value.to_str().ok())
    };
    let (token, source) = match text(AUTHORIZATION) {
        Some(authorization) => (
            platform_auth::extract_bearer_token(authorization),
            AuthSource::Authorization,
        ),
        None => (
            platform_auth::request_token(None, text(COOKIE)),
            AuthSource::Cookie,
        ),
    };
    let token = token.ok_or(platform_auth::SessionRejection::Unauthenticated)?;
    let config = platform_auth::AuthConfig::from_env();
    let accepted = platform_auth::authenticate_session(
        &config,
        state,
        token,
        platform_auth::SessionRequirement::default(),
    )
    .await?;
    platform_auth::require_role(&accepted.user(), platform_auth::UserRole::Player)
        .map_err(|_| platform_auth::SessionRejection::Unauthenticated)?;
    Ok((token.to_string(), accepted.claims, source))
}

/// Whether an open connection may stay. A failed lookup ends it as well: the
/// client reconnects once sessions can be checked again. The token may expire
/// meanwhile; what counts is the session it belongs to.
async fn session_still_live(state: &AppState, token: &str, claims: &platform_auth::Claims) -> bool {
    if claims.sid.is_none() {
        return state.accepts_sessionless_tokens();
    }
    matches!(
        state.live_session(token, claims).await,
        Ok(Some(session))
            if session.satisfies(&platform_auth::SessionRequirement::default()).is_ok()
    )
}

fn upgrade_origin_allowed(headers: &HeaderMap, source: AuthSource) -> bool {
    let origin = headers
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().trim_end_matches('/'));
    let Some(origin) = origin else {
        return source == AuthSource::Authorization;
    };
    if origin.eq_ignore_ascii_case("null") {
        return false;
    }

    let explicitly_allowed = std::env::var("REALTIME_ALLOWED_ORIGINS")
        .ok()
        .into_iter()
        .flat_map(|origins| {
            origins
                .split(',')
                .map(str::trim)
                .filter(|allowed| !allowed.is_empty())
                .map(|allowed| allowed.trim_end_matches('/').to_string())
                .collect::<Vec<_>>()
        })
        .any(|allowed| allowed.eq_ignore_ascii_case(origin));
    if explicitly_allowed {
        return true;
    }

    let Ok(uri) = origin.parse::<Uri>() else {
        return false;
    };
    let origin_host = uri.authority().map(|authority| authority.as_str());
    let request_host = headers.get(HOST).and_then(|value| value.to_str().ok());
    matches!(uri.scheme_str(), Some("http" | "https")) && origin_host == request_host
}

async fn connection_loop(
    socket: WebSocket,
    state: AppState,
    token: String,
    claims: platform_auth::Claims,
) {
    let runtime = state.runtime.clone();
    let user = platform_auth::AuthUser::from(&claims);
    let mut handle = runtime
        .inner
        .hub
        .register(user.clone(), runtime.queue_capacity());
    let connection_id = handle.id;
    let (mut sink, mut stream) = socket.split();
    if send_server_frame(
        &mut sink,
        ServerFrame::Ready {
            connection_id,
            user_id: user.user_id,
            transport: runtime.transport_name(),
            subscriptions: handle.initial_subscriptions,
        },
    )
    .await
    .is_err()
    {
        runtime.inner.hub.remove(connection_id);
        return;
    }

    let mut protocol_errors = 0_u8;
    let mut last_activity = tokio::time::Instant::now();
    let heartbeat_period = runtime
        .inner
        .heartbeat_interval
        .min(runtime.inner.idle_timeout);
    let mut heartbeat = tokio::time::interval(heartbeat_period);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if idle_expired(last_activity, tokio::time::Instant::now(), runtime.inner.idle_timeout) {
                    let _ = sink.send(Message::Close(Some(CloseFrame {
                        code: close_code::AWAY,
                        reason: Cow::Borrowed("idle timeout"),
                    }))).await;
                    break;
                }
                if !session_still_live(&state, &token, &claims).await {
                    let _ = sink.send(Message::Close(Some(CloseFrame {
                        code: close_code::POLICY,
                        reason: Cow::Borrowed("session ended"),
                    }))).await;
                    break;
                }
                if sink.send(Message::Ping(Vec::new())).await.is_err() { break; }
            }
            outbound = handle.outbound.recv() => {
                let Some(frame) = outbound else { break; };
                if send_server_frame(&mut sink, frame).await.is_err() { break; }
            }
            changed = handle.disconnect.changed() => {
                if changed.is_err() || *handle.disconnect.borrow() {
                    let _ = sink.send(Message::Close(Some(CloseFrame {
                        code: close_code::AGAIN,
                        reason: Cow::Borrowed("outbound backpressure"),
                    }))).await;
                    break;
                }
            }
            incoming = stream.next() => {
                let Some(incoming) = incoming else { break; };
                let Ok(message) = incoming else { break; };
                last_activity = tokio::time::Instant::now();
                match message {
                    Message::Text(text) => {
                        match serde_json::from_str::<ClientFrame>(&text) {
                            Ok(ClientFrame::Subscribe { channel }) => {
                                match runtime.inner.hub.subscribe(connection_id, &channel, runtime.max_subscriptions()) {
                                    Ok(channel) => {
                                        if send_server_frame(&mut sink, ServerFrame::Subscribed { channel }).await.is_err() { break; }
                                    }
                                    Err(error) => {
                                        if send_protocol_error(&mut sink, error.code()).await.is_err() { break; }
                                    }
                                }
                            }
                            Ok(ClientFrame::Unsubscribe { channel }) => {
                                match runtime.inner.hub.unsubscribe(connection_id, &channel) {
                                    Ok(channel) => {
                                        if send_server_frame(&mut sink, ServerFrame::Unsubscribed { channel }).await.is_err() { break; }
                                    }
                                    Err(error) => {
                                        if send_protocol_error(&mut sink, error.code()).await.is_err() { break; }
                                    }
                                }
                            }
                            Ok(ClientFrame::Ping { nonce }) => {
                                if send_server_frame(&mut sink, ServerFrame::Pong { nonce }).await.is_err() { break; }
                            }
                            Err(_) => {
                                protocol_errors = protocol_errors.saturating_add(1);
                                if send_protocol_error(&mut sink, "malformed_frame").await.is_err() { break; }
                                if protocol_errors >= MAX_PROTOCOL_ERRORS {
                                    let _ = sink.send(Message::Close(Some(CloseFrame {
                                        code: close_code::POLICY,
                                        reason: Cow::Borrowed("too many malformed frames"),
                                    }))).await;
                                    break;
                                }
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        if sink.send(Message::Pong(payload)).await.is_err() { break; }
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Binary(_) => {
                        protocol_errors = protocol_errors.saturating_add(1);
                        if send_protocol_error(&mut sink, "binary_not_supported").await.is_err() { break; }
                        if protocol_errors >= MAX_PROTOCOL_ERRORS {
                            let _ = sink.send(Message::Close(Some(CloseFrame {
                                code: close_code::POLICY,
                                reason: Cow::Borrowed("too many malformed frames"),
                            }))).await;
                            break;
                        }
                    }
                }
            }
        }
    }
    runtime.inner.hub.remove(connection_id);
}

fn idle_expired(
    last_activity: tokio::time::Instant,
    now: tokio::time::Instant,
    idle_timeout: Duration,
) -> bool {
    now.saturating_duration_since(last_activity) >= idle_timeout
}

async fn send_server_frame<S>(sink: &mut S, frame: ServerFrame) -> Result<(), ()>
where
    S: futures_util::Sink<Message> + Unpin,
{
    let text = serde_json::to_string(&frame).map_err(|_| ())?;
    sink.send(Message::Text(text)).await.map_err(|_| ())
}

async fn send_protocol_error<S>(sink: &mut S, code: &'static str) -> Result<(), ()>
where
    S: futures_util::Sink<Message> + Unpin,
{
    send_server_frame(
        sink,
        ServerFrame::Error {
            code,
            message: "WebSocket frame rejected",
        },
    )
    .await
}

#[cfg(test)]
pub(crate) mod test_support {
    pub(crate) fn player(user_id: &str) -> platform_auth::AuthUser {
        platform_auth::AuthUser {
            user_id: user_id.to_string(),
            username: user_id.to_string(),
            email: None,
            role: "player".to_string(),
            universe_id: Some(7),
            token_purpose: platform_auth::TOKEN_PURPOSE_ACCESS.to_string(),
            scopes: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::player;
    use super::*;

    #[tokio::test]
    async fn bounded_queue_disconnects_slow_consumers() {
        let hub = ConnectionHub::default();
        let handle = hub.register(player("slow"), 1);
        assert_eq!(hub.active_connections(), 1);
        assert_eq!(
            hub.dispatch(BusEvent {
                event_id: "event-1".into(),
                channel: "global".into(),
                event: "one".into(),
                sequence: 1,
            }),
            1
        );
        assert_eq!(
            hub.dispatch(BusEvent {
                event_id: "event-2".into(),
                channel: "global".into(),
                event: "two".into(),
                sequence: 2,
            }),
            0
        );
        assert_eq!(hub.active_connections(), 0);
        assert_eq!(hub.dropped_events.load(Ordering::Relaxed), 1);
        assert!(*handle.disconnect.borrow());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_open_connection_ends_with_its_session() {
        let db = platform_testkit::TestDatabase::create().await;
        let client = db.client().await;
        let user: i32 = client
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ('Socket', 'socket@example.test', '!test!', 1) RETURNING id",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        let database = db.database();
        let issue = database
            .create_auth_session(platform_db::AuthSessionCreateInput {
                account_id: user.to_string(),
                session_id: "s".repeat(43),
                family_id: "f".repeat(43),
                refresh_token_digest: vec![1; 32],
                refresh_expiry_seconds: 86_400,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![2; 32],
            })
            .await
            .unwrap();
        let config = platform_auth::AuthConfig::default();
        let token = platform_auth::generate_session_token_with_email(
            &config,
            &issue.principal.user_id,
            "Socket",
            None,
            "player",
            Some(issue.principal.universe_id),
            &issue.session_id,
            issue.principal.auth_epoch,
        )
        .unwrap();
        let claims = platform_auth::validate_token(&config, &token).unwrap();
        let state = AppState::with_dependencies(
            crate::bridge::RealtimeRuntime::local(),
            Some(database),
            true,
        );
        assert!(session_still_live(&state, &token, &claims).await);
        client
            .execute("UPDATE users SET is_banned = TRUE WHERE id = $1", &[&user])
            .await
            .unwrap();
        assert!(!session_still_live(&state, &token, &claims).await);
        let offline = AppState::default();
        assert!(!session_still_live(&offline, &token, &claims).await);
    }

    #[test]
    fn heartbeat_idle_policy_expires_only_at_timeout() {
        let start = tokio::time::Instant::now();
        let timeout = Duration::from_secs(90);
        assert!(!idle_expired(
            start,
            start + Duration::from_secs(89),
            timeout
        ));
        assert!(idle_expired(start, start + timeout, timeout));
    }
}
