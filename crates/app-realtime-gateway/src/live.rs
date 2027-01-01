//! Reads the journal of one database and hands its events to the connections.
//!
//! Every instance reads for itself, so instances need neither each other nor a
//! broker. Every shard has a reader of its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use platform_db::{Database, LiveCursor, Shard};
use tokio::time::Instant;

use crate::hub::{CloseCause, ConnectionHub};
use crate::SERVICE_NAME;

const READ_LIMIT: Duration = Duration::from_secs(5);
/// After this long without the journal, connections end: their windows then
/// show that they are not up to date, and sessions cannot be checked either.
const LONGEST_SILENCE: Duration = Duration::from_secs(10);

/// Whether the journal is being read. New connections are refused otherwise.
#[derive(Clone, Default)]
pub(crate) struct Journal {
    last_read: Arc<Mutex<Option<Instant>>>,
    // One schedule read per active universe per wall-clock minute, even
    // when thousands of windows reach their deadline together.
    access: Arc<tokio::sync::Mutex<HashMap<i64, (Instant, bool)>>>,
}

impl Journal {
    pub(crate) fn is_live(&self) -> bool {
        self.last_read
            .lock()
            .expect("journal lock poisoned")
            .is_some_and(|read| read.elapsed() < LONGEST_SILENCE)
    }

    pub(crate) async fn player_deadline(
        &self,
        database: &Database,
        universe: i64,
    ) -> Result<Option<Instant>, String> {
        let mut access = self.access.lock().await;
        if let Some(&(until, open)) = access.get(&universe) {
            if Instant::now() < until {
                return Ok(open.then_some(until));
            }
        }
        let (open, remaining) = database.realtime_play_window(universe).await?;
        let until = Instant::now() + remaining;
        access.insert(universe, (until, open));
        Ok(open.then_some(until))
    }

    fn mark(&self) {
        *self.last_read.lock().expect("journal lock poisoned") = Some(Instant::now());
    }
}

/// Runs until the process ends.
pub(crate) async fn read_journal(
    shard: Arc<Shard>,
    hub: ConnectionHub,
    journal: Journal,
    interval: Duration,
    queue_capacity: usize,
) {
    let database = shard.database();
    let mut changes = database.watch_live_journal();
    let mut cursor = None::<LiveCursor>;
    let mut failing = false;
    loop {
        match tokio::time::timeout(READ_LIMIT, read(database, cursor.as_ref())).await {
            Ok(Ok((events, next))) => {
                cursor = Some(next);
                journal.mark();
                if failing {
                    tracing::info!(service = SERVICE_NAME, "live events are read again");
                }
                failing = false;
                if !events.is_empty() {
                    for event in &events {
                        if let platform_db::LiveAudience::Universe { universe_id } = &event.audience
                        {
                            journal.access.lock().await.remove(universe_id);
                        }
                    }
                    hub.deliver(events, queue_capacity);
                }
            }
            failure => {
                if !failing {
                    let error = match failure {
                        Ok(Err(error)) => error,
                        _ => "timed out".to_string(),
                    };
                    tracing::error!(service = SERVICE_NAME, %error, "reading live events failed");
                    shard.suspect().await;
                }
                failing = true;
                if !journal.is_live() {
                    // Nobody is left who would need the events in between.
                    hub.close_shard(shard.shard_id(), CloseCause::EventsUnavailable);
                    cursor = None;
                }
            }
        }
        // A notification arriving during a cursor read remains pending.
        // On overload batch at most one read per 50 ms, respecting shorter
        // test intervals. Fall back to the existing timer on listener loss.
        if failing || changes.has_changed().is_err() {
            tokio::time::sleep(interval).await;
        } else {
            let since = Instant::now();
            tokio::select! {
                _ = tokio::time::sleep(interval) => {},
                _ = changes.changed() => {
                    tokio::time::sleep_until(since + interval.min(Duration::from_millis(50))).await;
                    changes.borrow_and_update();
                }
            }
        }
    }
}

async fn read(
    database: &Database,
    cursor: Option<&LiveCursor>,
) -> Result<(Vec<platform_db::LiveEvent>, LiveCursor), String> {
    match cursor {
        Some(cursor) => database.read_live_events(cursor).await,
        None => Ok((Vec::new(), database.live_cursor().await?)),
    }
}
