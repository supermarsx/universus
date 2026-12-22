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
    /// Set a restriction, replacing one of the same type in the same scope.
    pub async fn upsert_chat_restriction(
        &self,
        input: ChatRestrictionUpsert,
    ) -> DbResult<ChatRestrictionRow> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        // Serializes changes for one player. A scope without a channel is not
        // covered by the unique constraint.
        transaction
            .query_opt(
                "SELECT id FROM users WHERE id = $1::BIGINT FOR NO KEY UPDATE",
                &[&input.user_id],
            )
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "chat restriction names an unknown user".to_string())?;
        transaction
            .execute(
                "DELETE FROM chat_restrictions
                 WHERE user_id = $1::BIGINT
                   AND restriction_type = $2
                   AND channel_id IS NOT DISTINCT FROM $3::BIGINT",
                &[&input.user_id, &input.restriction_type, &input.channel_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let row = transaction
            .query_one(
                "INSERT INTO chat_restrictions
                    (user_id, channel_id, restriction_type, reason, restricted_by, expires_at)
                 VALUES ($1::BIGINT, $2::BIGINT, $3, $4, $5::BIGINT,
                         TIMESTAMPTZ 'epoch' + ($6::BIGINT * INTERVAL '1 second'))
                 RETURNING
                    id::BIGINT AS id,
                    user_id::BIGINT AS user_id,
                    channel_id::BIGINT AS channel_id,
                    restriction_type,
                    COALESCE(reason, '') AS reason,
                    restricted_by::BIGINT AS restricted_by,
                    EXTRACT(EPOCH FROM expires_at::TIMESTAMPTZ)::BIGINT AS expires_at_unix,
                    COALESCE(EXTRACT(EPOCH FROM created_at::TIMESTAMPTZ), 0)::BIGINT AS created_at_unix",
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
        transaction
            .commit()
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
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "DELETE FROM chat_restrictions
                 WHERE user_id = $1::BIGINT
                   AND restriction_type = $2
                   AND channel_id IS NOT DISTINCT FROM $3::BIGINT",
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
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let rows = client
            .query(
                "SELECT
                    id::BIGINT AS id,
                    user_id::BIGINT AS user_id,
                    channel_id::BIGINT AS channel_id,
                    restriction_type,
                    COALESCE(reason, '') AS reason,
                    restricted_by::BIGINT AS restricted_by,
                    EXTRACT(EPOCH FROM expires_at::TIMESTAMPTZ)::BIGINT AS expires_at_unix,
                    COALESCE(EXTRACT(EPOCH FROM created_at::TIMESTAMPTZ), 0)::BIGINT AS created_at_unix
                 FROM chat_restrictions
                 WHERE ($1::BIGINT IS NULL OR user_id = $1)
                   AND ($2::BIGINT IS NULL OR channel_id = $2)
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
