//! Reads the journal of one database and hands its events to the connections.
//!
//! Every instance reads for itself, so instances need neither each other nor a
//! broker. Every shard has a reader of its own.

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
}

impl Journal {
    pub(crate) fn is_live(&self) -> bool {
        self.last_read
            .lock()
            .expect("journal lock poisoned")
            .is_some_and(|read| read.elapsed() < LONGEST_SILENCE)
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
        tokio::time::sleep(interval).await;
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
