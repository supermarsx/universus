//! Analytics events and usage totals.

use tokio_postgres::types::Json;

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct AnalyticsUsageRow {
    pub event_type: String,
    pub count: i64,
}

#[derive(Clone)]
pub struct AnalyticsUsage {
    pub total_events: i64,
    pub active_users: i64,
    pub by_type: Vec<AnalyticsUsageRow>,
}

impl Database {
    async fn ensure_analytics_schema(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .batch_execute(
                "CREATE TABLE IF NOT EXISTS analytics_events (
                    id BIGSERIAL PRIMARY KEY,
                    event_type TEXT NOT NULL,
                    session_id TEXT,
                    properties JSONB,
                    event_properties JSONB,
                    user_id BIGINT,
                    user_agent TEXT,
                    ip_address TEXT,
                    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
                );
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS properties JSONB;
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS event_properties JSONB;
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS user_agent TEXT;
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS ip_address TEXT;
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS user_id BIGINT;
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS session_id TEXT;
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS event_type TEXT;
                ALTER TABLE analytics_events
                    ADD COLUMN IF NOT EXISTS created_at TIMESTAMPTZ NOT NULL DEFAULT now();
                UPDATE analytics_events
                SET properties = COALESCE(properties, event_properties),
                    event_properties = COALESCE(event_properties, properties)
                WHERE properties IS NULL OR event_properties IS NULL;",
            )
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn track_analytics_event(
        &self,
        event_type: &str,
        session_id: Option<&str>,
        properties: Option<serde_json::Value>,
        user_id: Option<i64>,
    ) -> DbResult<()> {
        self.track_analytics_event_detailed(event_type, session_id, properties, user_id, None, None)
            .await
    }

    pub async fn track_analytics_event_detailed(
        &self,
        event_type: &str,
        session_id: Option<&str>,
        properties: Option<serde_json::Value>,
        user_id: Option<i64>,
        user_agent: Option<&str>,
        ip_address: Option<&str>,
    ) -> DbResult<()> {
        self.ensure_analytics_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "INSERT INTO analytics_events
                    (event_type, session_id, properties, event_properties, user_id, user_agent, ip_address)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[
                    &event_type,
                    &session_id,
                    &properties.as_ref().map(Json),
                    &properties.as_ref().map(Json),
                    &user_id,
                    &user_agent,
                    &ip_address,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub async fn analytics_usage(&self, days: i32) -> DbResult<AnalyticsUsage> {
        self.ensure_analytics_schema().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let days = days.max(1);
        let total_row = client
            .query_one(
                "SELECT COUNT(*)::BIGINT AS total_events,
                        COUNT(DISTINCT COALESCE(user_id, 0))::BIGINT AS active_users
                 FROM analytics_events
                 WHERE created_at >= now() - ($1::TEXT || ' days')::INTERVAL",
                &[&days],
            )
            .await
            .map_err(|error| error.to_string())?;

        let by_type_rows = client
            .query(
                "SELECT event_type, COUNT(*)::BIGINT AS count
                 FROM analytics_events
                 WHERE created_at >= now() - ($1::TEXT || ' days')::INTERVAL
                 GROUP BY event_type
                 ORDER BY count DESC, event_type ASC",
                &[&days],
            )
            .await
            .map_err(|error| error.to_string())?;

        Ok(AnalyticsUsage {
            total_events: total_row.get::<_, i64>("total_events"),
            active_users: total_row.get::<_, i64>("active_users"),
            by_type: by_type_rows
                .into_iter()
                .map(|row| AnalyticsUsageRow {
                    event_type: row.get::<_, String>("event_type"),
                    count: row.get::<_, i64>("count"),
                })
                .collect(),
        })
    }
}
