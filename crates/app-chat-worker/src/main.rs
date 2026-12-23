//! Chat clean-up worker: ended mutes and the journal of live events.
//!
//! Environment:
//! - `DATABASE_URL` (required), and `SHARD_DATABASES` with `DIRECTORY_DATABASE_URL`
//!   for further shards. Each is cleaned on its own, so one that is stopped holds
//!   up no other.
//! - `CHAT_CLEANUP_INTERVAL_SECS`: time between cycles (default 300). The journal
//!   keeps its rows for ten minutes and up to two intervals more.
//! - `CHAT_CLEANUP_RUN_ONCE`: `true` runs one cycle and exits, with a failure code
//!   if it failed
//! - `REALTIME_GATEWAY_URL`: where the result of a cycle is announced

use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use app_chat_worker::run_cleanup_cycle;
use platform_db::{Shard, ShardRouter};
use platform_observability::work::{beat, run};
use tokio::sync::watch;

const SERVICE_NAME: &str = "app-chat-worker";
const LOOP: &str = "chat_cleanup";

#[tokio::main]
async fn main() -> ExitCode {
    platform_observability::init(SERVICE_NAME);
    let interval_secs = match number("CHAT_CLEANUP_INTERVAL_SECS", 300) {
        Ok(interval_secs) => interval_secs,
        Err(error) => return fail(&error),
    };
    let shards = match ShardRouter::from_environment() {
        Ok(shards) => shards,
        Err(error) => return fail(&error),
    };
    shards.announce(SERVICE_NAME);
    let run_once = text("CHAT_CLEANUP_RUN_ONCE").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let realtime_url = text("REALTIME_GATEWAY_URL");
    tracing::info!(
        service = SERVICE_NAME,
        interval_secs,
        run_once,
        "chat cleanup worker started"
    );

    if !run_once {
        if let Err(error) = shards.monitor().start() {
            return fail(&error);
        }
    }
    let worker = Worker { realtime_url };
    if run_once {
        let failures = shards
            .once_per_shard(|shard| {
                let worker = worker.clone();
                async move { worker.cycle(&shard).await }
            })
            .await;
        for (shard_id, error) in &failures {
            tracing::error!(service = SERVICE_NAME, shard_id, error, "the cycle failed");
        }
        return if failures.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let (stopping, stop) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = stopping.send(true);
    });
    let interval = Duration::from_secs(u64::from(interval_secs));
    // Two missed cycles, and time for one that takes long.
    let stale_after = interval * 2 + Duration::from_secs(600);
    shards
        .run_per_shard(stop, move |shard, mut stop| {
            let worker = worker.clone();
            async move {
                while !*stop.borrow() {
                    beat(LOOP, stale_after);
                    // What went wrong is in the log; the next cycle tries again.
                    let _ = worker.cycle(&shard).await;
                    let _ = tokio::time::timeout(interval, stop.wait_for(|stop| *stop)).await;
                }
            }
        })
        .await;
    tracing::info!(service = SERVICE_NAME, "worker shutdown complete");
    ExitCode::SUCCESS
}

#[derive(Clone)]
struct Worker {
    realtime_url: Option<String>,
}

impl Worker {
    async fn cycle(&self, shard: &Shard) -> Result<(), String> {
        let cycle = run(LOOP, run_cleanup_cycle(shard.database(), now_unix())).await;
        let (event_type, payload) = match &cycle {
            Ok(result) => {
                tracing::info!(
                    service = SERVICE_NAME,
                    expired_mutes_removed = result.expired_mutes_removed,
                    live_events_removed = result.live_events_removed,
                    "cleanup cycle completed"
                );
                (
                    "chat.cleanup.completed",
                    serde_json::json!({
                        "shardId": shard.shard_id(),
                        "expiredMutesRemoved": result.expired_mutes_removed,
                        "liveEventsRemoved": result.live_events_removed
                    }),
                )
            }
            Err(error) => {
                tracing::error!(service = SERVICE_NAME, %error, "cleanup cycle failed");
                (
                    "chat.cleanup.failed",
                    serde_json::json!({"shardId": shard.shard_id()}),
                )
            }
        };
        if let Some(url) = &self.realtime_url {
            let event = platform_events::build_event(event_type, &payload);
            if let Err(error) = platform_events::publish_http(url, "ops.chat", &event).await {
                tracing::warn!(service = SERVICE_NAME, event_type, %error, "failed to publish ops event");
            }
        }
        cycle.map(|_| ()).map_err(|error| error.to_string())
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| i64::try_from(now.as_secs()).unwrap_or(i64::MAX))
}

fn fail(error: &str) -> ExitCode {
    tracing::error!(service = SERVICE_NAME, error, "cannot start");
    ExitCode::FAILURE
}

fn text(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn number(name: &str, default: u32) -> Result<u32, String> {
    let Some(value) = text(name) else {
        return Ok(default);
    };
    value
        .parse()
        .ok()
        .filter(|number| (1..=i32::MAX as u32).contains(number))
        .ok_or_else(|| format!("{name} must be a positive number"))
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
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}
