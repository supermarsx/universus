//! The WebSocket at `/ws`: who may open it, how long it stays open, and the
//! frames of the client.
//!
//! A socket listens. Whatever changes something goes over HTTP, chat lines
//! included, where the checks for changes are.

use std::borrow::Cow;
use std::time::Duration;

use axum::extract::ws::{close_code, CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{
    header::{AUTHORIZATION, COOKIE, HOST, ORIGIN},
    HeaderMap, StatusCode, Uri,
};
use axum::response::{IntoResponse, Response};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use platform_auth::SessionLookup;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::channels::{may_listen, Channel, ChannelError};
use crate::hub::CloseCause;
use crate::state::AppState;
use crate::{auth_failure, require_conditions, session_failure};

const MAX_INBOUND_MESSAGE_BYTES: usize = 16 * 1024;
const MAX_PROTOCOL_ERRORS: u8 = 3;
/// Frames of a client within [`FRAME_WINDOW`]. The page sends one in 25 seconds.
const MAX_FRAMES_PER_WINDOW: u32 = 60;
const FRAME_WINDOW: Duration = Duration::from_secs(10);
/// How long one frame may take to leave. A window that takes nothing for longer
/// is gone or too slow.
const WRITE_LIMIT: Duration = Duration::from_secs(5);
const CHECK_LIMIT: Duration = Duration::from_secs(5);
/// Over how long the checks of a whole universe are spread.
const SPREAD_MILLIS: u64 = 4_000;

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
    let (token, user, claims, source) = match authenticate_upgrade(&state, &headers).await {
        Ok(authenticated) => authenticated,
        Err(refusal) => return refusal,
    };
    let shard = match state.shard_of(user.universe_id).await {
        Ok(shard) if state.journal_is_live(shard.as_deref()) => shard,
        _ => {
            return auth_failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "Live updates are unavailable",
            )
        }
    };
    let shard_id = shard.map_or_else(String::new, |shard| shard.shard_id().to_string());
    if !upgrade_origin_allowed(&headers, source) {
        return auth_failure(StatusCode::FORBIDDEN, "Forbidden origin");
    }
    if let Err(denial) = play_deadline(&state, &shard_id, &user).await {
        return if denial == Some(OUTSIDE_HOURS) {
            auth_failure(StatusCode::FORBIDDEN, "Outside universe play hours")
        } else {
            auth_failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "Live updates are unavailable",
            )
        };
    }
    websocket
        .max_message_size(MAX_INBOUND_MESSAGE_BYTES)
        .max_frame_size(MAX_INBOUND_MESSAGE_BYTES)
        .on_upgrade(move |socket| connection_loop(socket, state, shard_id, token, user, claims))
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
) -> Result<
    (
        String,
        platform_auth::AuthUser,
        platform_auth::Claims,
        AuthSource,
    ),
    Response,
> {
    let unauthenticated = || session_failure(platform_auth::SessionRejection::Unauthenticated);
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
    let token = token.ok_or_else(unauthenticated)?;
    let config = platform_auth::AuthConfig::from_env();
    let accepted = platform_auth::authenticate_session(
        &config,
        state,
        token,
        platform_auth::SessionRequirement::default(),
    )
    .await
    .map_err(session_failure)?;
    require_conditions(accepted.session.as_ref()).map_err(|refusal| refusal.answer)?;
    let user = accepted.user();
    platform_auth::require_role(&user, platform_auth::UserRole::Player)
        .map_err(|_| unauthenticated())?;
    Ok((token.to_string(), user, accepted.claims, source))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Live,
    Ended,
    /// The sessions cannot be asked.
    Unknown,
}

/// Whether an open connection may stay as it is. The token may expire meanwhile;
/// what counts is the session it belongs to, and that it still has the role the
/// connection was opened with.
async fn standing(
    state: &AppState,
    token: &str,
    claims: &platform_auth::Claims,
    role: &str,
) -> Standing {
    if claims.sid.is_none() {
        return if state.accepts_sessionless_tokens() {
            Standing::Live
        } else {
            Standing::Ended
        };
    }
    match tokio::time::timeout(CHECK_LIMIT, state.live_session(token, claims)).await {
        Ok(Ok(Some(session)))
            if session.role == role
                && session
                    .satisfies(&platform_auth::SessionRequirement::default())
                    .is_ok() =>
        {
            match session.missing_condition() {
                Ok(None) => Standing::Live,
                Ok(Some(_)) => Standing::Ended,
                Err(error) => {
                    tracing::error!(%error, "invalid terms settings");
                    Standing::Unknown
                }
            }
        }
        Ok(Ok(_)) => Standing::Ended,
        Ok(Err(error)) => {
            tracing::error!(%error, "session check of an open connection failed");
            Standing::Unknown
        }
        Err(_) => {
            tracing::error!("session check of an open connection timed out");
            Standing::Unknown
        }
    }
}

