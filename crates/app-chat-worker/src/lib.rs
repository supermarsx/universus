//! What the chat worker does in one cycle.

use platform_db::Database;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupResult {
    /// Mutes that had ended. They stopped counting at that moment, not now.
    pub expired_mutes_removed: i64,
    /// Hints that every realtime gateway has had time to read.
    pub live_events_removed: u64,
}

/// Run each cleanup even if another fails, and report every failure.
pub async fn run_cleanup_cycle(
    database: &Database,
    now_unix: i64,
) -> Result<CleanupResult, String> {
    let mutes = database.cleanup_expired_chat_restrictions(now_unix).await;
    let events = database.purge_live_events().await;
    let visits = database.purge_profile_visits().await;
    match (mutes, events, visits) {
        (Ok(expired_mutes_removed), Ok(live_events_removed), Ok(_)) => Ok(CleanupResult {
            expired_mutes_removed,
            live_events_removed,
        }),
        (mutes, events, visits) => Err([
            mutes.err().map(|error| format!("mutes: {error}")),
            events.err().map(|error| format!("live events: {error}")),
            visits.err().map(|error| format!("profile visits: {error}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("; ")),
    }
}
