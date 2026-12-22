//! Deletes expired notifications, and archived ones after a retention period.

use platform_db::Database;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanupResult {
    pub expired_removed: u64,
    pub archived_removed: u64,
}

/// Delete everything that is due, `batch_size` rows at a time, so that no
/// statement holds many locks. What was deleted before an error stays deleted.
pub async fn run_cleanup_cycle(
    database: &Database,
    archive_days: i32,
    batch_size: i64,
) -> Result<CleanupResult, String> {
    let batch_size = batch_size.max(1);
    let mut result = CleanupResult::default();
    loop {
        let removed = database.cleanup_expired_notifications(batch_size).await?;
        result.expired_removed += removed;
        if removed < batch_size as u64 {
            break;
        }
    }
    loop {
        let removed = database
            .cleanup_archived_notifications_older_than_days(archive_days, batch_size)
            .await?;
        result.archived_removed += removed;
        if removed < batch_size as u64 {
            break;
        }
    }
    Ok(result)
}
