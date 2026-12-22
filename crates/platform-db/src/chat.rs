//! Chat restrictions.

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct ChatRestrictionRow {
    pub id: i64,
    pub user_id: i64,
    pub channel_id: Option<i64>,
    pub restriction_type: String,
    pub reason: String,
    pub restricted_by: i64,
    pub expires_at_unix: Option<i64>,
    pub created_at_unix: i64,
}

#[derive(Clone)]
pub struct ChatRestrictionUpsert {
    pub user_id: i64,
    pub channel_id: Option<i64>,
    pub restriction_type: String,
    pub reason: String,
    pub restricted_by: i64,
    pub expires_at_unix: Option<i64>,
}

impl Database {
    async fn ensure_chat_schema(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .batch_execute(
                "CREATE TABLE IF NOT EXISTS chat_restrictions (
                    id BIGSERIAL PRIMARY KEY,
                    user_id BIGINT NOT NULL,
                    channel_id BIGINT,
                    restriction_type TEXT NOT NULL,
                    reason TEXT NOT NULL,
                    restricted_by BIGINT NOT NULL,
                    expires_at TIMESTAMPTZ,
                    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
                );
                CREATE INDEX IF NOT EXISTS idx_chat_restrictions_user
                    ON chat_restrictions (user_id);
                CREATE INDEX IF NOT EXISTS idx_chat_restrictions_expiry
                    ON chat_restrictions (expires_at);
                CREATE INDEX IF NOT EXISTS idx_chat_restrictions_scope
                    ON chat_restrictions (user_id, channel_id, restriction_type);",
            )
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn upsert_chat_restriction(
        &self,
        input: ChatRestrictionUpsert,
    ) -> DbResult<ChatRestrictionRow> {
        self.ensure_chat_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;

        client
            .execute(
                "DELETE FROM chat_restrictions
                 WHERE user_id = $1
                   AND restriction_type = $2
                   AND (
                     (channel_id IS NULL AND $3::BIGINT IS NULL)
                     OR channel_id = $3
                   )",
                &[&input.user_id, &input.restriction_type, &input.channel_id],
            )
            .await
            .map_err(|error| error.to_string())?;

        let row = client
            .query_one(
                "INSERT INTO chat_restrictions
                    (user_id, channel_id, restriction_type, reason, restricted_by, expires_at)
                 VALUES ($1, $2, $3, $4, $5, CASE WHEN $6::BIGINT IS NULL THEN NULL ELSE TIMESTAMPTZ 'epoch' + ($6::BIGINT * INTERVAL '1 second') END)
                 RETURNING
                    id,
                    user_id,
                    channel_id,
                    restriction_type,
                    reason,
                    restricted_by,
                    CASE WHEN expires_at IS NULL THEN NULL ELSE EXTRACT(EPOCH FROM expires_at)::BIGINT END AS expires_at_unix,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix",
                &[
                    &input.user_id,
                    &input.channel_id,
                    &input.restriction_type,
                    &input.reason,
                    &input.restricted_by,
                    &input.expires_at_unix,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;

        Ok(map_chat_restriction_row(&row))
    }

    pub async fn remove_chat_restriction(
        &self,
        user_id: i64,
        channel_id: Option<i64>,
        restriction_type: &str,
    ) -> DbResult<bool> {
        self.ensure_chat_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "DELETE FROM chat_restrictions
                 WHERE user_id = $1
                   AND restriction_type = $2
                   AND (
                     (channel_id IS NULL AND $3::BIGINT IS NULL)
                     OR channel_id = $3
                   )",
                &[&user_id, &restriction_type, &channel_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    pub async fn list_chat_restrictions(
        &self,
        user_id: Option<i64>,
        channel_id: Option<i64>,
        limit: i64,
    ) -> DbResult<Vec<ChatRestrictionRow>> {
        self.ensure_chat_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let rows = client
            .query(
                "SELECT
                    id,
                    user_id,
                    channel_id,
                    restriction_type,
                    reason,
                    restricted_by,
                    CASE WHEN expires_at IS NULL THEN NULL ELSE EXTRACT(EPOCH FROM expires_at)::BIGINT END AS expires_at_unix,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix
                 FROM chat_restrictions
                 WHERE ($1::BIGINT IS NULL OR user_id = $1)
                   AND (
                     $2::BIGINT IS NULL
                     OR channel_id = $2
                     OR (channel_id IS NULL AND $2::BIGINT IS NULL)
                   )
                   AND (expires_at IS NULL OR expires_at > now())
                 ORDER BY id DESC
                 LIMIT $3",
                &[&user_id, &channel_id, &safe_limit],
            )
            .await
            .map_err(|error| error.to_string())?;

        Ok(rows
            .into_iter()
            .map(|row| map_chat_restriction_row(&row))
            .collect())
    }

    pub async fn cleanup_expired_chat_restrictions(&self, now_unix: i64) -> DbResult<i64> {
        self.ensure_chat_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "DELETE FROM chat_restrictions
                 WHERE expires_at IS NOT NULL
                   AND expires_at <= TIMESTAMPTZ 'epoch' + ($1::BIGINT * INTERVAL '1 second')",
                &[&now_unix],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected as i64)
    }
}

fn map_chat_restriction_row(row: &tokio_postgres::Row) -> ChatRestrictionRow {
    ChatRestrictionRow {
        id: row.get::<_, i64>("id"),
        user_id: row.get::<_, i64>("user_id"),
        channel_id: row.get::<_, Option<i64>>("channel_id"),
        restriction_type: row.get::<_, String>("restriction_type"),
        reason: row.get::<_, String>("reason"),
        restricted_by: row.get::<_, i64>("restricted_by"),
        expires_at_unix: row.get::<_, Option<i64>>("expires_at_unix"),
        created_at_unix: row.get::<_, i64>("created_at_unix"),
    }
}
