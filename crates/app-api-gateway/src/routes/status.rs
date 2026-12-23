//! What does not work, for everybody (ACT-026).
//!
//! Incidents are kept in the first database only, where the admin site writes
//! them, so all players read the same ones, whichever shard they are on.
//! `shard_route.rs` gives this route that database, also to somebody without a
//! session. Severity, parts, numbers and who wrote it stay with the staff.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::routing::get;
use axum::{Extension, Router};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::messages::{Db, Handled};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{service_unavailable, success, Rejection};

pub(crate) const PATH: &str = "/api/status";

/// Every open page of the game asks.
const KEPT_FOR: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(3);

pub const POLICIES: &[RouteAuthorization] = &[rule!("GET", "/api/status", ActorPolicy::Public)];

/// The last answer of this gateway, and when it was read.
type Kept = Arc<Mutex<Option<(Instant, Value)>>>;

pub fn router() -> Router {
    Router::new()
        .route("/api/status", get(status_handler))
        .layer(Extension(Kept::default()))
}

fn unavailable() -> Rejection {
    service_unavailable("The status is unavailable").into()
}

async fn status_handler(Extension(db): Db, Extension(kept): Extension<Kept>) -> Handled {
    // Held while reading, so that many requests at once are one question.
    let mut kept = kept.lock().await;
    if let Some((read_at, answer)) = kept.as_ref() {
        if read_at.elapsed() < KEPT_FOR {
            return Ok(success(answer.clone()));
        }
    }
    let database = db.ok_or_else(unavailable)?;
    let incidents = tokio::time::timeout(TIMEOUT, database.public_incidents())
        .await
        .map_err(|_| {
            tracing::error!("incidents: the database does not answer");
            unavailable()
        })?
        .map_err(|error| {
            tracing::error!(%error, "incidents database error");
            unavailable()
        })?;
    let answer = json!({
        "incidents": incidents.iter().map(|incident| json!({
            "title": incident.title,
            "text": incident.text,
            "state": incident.state,
            "startedAtUnix": incident.started_at_unix,
            "endedAtUnix": incident.ended_at_unix,
        })).collect::<Vec<_>>(),
    });
    *kept = Some((Instant::now(), answer.clone()));
    Ok(success(answer))
}
