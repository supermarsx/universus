//! What the chat worker does in one cycle.

use platform_db::Database;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupResult {
    /// Mutes that had ended. They stopped counting at that moment, not now.
    pub expired_mutes_removed: i64,
    /// Hints that every realtime gateway has had time to read.
    pub live_events_removed: u64,
}

/// Runs both parts even if one fails, and reports every failure.
pub async fn run_cleanup_cycle(
    database: &Database,
    now_unix: i64,
) -> Result<CleanupResult, String> {
    let mutes = database.cleanup_expired_chat_restrictions(now_unix).await;
    let events = database.purge_live_events().await;
    match (mutes, events) {
        (Ok(expired_mutes_removed), Ok(live_events_removed)) => Ok(CleanupResult {
            expired_mutes_removed,
            live_events_removed,
        }),
        (mutes, events) => Err([
            mutes.err().map(|error| format!("mutes: {error}")),
            events.err().map(|error| format!("live events: {error}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("; ")),
    }
}
