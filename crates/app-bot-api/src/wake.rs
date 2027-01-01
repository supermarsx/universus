//! Service-only idle wait. No turn, SQL connection or turn permit is held
//! while sleeping. A listener is shared by all workers for each shard.
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use platform_db::{Database, ShardRouter};
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

pub(super) const WAIT: &str = "x-universus-bot-wait";

#[derive(Default)]
pub(super) struct Wake {
    watchers: OnceLock<Vec<watch::Receiver<bool>>>,
    cleaned: Mutex<Option<Instant>>,
}

impl Wake {
    pub(super) fn take_cleanup(&self) -> bool {
        let mut last = self.cleaned.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|then| then.elapsed() < Duration::from_secs(60)) {
            return false;
        }
        *last = Some(Instant::now());
        true
    }

    pub(super) async fn wait(&self, shards: &ShardRouter) -> Response {
        static SLOTS: Semaphore = Semaphore::const_new(8);
        let Ok(_slot) = SLOTS.try_acquire() else {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        };
        let listeners = self.watchers.get_or_init(|| {
            shards
                .shards()
                .iter()
                .map(|shard| shard.database().watch_bots())
                .collect()
        });
        let mut pending = JoinSet::new();
        for (shard, events) in shards.shards().iter().zip(listeners) {
            pending.spawn(wait_on(shard.database().clone(), events.clone()));
        }
        let mut stop = platform_observability::stopping();
        let waiting = async {
            while let Some(answer) = pending.join_next().await {
                if matches!(answer, Ok(Ok(()))) {
                    return StatusCode::OK;
                }
            }
            StatusCode::SERVICE_UNAVAILABLE
        };
        let status = tokio::select! {
            _ = stop.wait_for(|done| *done) => StatusCode::NO_CONTENT,
            answer = timeout(Duration::from_secs(15), waiting) => {
                answer.unwrap_or(StatusCode::NO_CONTENT)
            }
        };
        status.into_response()
    }
}

async fn wait_on(db: Database, mut events: watch::Receiver<bool>) -> Result<(), String> {
    loop {
        // Consume before reading so a commit racing with the query prompts
        // another read. LISTEN reconnections also send a fresh generation.
        let _ = events.borrow_and_update();
        let delay = db.bot_deadline().await?.unwrap_or(Duration::from_secs(16));
        if delay.is_zero() {
            return Ok(());
        }
        tokio::select! {
            _ = sleep(delay.min(Duration::from_secs(16))) => return Ok(()),
            result = events.changed() => {
                result.map_err(|_| "bot listener ended".to_string())?;
                sleep(Duration::from_millis(250)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cleanup_is_shared_across_processing_bursts() {
        let wake = super::Wake::default();
        assert!(wake.take_cleanup());
        assert!(!wake.take_cleanup());
    }
}
