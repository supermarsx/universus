//! Player notifications and notification preferences.

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct NotificationRow {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub message: String,
    pub category: String,
    pub priority: i16,
    pub is_read: bool,
    pub created_at_unix: i64,
    pub read_at_unix: Option<i64>,
}

#[derive(Clone)]
pub struct NotificationCreateInput {
    pub user_id: i64,
    pub title: String,
    pub message: String,
    pub category: String,
    pub priority: i16,
}

#[derive(Clone)]
pub struct NotificationPreferenceRow {
    pub user_id: i64,
    pub category: String,
    pub enabled: bool,
    pub min_priority: i16,
}

#[derive(Clone)]
pub struct NotificationPreferenceUpsert {
    pub user_id: i64,
    pub category: String,
    pub enabled: bool,
    pub min_priority: i16,
}

impl Database {
    async fn ensure_notifications_schema(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .batch_execute(
                "CREATE TABLE IF NOT EXISTS notifications (
                    id BIGSERIAL PRIMARY KEY,
                    user_id BIGINT NOT NULL,
                    title TEXT NOT NULL,
                    message TEXT NOT NULL,
                    category TEXT NOT NULL,
                    priority SMALLINT NOT NULL DEFAULT 1,
                    is_read BOOLEAN NOT NULL DEFAULT FALSE,
                    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
                    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                    read_at TIMESTAMPTZ,
                    archived_at TIMESTAMPTZ,
                    expires_at TIMESTAMPTZ
                );
                ALTER TABLE notifications
                    ADD COLUMN IF NOT EXISTS is_archived BOOLEAN NOT NULL DEFAULT FALSE;
                ALTER TABLE notifications
                    ADD COLUMN IF NOT EXISTS archived_at TIMESTAMPTZ;
                ALTER TABLE notifications
                    ADD COLUMN IF NOT EXISTS expires_at TIMESTAMPTZ;
                CREATE INDEX IF NOT EXISTS idx_notifications_user_created
                    ON notifications (user_id, created_at DESC);
                CREATE TABLE IF NOT EXISTS notification_preferences (
                    user_id BIGINT NOT NULL,
                    category TEXT NOT NULL,
                    enabled BOOLEAN NOT NULL DEFAULT TRUE,
                    min_priority SMALLINT NOT NULL DEFAULT 1,
                    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                    PRIMARY KEY (user_id, category)
                );",
            )
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn create_notification(
        &self,
        input: NotificationCreateInput,
    ) -> DbResult<NotificationRow> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO notifications (user_id, title, message, category, priority)
                 VALUES ($1, $2, $3, $4, $5)
                 RETURNING
                    id,
                    user_id,
                    title,
                    message,
                    category,
                    priority,
                    is_read,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix,
                    CASE
                        WHEN read_at IS NULL THEN NULL
                        ELSE EXTRACT(EPOCH FROM read_at)::BIGINT
                    END AS read_at_unix",
                &[
                    &input.user_id,
                    &input.title,
                    &input.message,
                    &input.category,
                    &input.priority,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_notification_row(&row))
    }

    pub async fn list_notifications(
        &self,
        user_id: i64,
        unread_only: bool,
        limit: i64,
    ) -> DbResult<Vec<NotificationRow>> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let rows = client
            .query(
                "SELECT
                    id,
                    user_id,
                    title,
                    message,
                    category,
                    priority,
                    is_read,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix,
                    CASE
                        WHEN read_at IS NULL THEN NULL
                        ELSE EXTRACT(EPOCH FROM read_at)::BIGINT
                    END AS read_at_unix
                 FROM notifications
                 WHERE user_id = $1
                   AND ($2::BOOLEAN = FALSE OR is_read = FALSE)
                   AND is_archived = FALSE
                   AND (expires_at IS NULL OR expires_at > now())
                 ORDER BY id DESC
                 LIMIT $3",
                &[&user_id, &unread_only, &safe_limit],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| map_notification_row(&row))
            .collect())
    }

    pub async fn notification_unread_count(&self, user_id: i64) -> DbResult<i64> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT COUNT(*)::BIGINT AS unread_count
                 FROM notifications
                 WHERE user_id = $1
                   AND is_read = FALSE
                   AND is_archived = FALSE
                   AND (expires_at IS NULL OR expires_at > now())",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.get::<_, i64>("unread_count"))
    }

    pub async fn mark_notification_read(
        &self,
        user_id: i64,
        notification_id: i64,
    ) -> DbResult<bool> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE notifications
                 SET is_read = TRUE,
                     read_at = COALESCE(read_at, now())
                 WHERE id = $1
                   AND user_id = $2",
                &[&notification_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    pub async fn mark_all_notifications_read(&self, user_id: i64) -> DbResult<i64> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE notifications
                 SET is_read = TRUE,
                     read_at = COALESCE(read_at, now())
                 WHERE user_id = $1
                   AND is_read = FALSE",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected as i64)
    }

    pub async fn archive_notification(&self, user_id: i64, notification_id: i64) -> DbResult<bool> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE notifications
                 SET is_archived = TRUE,
                     archived_at = COALESCE(archived_at, now())
                 WHERE id = $1
                   AND user_id = $2",
                &[&notification_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    pub async fn cleanup_expired_notifications(&self) -> DbResult<i64> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "DELETE FROM notifications
                 WHERE expires_at IS NOT NULL
                   AND expires_at < now()",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected as i64)
    }

    pub async fn cleanup_archived_notifications_older_than_days(&self, days: i32) -> DbResult<i64> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let keep_days = days.max(1);
        let affected = client
            .execute(
                "DELETE FROM notifications
                 WHERE is_archived = TRUE
                   AND archived_at IS NOT NULL
                   AND archived_at < now() - ($1::TEXT || ' days')::INTERVAL",
                &[&keep_days],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected as i64)
    }

    pub async fn list_notification_preferences(
        &self,
        user_id: i64,
    ) -> DbResult<Vec<NotificationPreferenceRow>> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT user_id, category, enabled, min_priority
                 FROM notification_preferences
                 WHERE user_id = $1
                 ORDER BY category ASC",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| map_notification_preference_row(&row))
            .collect())
    }

    pub async fn notification_preference(
        &self,
        user_id: i64,
        category: &str,
    ) -> DbResult<Option<NotificationPreferenceRow>> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT user_id, category, enabled, min_priority
                 FROM notification_preferences
                 WHERE user_id = $1
                   AND category = $2",
                &[&user_id, &category],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| map_notification_preference_row(&row)))
    }

    pub async fn upsert_notification_preference(
        &self,
        input: NotificationPreferenceUpsert,
    ) -> DbResult<NotificationPreferenceRow> {
        self.ensure_notifications_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO notification_preferences (user_id, category, enabled, min_priority)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (user_id, category) DO UPDATE SET
                    enabled = EXCLUDED.enabled,
                    min_priority = EXCLUDED.min_priority,
                    updated_at = now()
                 RETURNING user_id, category, enabled, min_priority",
                &[
                    &input.user_id,
                    &input.category,
                    &input.enabled,
                    &input.min_priority,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_notification_preference_row(&row))
    }
}

fn map_notification_row(row: &tokio_postgres::Row) -> NotificationRow {
    NotificationRow {
        id: row.get::<_, i64>("id"),
        user_id: row.get::<_, i64>("user_id"),
        title: row.get::<_, String>("title"),
        message: row.get::<_, String>("message"),
        category: row.get::<_, String>("category"),
        priority: row.get::<_, i16>("priority"),
        is_read: row.get::<_, bool>("is_read"),
        created_at_unix: row.get::<_, i64>("created_at_unix"),
        read_at_unix: row.get::<_, Option<i64>>("read_at_unix"),
    }
}

fn map_notification_preference_row(row: &tokio_postgres::Row) -> NotificationPreferenceRow {
    NotificationPreferenceRow {
        user_id: row.get::<_, i64>("user_id"),
        category: row.get::<_, String>("category"),
        enabled: row.get::<_, bool>("enabled"),
        min_priority: row.get::<_, i16>("min_priority"),
    }
}
