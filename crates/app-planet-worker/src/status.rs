//! Health and figures of the worker, for Compose and Prometheus.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use crate::{unix_now, PlanetWorker, RENDERER_VERSION};

/// Longer than one picture may take, including all its keeping of claims.
const STALE_SECONDS: i64 = 330;

pub fn status_router(worker: Arc<PlanetWorker>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/ready", get(ready))
        .route("/metrics", get(metrics))
        .with_state(worker)
}

/// Ready while the queue could be read lately.
async fn ready(State(worker): State<Arc<PlanetWorker>>) -> StatusCode {
    if unix_now() - worker.last_success.load(Ordering::Relaxed) < STALE_SECONDS
        && worker.database.ping().await.is_ok()
    {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn metrics(State(worker): State<Arc<PlanetWorker>>) -> Response {
    let stats = match worker.database.planet_picture_stats(RENDERER_VERSION).await {
        Ok(stats) => stats,
        Err(error) => {
            tracing::error!(%error, "picture figures are unavailable");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let figures = [
        (
            "waiting",
            "gauge",
            "Pictures waiting to be drawn",
            stats.waiting,
        ),
        (
            "failing",
            "gauge",
            "Waiting pictures that failed three times or more",
            stats.failing,
        ),
        (
            "other_versions",
            "gauge",
            "Pictures waiting for another renderer version",
            stats.other_versions,
        ),
        (
            "oldest_waiting_seconds",
            "gauge",
            "Time since the oldest open order",
            stats.oldest_waiting_seconds,
        ),
        ("stored", "gauge", "Pictures stored", stats.stored),
        (
            "stored_bytes",
            "gauge",
            "Size of the stored pictures",
            stats.stored_bytes,
        ),
        (
            "drawn_total",
            "counter",
            "Pictures this worker drew",
            worker.drawn.load(Ordering::Relaxed),
        ),
        (
            "failed_total",
            "counter",
            "Drawings that failed in this worker",
            worker.failed.load(Ordering::Relaxed),
        ),
        (
            "last_draw_milliseconds",
            "gauge",
            "Time the last picture took",
            worker.last_draw_millis.load(Ordering::Relaxed),
        ),
    ];
    let body = figures
        .into_iter()
        .map(|(name, kind, help, value)| {
            let name = format!("universus_planet_images_{name}");
            format!("# HELP {name} {help}\n# TYPE {name} {kind}\n{name} {value}\n")
        })
        .collect::<String>();
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], body).into_response()
}
