//! What the email and the SMS service have in common around the dispatcher.

use std::collections::BTreeMap;
use std::future::IntoFuture;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use platform_auth::{authenticate_request, require_service_scope, AuthConfig, AuthUser};
use platform_db::{
    CommunicationActor, Shard, ShardRouter, COMMUNICATION_SCOPE_DISPATCH,
    COMMUNICATION_SCOPE_GLOBAL,
};
use serde::Serialize;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::dispatcher::ChannelReport;
use crate::{Authority, Carrier, Dispatcher};

const SHARD_ANSWER_TIME: Duration = Duration::from_secs(2);

/// A variable that is set and not empty.
pub fn setting(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn number(name: &str, default: i64, allowed: RangeInclusive<i64>) -> Result<i64, String> {
    setting(name)
        .map_or(Some(default), |value| value.parse().ok())
        .filter(|value| allowed.contains(value))
        .ok_or_else(|| {
            format!(
                "{name} must be a number from {} to {}",
                allowed.start(),
                allowed.end()
            )
        })
}

/// A secret that has a known value in local development only, the same as in
/// the gateway.
pub fn secret(name: &str, local: &str) -> Option<Zeroizing<String>> {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Some(Zeroizing::new(value)),
        _ if platform_auth::development_environment(&platform_auth::runtime_environment()) => {
            Some(Zeroizing::new(local.to_string()))
        }
        _ => None,
    }
}

/// Reads and checks the token file each time it is asked.
pub fn token_authority(token_file: PathBuf, universe_ids: Option<Vec<i64>>) -> Box<Authority> {
    Box::new(move || {
        let auth = AuthConfig::from_env();
        auth.validate_runtime()
            .map_err(|_| "authentication_configuration_invalid")?;
        let token = Zeroizing::new(
            std::fs::read_to_string(&token_file).map_err(|_| "service_token_unreadable")?,
        );
        let authorization = Zeroizing::new(format!("Bearer {}", token.trim()));
        let user =
            authenticate_request(&auth, &authorization).map_err(|_| "service_token_refused")?;
        dispatch_actor(user, universe_ids.as_deref())
    })
}

fn dispatch_actor(
    user: AuthUser,
    universe_ids: Option<&[i64]>,
) -> Result<CommunicationActor, &'static str> {
    require_service_scope(&user, COMMUNICATION_SCOPE_DISPATCH)
        .map_err(|_| "service_token_without_dispatch_scope")?;
    let global = user.universe_id.is_none()
        && user
            .scopes
            .iter()
            .any(|scope| scope == COMMUNICATION_SCOPE_GLOBAL);
    let actor = match user.universe_id {
        Some(universe_id) => {
            CommunicationActor::authenticated_service(user.user_id, universe_id, user.scopes)
        }
        None if global => {
            CommunicationActor::authenticated_global_service(user.user_id, user.scopes)
        }
        None => return Err("service_token_without_global_scope"),
    }
    .map_err(|_| "service_token_refused")?;
    match universe_ids {
        None if !global => return Err("service_token_without_global_scope"),
        None => {}
        Some(ids) => {
            for id in ids {
                actor
                    .require_universe(*id)
                    .map_err(|_| "service_token_for_other_universe")?;
            }
        }
    }
    Ok(actor)
}

/// Ends when the service was told to stop and all messages in hand are sent and
/// recorded, however long a provider takes. Connections on which nobody asks
/// anything do not hold it up.
pub async fn serve_while_sending<E: std::fmt::Display>(
    server: impl IntoFuture<Output = Result<(), E>>,
    mut sending: JoinHandle<()>,
) -> Result<(), String> {
    let server = server.into_future();
    tokio::pin!(server);
    tokio::select! {
        ended = &mut server => {
            ended.map_err(|error| error.to_string())?;
            sending.await.map_err(|error| error.to_string())
        }
        sent = &mut sending => {
            sent.map_err(|error| error.to_string())?;
            tokio::select! {
                biased;
                ended = server => ended.map_err(|error| error.to_string()),
                () = platform_observability::last_answers() => Ok(()),
            }
        }
    }
}

/// One dispatcher for every shard, by shard. Each has a queue, slots and a
/// state of its own.
pub type ShardDispatchers<C> = Arc<BTreeMap<String, Arc<Dispatcher<C>>>>;