/// When to look again because the session, or the time to verify the address,
/// runs out by itself.
async fn session_end(state: &AppState, claims: &platform_auth::Claims) -> Option<Instant> {
    let session_id = claims.sid.as_deref()?;
    let shard = state.shard_of(claims.universe_id).await.ok()??;
    let database = shard.database();
    let left =
        tokio::time::timeout(CHECK_LIMIT, database.auth_session_seconds_left(session_id)).await;
    match left {
        Ok(Ok(seconds)) => Some(Instant::now() + Duration::from_secs(seconds.unwrap_or(0) + 1)),
        // The regular check finds out.
        _ => None,
    }
}

async fn reached(moment: Option<Instant>) {
    match moment {
        Some(moment) => tokio::time::sleep_until(moment).await,
        None => std::future::pending().await,
    }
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

type CloseReason = (u16, &'static str);
/// The window checks its session and signs out if that is over.
const SESSION_ENDED: CloseReason = (close_code::POLICY, "session ended");
/// The others make the window connect again.
const OUTSIDE_HOURS: CloseReason = (close_code::AGAIN, "outside universe play hours");
const SESSION_UNKNOWN: CloseReason = (close_code::AGAIN, "session cannot be checked");
const TOO_SLOW: CloseReason = (close_code::AGAIN, "outbound backpressure");
const EVENTS_UNAVAILABLE: CloseReason = (close_code::AGAIN, "live updates unavailable");
const TOO_MANY_CONNECTIONS: CloseReason = (close_code::AGAIN, "too many connections");
const IDLE: CloseReason = (close_code::AWAY, "idle timeout");
const TOO_MANY_FRAMES: CloseReason = (close_code::POLICY, "too many frames");
const MALFORMED: CloseReason = (close_code::POLICY, "too many malformed frames");

/// Why a connection ends: with a reason for the client, or because it is gone.
type Ending = Option<CloseReason>;

async fn play_deadline(
    state: &AppState,
    shard_id: &str,
    user: &platform_auth::AuthUser,
) -> Result<Option<Instant>, Ending> {
    if user.role != "player" || state.shards.is_none() {
        return Ok(None);
    }
    let universe = user.universe_id.ok_or(Some(EVENTS_UNAVAILABLE))?;
    let journal = state
        .journals
        .get(shard_id)
        .ok_or(Some(EVENTS_UNAVAILABLE))?;
    let shard = state
        .shards
        .as_ref()
        .and_then(|shards| shards.shards().iter().find(|s| s.shard_id() == shard_id))
        .ok_or(Some(EVENTS_UNAVAILABLE))?;
    match tokio::time::timeout(
        CHECK_LIMIT,
        journal.player_deadline(shard.database(), universe),
    )
    .await
    {
        Ok(Ok(Some(until))) => Ok(Some(until)),
        Ok(Ok(None)) => Err(Some(OUTSIDE_HOURS)),
        _ => Err(Some(EVENTS_UNAVAILABLE)),
    }
}

struct Outgoing(SplitSink<WebSocket, Message>);

impl Outgoing {
    async fn send(&mut self, message: Message) -> Result<(), Ending> {
        match tokio::time::timeout(WRITE_LIMIT, self.0.send(message)).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(None),
        }
    }

    async fn frame(&mut self, frame: &ServerFrame) -> Result<(), Ending> {
        let text = serde_json::to_string(frame).map_err(|_| None)?;
        self.send(Message::Text(text)).await
    }

    async fn error(&mut self, code: &'static str) -> Result<(), Ending> {
        self.frame(&ServerFrame::Error {
            code,
            message: "WebSocket frame rejected",
        })
        .await
    }
}

async fn connection_loop(
    socket: WebSocket,
    state: AppState,
    shard_id: String,
    token: String,
    user: platform_auth::AuthUser,
    claims: platform_auth::Claims,
) {
    let (sink, stream) = socket.split();
    let mut outgoing = Outgoing(sink);
    let hub = &state.runtime.inner.hub;
    let ending = match hub.register(&user, &shard_id, state.runtime.queue_capacity()) {
        Some(mut handle) => {
            let connection = Connection {
                state: &state,
                shard_id: &shard_id,
                token: &token,
                user: &user,
                claims: &claims,
                id: handle.id,
            };
            let ending = connection.run(&mut outgoing, stream, &mut handle).await;
            hub.remove(handle.id);
            ending.err().flatten()
        }
        None => Some(TOO_MANY_CONNECTIONS),
    };
    if let Some((code, reason)) = ending {
        let _ = outgoing
            .send(Message::Close(Some(CloseFrame {
                code,
                reason: Cow::Borrowed(reason),
            })))
            .await;
    }
}

struct Connection<'a> {
    state: &'a AppState,
    shard_id: &'a str,
    token: &'a str,
    user: &'a platform_auth::AuthUser,
    claims: &'a platform_auth::Claims,
    id: u64,
}

