//! What the email and the SMS service have in common around the dispatcher.

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use platform_auth::{authenticate_request, require_service_scope, AuthConfig, AuthUser};
use platform_db::{
    CommunicationActor, Database, COMMUNICATION_SCOPE_DISPATCH, COMMUNICATION_SCOPE_GLOBAL,
};
use serde::Serialize;
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::{Authority, Carrier, Dispatcher};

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

/// Becomes true when the service is asked to stop.
pub fn shutdown_signal() -> watch::Receiver<bool> {
    let (sender, receiver) = watch::channel(false);
    tokio::spawn(async move {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "the stop signal cannot be received");
            // Without it the process runs until it is killed.
            std::future::pending::<()>().await;
        }
        let _ = sender.send(true);
    });
    receiver
}

/// The state of the service for the container's health check and the operator.
/// A channel that is off on purpose is healthy.
#[derive(Serialize)]
pub struct Health {
    status: &'static str,
    service: &'static str,
    channel_state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_reason: Option<&'static str>,
    durable_repository: bool,
    seconds_since_database_success: u64,
}

impl Health {
    pub async fn check<C: Carrier>(
        service: &'static str,
        database: &Database,
        dispatcher: &Arc<Dispatcher<C>>,
        max_staleness_seconds: u64,
    ) -> Response {
        let durable_repository = database.communication_repository_ready().await.is_ok();
        let report = dispatcher.report();
        let seconds = report.last_database_success.elapsed().as_secs();
        let ready = durable_repository
            && seconds <= max_staleness_seconds
            && report.reason != Some("service_token_invalid");
        (
            if ready {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            },
            Json(Self {
                status: if ready { "ok" } else { "unavailable" },
                service,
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
