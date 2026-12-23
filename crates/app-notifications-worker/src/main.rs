//! Notifications cleanup worker.
//!
//! Environment:
//! - `DATABASE_URL` (required)
//! - `NOTIFICATION_CLEANUP_INTERVAL_SECS`: time between cycles (default 3600)
//! - `NOTIFICATION_ARCHIVE_RETENTION_DAYS`: days an archived notification is kept (default 30)
//! - `NOTIFICATION_BATCH_SIZE`: rows deleted by one statement (default 1000)
//! - `NOTIFICATION_CLEANUP_RUN_ONCE`: `true` runs one cycle and exits, with a
//!   failure code if it failed
//! - `REALTIME_GATEWAY_URL`: where the result of a cycle is announced

use std::process::ExitCode;
use std::time::Duration;

use app_notifications_worker::run_cleanup_cycle;
use platform_db::Database;
use platform_observability::work::{beat, run};

const SERVICE_NAME: &str = "app-notifications-worker";
const LOOP: &str = "notification_cleanup";

#[tokio::main]
async fn main() -> ExitCode {
    platform_observability::init(SERVICE_NAME);
    let settings = (
        number("NOTIFICATION_CLEANUP_INTERVAL_SECS", 3_600),
        number("NOTIFICATION_ARCHIVE_RETENTION_DAYS", 30),
        number("NOTIFICATION_BATCH_SIZE", 1_000),
    );
    let (interval_secs, archive_days, batch_size) = match settings {
        (Ok(interval), Ok(days), Ok(batch)) => (interval, days, batch),
        (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => return fail(&error),
    };
    let database = match Database::try_from_env() {
        Ok(Some(database)) => database,
        Ok(None) => return fail("DATABASE_URL is not set"),
        Err(error) => return fail(&error),
    };
    let run_once =
        text("NOTIFICATION_CLEANUP_RUN_ONCE").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let realtime_url = text("REALTIME_GATEWAY_URL");
    tracing::info!(
        service = SERVICE_NAME,
        interval_secs,
        archive_days,
        batch_size,
        run_once,
        "notifications cleanup worker started"
    );

    if !run_once {
        if let Err(error) = database.monitor().start() {
            return fail(&error);
        }
    }
    // Two missed cycles, and time for one that takes long.
    let stale_after = Duration::from_secs(u64::from(interval_secs) * 2 + 600);
    let mut stop = std::pin::pin!(shutdown_signal());
    loop {
        beat(LOOP, stale_after);
        let work = run_cleanup_cycle(&database, archive_days as i32, i64::from(batch_size));
        let cycle = run(LOOP, work).await;
        let (event_type, payload) = match &cycle {
            Ok(result) => {
                tracing::info!(
                    service = SERVICE_NAME,
                    expired_removed = result.expired_removed,
                    archived_removed = result.archived_removed,
                    "cleanup cycle completed"
                );
                (
                    "notifications.cleanup.completed",
                    serde_json::json!({
                        "expiredRemoved": result.expired_removed,
                        "archivedRemoved": result.archived_removed,
                        "archiveDays": archive_days
                    }),
                )
            }
            Err(error) => {
                tracing::error!(service = SERVICE_NAME, %error, "cleanup cycle failed");
                ("notifications.cleanup.failed", serde_json::json!({}))
            }
        };
        if let Some(url) = &realtime_url {
            let event = platform_events::build_event(event_type, &payload);
            if let Err(error) =
                platform_events::publish_http(url, "ops.notifications", &event).await
            {
                tracing::warn!(service = SERVICE_NAME, event_type, %error, "failed to publish ops event");
            }
        }
        if run_once {
            return if cycle.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        tokio::select! {
            () = &mut stop => {
                tracing::info!(service = SERVICE_NAME, "worker shutdown complete");
                return ExitCode::SUCCESS;
            }
            () = tokio::time::sleep(Duration::from_secs(u64::from(interval_secs))) => {}
        }
    }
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
