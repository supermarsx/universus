//! What a running service tells about itself: logs, figures for Prometheus, and
//! whether it can do its work.
//!
//! A service calls [`init`] first, describes its dependencies with a [`Monitor`],
//! and puts [`http::observe`] around its router. Whatever runs on its own goes
//! through [`work::run`] and [`work::beat`].

pub mod http;
mod listen;
mod logs;
pub mod metrics;
mod monitor;
mod redact;
pub mod rest;
mod stop;
pub mod work;

pub use listen::{listen_address, listen_address_from};
pub use logs::init;
pub use metrics::Figure;
pub use monitor::{Monitor, Readiness};
pub use stop::{
    asked_to_stop, finish_within, is_stopping, last_answers, stopping, until_stopped, IN_HAND,
};

use platform_consensus::LeaseCoordinator;

/// Writes the leases of a coordinator to the logs, for whoever debugs them.
pub async fn emit_consensus_snapshot(
    _service_name: &str,
    coordinator: &LeaseCoordinator,
    event_limit: usize,
) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    let metrics = coordinator.metrics_snapshot().await;
    tracing::debug!(
        acquired = metrics.acquired,
        acquire_failed = metrics.acquire_failed,
        renewed = metrics.renewed,
        released = metrics.released,
        release_rejected = metrics.release_rejected,
        expired = metrics.expired,
        "consensus lease metrics snapshot"
    );
    for event in coordinator.recent_events(event_limit).await {
        tracing::debug!(
            kind = ?event.kind,
            resource = %event.resource,
            owner = %event.owner,
            observed_at = ?event.observed_at,
            "consensus lease event"
        );
    }
}