impl Connection<'_> {
    /// Ends with an error in every case: the reason why.
    async fn run(
        &self,
        outgoing: &mut Outgoing,
        mut stream: futures_util::stream::SplitStream<WebSocket>,
        handle: &mut crate::hub::ConnectionHandle,
    ) -> Result<std::convert::Infallible, Ending> {
        let runtime = &self.state.runtime;
        // What ended the session after the first check, but before this
        // connection was known, asked nobody to look again.
        self.check().await?;
        let mut play_until = play_deadline(self.state, self.shard_id, self.user).await?;
        outgoing
            .frame(&ServerFrame::Ready {
                connection_id: handle.id,
                user_id: self.user.user_id.clone(),
                transport: runtime.transport_name(),
                subscriptions: std::mem::take(&mut handle.initial_subscriptions),
            })
            .await?;

        let idle_timeout = runtime.inner.idle_timeout;
        let mut heartbeat =
            tokio::time::interval(runtime.inner.heartbeat_interval.min(idle_timeout));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        heartbeat.tick().await;
        let mut ends_at = session_end(self.state, self.claims).await;
        let mut last_activity = Instant::now();
        let mut protocol_errors = 0_u8;
        let mut window = (Instant::now(), 0_u32);
        let (mut checks, mut spread_checks) = (0, 0);
        loop {
            tokio::select! {
                // Whether the connection may go on comes before what it is sent.
                biased;
                changed = handle.control.changed() => {
                    let control = *handle.control.borrow_and_update();
                    match control.close {
                        Some(CloseCause::TooSlow) => return Err(Some(TOO_SLOW)),
                        Some(CloseCause::EventsUnavailable) => {
                            return Err(Some(EVENTS_UNAVAILABLE));
                        }
                        None if changed.is_err() => return Err(None),
                        None => {}
                    }
                    if control.spread_checks != spread_checks {
                        spread_checks = control.spread_checks;
                        // Pause deliveries until a changed weekly policy has
                        // been checked. The heavier session checks stay spread.
                        play_until = play_deadline(self.state,self.shard_id,self.user).await?;
                        let turn = Instant::now()
                            + Duration::from_millis(self.id.wrapping_mul(619) % SPREAD_MILLIS);
                        ends_at = Some(ends_at.map_or(turn, |end| end.min(turn)));
                    }
                    if control.checks != checks {
                        checks = control.checks;
                        self.check().await?;
                        ends_at = session_end(self.state, self.claims).await;
                    }
                }
                () = reached(play_until) => {
                    play_until=play_deadline(self.state,self.shard_id,self.user).await?;
                }
                () = reached(ends_at) => {
                    self.check().await?;
                    // Used meanwhile, so it lasts longer.
                    ends_at = session_end(self.state, self.claims).await;
                }
                _ = heartbeat.tick() => {
                    if idle_expired(last_activity, Instant::now(), idle_timeout) {
                        return Err(Some(IDLE));
                    }
                    self.check().await?;
                    outgoing.send(Message::Ping(Vec::new())).await?;
                }
                frame = handle.outbound.recv() => {
                    let frame = frame.ok_or(None)?;
                    outgoing.send(Message::Text(frame.to_string())).await?;
                }
                incoming = stream.next() => {
                    let message = incoming.and_then(Result::ok).ok_or(None)?;
                    last_activity = Instant::now();
                    if window.0.elapsed() >= FRAME_WINDOW {
                        window = (last_activity, 0);
                    }
                    window.1 += 1;
                    if window.1 > MAX_FRAMES_PER_WINDOW {
                        return Err(Some(TOO_MANY_FRAMES));
                    }
                    if !self.answer(outgoing, message).await? {
                        protocol_errors += 1;
                        if protocol_errors >= MAX_PROTOCOL_ERRORS {
                            return Err(Some(MALFORMED));
                        }
                    }
                }
            }
        }
    }

    async fn check(&self) -> Result<(), Ending> {
        // A universe that has moved is told of by another journal. The window
        // connects again, and loads what it may have missed.
        match self.state.shard_of(self.user.universe_id).await {
            Ok(Some(shard)) if shard.shard_id() != self.shard_id => {
                return Err(Some(EVENTS_UNAVAILABLE));
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "the shard of an open connection is not available");
                return Err(Some(SESSION_UNKNOWN));
            }
        }
        match standing(self.state, self.token, self.claims, &self.user.role).await {
            Standing::Live => Ok(()),
            Standing::Ended => Err(Some(SESSION_ENDED)),
            Standing::Unknown => Err(Some(SESSION_UNKNOWN)),
        }
    }

    /// `false` for a frame that breaks the protocol.
    async fn answer(&self, outgoing: &mut Outgoing, message: Message) -> Result<bool, Ending> {
        let text = match message {
            Message::Text(text) => text,
            Message::Ping(payload) => {
                outgoing.send(Message::Pong(payload)).await?;
                return Ok(true);
            }
            Message::Pong(_) => return Ok(true),
            Message::Close(_) => return Err(None),
            Message::Binary(_) => {
                outgoing.error("binary_not_supported").await?;
                return Ok(false);
            }
        };
        let answer = match serde_json::from_str::<ClientFrame>(&text) {
            Ok(ClientFrame::Subscribe { channel }) => {
                let channel = channel.trim().to_string();
                self.subscribe(&channel)
                    .await
                    .map(|()| ServerFrame::Subscribed { channel })
            }
            Ok(ClientFrame::Unsubscribe { channel }) => {
                let channel = channel.trim().to_string();
                let runtime = &self.state.runtime;
                may_listen(self.user, &channel)
                    .and_then(|_| {
                        runtime.inner.hub.unsubscribe(
                            self.id,
                            &channel,
                            runtime.max_subscriptions(),
                        )
                    })
                    .map(|()| ServerFrame::Unsubscribed { channel })
            }
            Ok(ClientFrame::Ping { nonce }) => Ok(ServerFrame::Pong { nonce }),
            Err(_) => {
                outgoing.error("malformed_frame").await?;
                return Ok(false);
            }
        };
        match answer {
            Ok(frame) => outgoing.frame(&frame).await?,
            Err(error) => outgoing.error(error.code()).await?,
        }
        Ok(true)
    }

    async fn subscribe(&self, name: &str) -> Result<(), ChannelError> {
        let runtime = &self.state.runtime;
        if let Channel::Chat { channel_id, .. } = may_listen(self.user, name)? {
            // Only tells the client now what each delivery decides again.
            let shard = self
                .state
                .shard_of(self.user.universe_id)
                .await
                .ok()
                .flatten()
                .ok_or(ChannelError::Unavailable)?;
            let user_id = self
                .user
                .user_id
                .parse()
                .map_err(|_| ChannelError::Forbidden)?;
            let open = tokio::time::timeout(CHECK_LIMIT, shard.database().chat_channels(user_id))
                .await
                .map_err(|_| ChannelError::Unavailable)?
                .map_err(|error| {
                    tracing::error!(%error, "chat channels cannot be read");
                    ChannelError::Unavailable
                })?;
            if !open.iter().any(|channel| channel.id == channel_id) {
                return Err(ChannelError::Forbidden);
            }
        }
        runtime
            .inner
            .hub
            .subscribe(self.id, name, runtime.max_subscriptions())
    }
}

fn idle_expired(
    last_activity: tokio::time::Instant,
    now: tokio::time::Instant,
    idle_timeout: Duration,
) -> bool {
    now.saturating_duration_since(last_activity) >= idle_timeout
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
    use super::*;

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
            Some(database.into()),
            true,
        );
        let check = |state: AppState| {
            let (token, claims) = (token.clone(), claims.clone());
            async move { standing(&state, &token, &claims, "player").await }
        };
        assert_eq!(check(state.clone()).await, Standing::Live);
        assert_eq!(
            standing(&state, &token, &claims, "superadmin").await,
            Standing::Ended
        );
        client
            .execute("UPDATE users SET is_banned = TRUE WHERE id = $1", &[&user])
            .await
            .unwrap();
        assert_eq!(check(state).await, Standing::Ended);
        let offline = AppState::default();
        assert_eq!(check(offline).await, Standing::Unknown);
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