/// `make` gets the shard and the name of the process on it.
pub fn dispatchers<C: Carrier>(
    shards: &ShardRouter,
    make: impl Fn(&Shard) -> Arc<Dispatcher<C>>,
) -> ShardDispatchers<C> {
    Arc::new(
        shards
            .shards()
            .iter()
            .map(|shard| (shard.shard_id().to_string(), make(shard)))
            .collect(),
    )
}

/// Sends the messages of every shard until `stop`.
pub async fn run_dispatchers<C: Carrier>(
    shards: &ShardRouter,
    dispatchers: &ShardDispatchers<C>,
    stop: watch::Receiver<bool>,
) {
    let dispatchers = Arc::clone(dispatchers);
    shards
        .run_per_shard(stop, move |shard, stop| {
            let dispatcher = dispatchers.get(shard.shard_id()).cloned();
            async move {
                if let Some(dispatcher) = dispatcher {
                    dispatcher.run(stop).await;
                }
            }
        })
        .await;
}

/// The state of the service for the container's health check and the operator.
/// A channel that is off on purpose is healthy.
#[derive(Serialize)]
pub struct Health {
    status: &'static str,
    service: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unavailable_shards: Vec<String>,
    channel_state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_reason: Option<&'static str>,
    durable_repository: bool,
    seconds_since_database_success: u64,
}

impl Health {
    pub async fn check<C: Carrier>(
        service: &'static str,
        shards: &ShardRouter,
        dispatchers: &ShardDispatchers<C>,
        max_staleness_seconds: u64,
    ) -> Response {
        // Restarting the service would not bring a stopped shard back, and would
        // stop the messages of the others. So one that works is enough.
        let mut unavailable_shards = Vec::new();
        let mut best: Option<(ChannelReport, u64)> = None;
        for shard in shards.shards() {
            let Some(dispatcher) = dispatchers.get(shard.shard_id()) else {
                continue;
            };
            let report = dispatcher.report();
            let seconds = report.last_database_success.elapsed().as_secs();
            let answers = !shard.is_down()
                && tokio::time::timeout(
                    SHARD_ANSWER_TIME,
                    shard.database().communication_repository_ready(),
                )
                .await
                .is_ok_and(|ready| ready.is_ok());
            if !answers || seconds > max_staleness_seconds {
                unavailable_shards.push(shard.shard_id().to_string());
            } else if best.is_none() {
                best = Some((report, seconds));
            }
        }
        let durable_repository = best.is_some();
        let (report, seconds) = best.unwrap_or_else(|| {
            let report = dispatchers
                .values()
                .next()
                .map(|dispatcher| dispatcher.report())
                .unwrap_or(ChannelReport {
                    state: "off",
                    reason: None,
                    last_database_success: std::time::Instant::now(),
                });
            let seconds = report.last_database_success.elapsed().as_secs();
            (report, seconds)
        });
        let ready = durable_repository && report.reason != Some("service_token_invalid");
        (
            if ready {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            },
            Json(Self {
                status: if ready { "ok" } else { "unavailable" },
                service,
                unavailable_shards,
                channel_state: report.state,
                channel_reason: report.reason,
                durable_repository,
                seconds_since_database_success: seconds,
            }),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(universe_id: Option<i64>, scopes: &[&str]) -> AuthUser {
        AuthUser {
            user_id: "service:mailer".into(),
            username: "mailer".into(),
            email: None,
            role: "service".into(),
            universe_id,
            token_purpose: "service".into(),
            scopes: scopes.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn all_universes_need_a_global_token() {
        let dispatch = COMMUNICATION_SCOPE_DISPATCH;
        let global = COMMUNICATION_SCOPE_GLOBAL;
        let refused = |user, ids| dispatch_actor(user, ids).err();
        assert_eq!(refused(user(None, &[dispatch, global]), None), None);
        assert_eq!(refused(user(Some(3), &[dispatch]), Some(&[3])), None);
        assert_eq!(
            refused(user(None, &[dispatch]), Some(&[3])),
            Some("service_token_without_global_scope")
        );
        assert_eq!(
            refused(user(Some(3), &[dispatch]), None),
            Some("service_token_without_global_scope")
        );
        assert_eq!(
            refused(user(Some(3), &[dispatch]), Some(&[3, 4])),
            Some("service_token_for_other_universe")
        );
        assert_eq!(
            refused(user(None, &[global]), None),
            Some("service_token_without_dispatch_scope")
        );
    }
}
