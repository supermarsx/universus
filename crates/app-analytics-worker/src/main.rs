//! Analytics worker. See the library for what it guarantees.
//!
//! Environment:
//! - `DATABASE_URL` (required), and `SHARD_DATABASES` with `DIRECTORY_DATABASE_URL`
//!   for further shards. Each has a queue of its own, `<queue name>.<shard>`, so
//!   the events of a shard that is stopped wait and hold up nobody.
//! - `RABBITMQ_URL`: without it the worker ends, and the API stores events itself
//! - `ANALYTICS_QUEUE_DISABLED`: `true` ends the worker
//! - `ANALYTICS_QUEUE_NAME` (default `analytics_events`)
//! - `ANALYTICS_BATCH_SIZE` (default 100, at most 1000)
//! - `ANALYTICS_BATCH_WAIT_MS` (default 1000)
//! - `REALTIME_GATEWAY_URL`: where failures are announced

use std::env;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use app_analytics_worker::{run_on_shards, ConsumerConfig, WorkerMetrics, SERVICE_NAME};
use platform_db::{analytics_queue_of_shard, ShardRouter, ANALYTICS_QUEUE_NAME};
use tokio::sync::watch;

#[tokio::main]
async fn main() -> ExitCode {
    platform_observability::init(SERVICE_NAME);

    let disabled = text("ANALYTICS_QUEUE_DISABLED").is_some_and(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    });
    let rabbitmq_url = match text("RABBITMQ_URL") {
        Some(url) if !disabled => url,
        _ => {
            tracing::info!(
                service = SERVICE_NAME,
                disabled,
                "no analytics queue configured, nothing to do"
            );
            return ExitCode::SUCCESS;
        }
    };
    let shards = match ShardRouter::from_environment() {
        Ok(shards) => shards,
        Err(error) => return fail(&error),
    };
    shards.announce(SERVICE_NAME);
    let (batch_size, batch_wait_ms) = match (
        number("ANALYTICS_BATCH_SIZE", 100, 1_000),
        number("ANALYTICS_BATCH_WAIT_MS", 1_000, 60_000),
    ) {
        (Ok(size), Ok(wait)) => (size as u16, wait),
        (Err(error), _) | (_, Err(error)) => return fail(&error),
    };
    let config = ConsumerConfig {
        rabbitmq_url,
        queue_name: text("ANALYTICS_QUEUE_NAME")
            .unwrap_or_else(|| ANALYTICS_QUEUE_NAME.to_string()),
        batch_size,
        batch_wait: Duration::from_millis(batch_wait_ms),
        retry_initial: Duration::from_millis(500),
        retry_max: Duration::from_secs(30),
        realtime_url: text("REALTIME_GATEWAY_URL"),
    };

    let monitor = shards.monitor().needs("broker", || async {
        app_analytics_worker::broker_answers()
    });
    if let Err(error) = monitor.start() {
        return fail(&error);
    }
    let (stop_sender, stop) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        tracing::info!(service = SERVICE_NAME, "shutdown signal received");
        let _ = stop_sender.send(true);
        // `run` ends on its own; the sender only has to outlive it.
        std::future::pending::<()>().await;
    });
    let metrics = Arc::new(WorkerMetrics::default());
    let router = shards.clone();
    let counted = metrics.clone();
    shards
        .run_per_shard(stop, move |shard, stop| {
            let (router, metrics) = (router.clone(), counted.clone());
            let config = ConsumerConfig {
                queue_name: analytics_queue_of_shard(
                    &config.queue_name,
                    shard.shard_id(),
                    router.is_first(&shard),
                ),
                ..config.clone()
            };
            async move { run_on_shards(&config, &router, &metrics, stop).await }
        })
        .await;
    tracing::info!(service = SERVICE_NAME, %metrics, "worker shutdown complete");
    ExitCode::SUCCESS
}

fn fail(error: &str) -> ExitCode {
    tracing::error!(service = SERVICE_NAME, error, "cannot start");
    ExitCode::FAILURE
}

fn text(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn number(name: &str, default: u64, max: u64) -> Result<u64, String> {
    let Some(value) = text(name) else {
        return Ok(default);
    };
    value
        .parse()
        .ok()
        .filter(|number| (1..=max).contains(number))
        .ok_or_else(|| format!("{name} must be a number from 1 to {max}"))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::warn!(service = SERVICE_NAME, %error, "cannot listen for shutdown signals");
        std::future::pending::<()>().await;
    }
}
