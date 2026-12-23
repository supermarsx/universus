//! Shard server registry, routing statistics and cross-server messages.

use tokio_postgres::types::Json;

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct ShardServerRow {
    pub server_id: String,
    pub server_type: String,
    pub region: String,
    pub endpoint: String,
    pub status: String,
    pub current_load: i64,
    pub max_capacity: i64,
    pub health_score: f64,
    pub last_heartbeat_unix: i64,
}

#[derive(Clone)]
pub struct ShardHealthRow {
    pub server_id: String,
    pub status: String,
    pub health_score: f64,
    pub current_load: i64,
    pub max_capacity: i64,
    pub load_percent: f64,
    pub last_heartbeat_unix: i64,
}

#[derive(Clone)]
pub struct ShardRoutingStats {
    pub total_servers: usize,
    pub healthy_servers: usize,
    pub overloaded_servers: usize,
    pub total_capacity: i64,
    pub total_load: i64,
    pub average_load_percent: f64,
    pub migration_count: i64,
}

#[derive(Clone)]
pub struct ShardServerUpsert {
    pub server_id: String,
    pub server_type: String,
    pub region: String,
    pub endpoint: String,
    pub status: String,
    pub current_load: i64,
    pub max_capacity: i64,
    pub health_score: f64,
}

#[derive(Clone)]
pub struct CrossServerMessageRow {
    pub id: i64,
    pub source_server_id: String,
    pub target_server_id: String,
    pub message_type: String,
    pub payload: serde_json::Value,
    pub status: String,
    pub attempt_count: i32,
    pub last_error: Option<String>,
}

#[derive(Clone)]
pub struct CrossServerMessageCreateInput {
    pub source_server_id: String,
    pub target_server_id: String,
    pub message_type: String,
    pub payload: serde_json::Value,
}

#[derive(Clone)]
pub struct CrossServerMessageStats {
    pub queued: i64,
    pub retry: i64,
    pub processing: i64,
    pub failed: i64,
    pub processed: i64,
    pub queue_lag_seconds: i64,
}

/// `shard_servers` keeps health in percent; services report a fraction.
const SHARD_SERVER_COLUMNS: &str = "server_id, server_type, region,
    COALESCE(endpoint, host_address || ':' || port) AS endpoint,
    COALESCE(status, 'offline') AS status,
    COALESCE(current_load, 0)::BIGINT AS current_load,
    COALESCE(capacity, 0)::BIGINT AS max_capacity,
    COALESCE(health_score, 0)::DOUBLE PRECISION / 100 AS health_score,
    COALESCE(EXTRACT(EPOCH FROM last_heartbeat::TIMESTAMPTZ), 0)::BIGINT AS last_heartbeat_unix";

impl Database {
    /// Register a server or record its heartbeat.
    pub async fn upsert_shard_server(&self, input: ShardServerUpsert) -> DbResult<ShardServerRow> {
        let (host, port) = endpoint_address(&input.endpoint)?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                &format!(
                    "INSERT INTO shard_servers
                        (server_id, server_name, server_type, region, endpoint, host_address, port,
                         status, current_load, capacity, health_score, last_heartbeat)
                     VALUES ($1, $1, $2, $3, $4, $5, $6, $7, $8::BIGINT, $9::BIGINT,
                             ROUND($10::DOUBLE PRECISION * 100), now())
                     ON CONFLICT (server_id) DO UPDATE SET
                        server_type = EXCLUDED.server_type,
                        region = EXCLUDED.region,
                        endpoint = EXCLUDED.endpoint,
                        host_address = EXCLUDED.host_address,
                        port = EXCLUDED.port,
                        status = EXCLUDED.status,
                        current_load = EXCLUDED.current_load,
                        capacity = EXCLUDED.capacity,
                        health_score = EXCLUDED.health_score,
                        last_heartbeat = EXCLUDED.last_heartbeat,
                        updated_at = now()
                     RETURNING {SHARD_SERVER_COLUMNS}"
                ),
                &[
                    &input.server_id,
                    &input.server_type,
                    &input.region,
                    &input.endpoint,
                    &host,
                    &port,
                    &input.status,
                    &input.current_load,
                    &input.max_capacity,
                    &input.health_score,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_shard_server_row(&row))
    }

    pub async fn list_shard_servers(&self) -> DbResult<Vec<ShardServerRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                &format!("SELECT {SHARD_SERVER_COLUMNS} FROM shard_servers ORDER BY server_id ASC"),
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.iter().map(map_shard_server_row).collect())
    }

    pub async fn shard_health(&self, server_id: &str) -> DbResult<Option<ShardHealthRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                &format!("SELECT {SHARD_SERVER_COLUMNS} FROM shard_servers WHERE server_id = $1"),
                &[&server_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| {
            let server = map_shard_server_row(&row);
            ShardHealthRow {
                load_percent: load_percent(server.current_load, server.max_capacity),
                server_id: server.server_id,
                status: server.status,
                health_score: server.health_score,
                current_load: server.current_load,
                max_capacity: server.max_capacity,
                last_heartbeat_unix: server.last_heartbeat_unix,
            }
        }))
    }

    pub async fn shard_routing_stats(&self) -> DbResult<ShardRoutingStats> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;

        let row = client
            .query_one(
                "SELECT
                    COUNT(*)::BIGINT AS total_servers,
                    COUNT(*) FILTER (WHERE status = 'online' AND health_score >= 70)::BIGINT AS healthy_servers,
                    COUNT(*) FILTER (WHERE capacity > 0 AND current_load::DOUBLE PRECISION / capacity >= 0.8)::BIGINT AS overloaded_servers,
                    COALESCE(SUM(capacity), 0)::BIGINT AS total_capacity,
                    COALESCE(SUM(current_load), 0)::BIGINT AS total_load
                 FROM shard_servers",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        let meta = client
            .query_one(
                "SELECT migration_count FROM shard_routing_meta WHERE id = 1",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;

        let total_capacity = row.get::<_, i64>("total_capacity");
        let total_load = row.get::<_, i64>("total_load");
        let average_load_percent = if total_capacity <= 0 {
            0.0
        } else {
            round_2((total_load as f64 * 100.0) / total_capacity as f64)
        };

        Ok(ShardRoutingStats {
            total_servers: row.get::<_, i64>("total_servers").max(0) as usize,
            healthy_servers: row.get::<_, i64>("healthy_servers").max(0) as usize,
            overloaded_servers: row.get::<_, i64>("overloaded_servers").max(0) as usize,
            total_capacity,
            total_load,
            average_load_percent,
            migration_count: meta.get::<_, i64>("migration_count"),
        })
    }

    pub async fn expire_stale_shard_servers(&self, stale_after_secs: i64) -> DbResult<i64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE shard_servers
                 SET status = 'offline', updated_at = now()
                 WHERE (last_heartbeat IS NULL
                        OR last_heartbeat::TIMESTAMPTZ
                           < now() - ($1::BIGINT * INTERVAL '1 second'))
                   AND status IS DISTINCT FROM 'offline'",
                &[&stale_after_secs.max(1)],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected as i64)
    }

    pub async fn enqueue_cross_server_message(
        &self,
        input: CrossServerMessageCreateInput,
    ) -> DbResult<CrossServerMessageRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO cross_server_messages
                    (source_server_id, target_server_id, message_type, payload)
                 VALUES ($1, $2, $3, $4)
                 RETURNING
                    id,
                    source_server_id,
                    target_server_id,
                    message_type,
                    payload,
                    status,
                    attempt_count,
                    last_error",
                &[
                    &input.source_server_id,
                    &input.target_server_id,
                    &input.message_type,
                    &Json(input.payload),
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_cross_server_message_row(&row))
    }

    /// Also takes over what another worker took and did not finish in time.
    pub async fn claim_cross_server_messages(
        &self,
        target_server_id: &str,
        worker_id: &str,
        limit: i64,
        lease_seconds: i64,
    ) -> DbResult<Vec<CrossServerMessageRow>> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let safe_lease = lease_seconds.max(5);
        let tx = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        let rows = tx
            .query(
                "WITH candidates AS (
                    SELECT id
                    FROM cross_server_messages
                    WHERE target_server_id = $1
                      AND status IN ('queued', 'retry', 'processing')
                      AND (lease_until IS NULL OR lease_until < now())
                    ORDER BY created_at ASC, id ASC
                    FOR UPDATE SKIP LOCKED
                    LIMIT $2
                )
                UPDATE cross_server_messages m
                SET
                    status = 'processing',
                    lease_owner = $3,
                    lease_until = now() + ($4::BIGINT * INTERVAL '1 second'),
                    updated_at = now()
                FROM candidates
                WHERE m.id = candidates.id
                RETURNING
                    m.id,
                    m.source_server_id,
                    m.target_server_id,
                    m.message_type,
                    m.payload,
                    m.status,
                    m.attempt_count,
                    m.last_error",
                &[&target_server_id, &safe_limit, &worker_id, &safe_lease],
            )
            .await
            .map_err(|error| error.to_string())?;
        tx.commit().await.map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| map_cross_server_message_row(&row))
            .collect())
    }

    /// `false` if the message is not in the hands of this worker any more.
    pub async fn ack_cross_server_message(
        &self,
        message_id: i64,
        worker_id: &str,
    ) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE cross_server_messages
                 SET
                    status = 'processed',
                    lease_owner = NULL,
                    lease_until = NULL,
                    processed_at = now(),
                    updated_at = now()
                 WHERE id = $1 AND status = 'processing' AND lease_owner = $2
                   AND lease_until > now()",
                &[&message_id, &worker_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// `false` if the message is not in the hands of this worker any more.
    pub async fn fail_cross_server_message(
        &self,
        message_id: i64,
        worker_id: &str,
        error_message: &str,
        retry_delay_secs: i64,
        max_attempts: i32,
    ) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_delay = retry_delay_secs.max(1);
        let safe_attempts = max_attempts.max(1);
        let affected = client
            .execute(
                "UPDATE cross_server_messages
                 SET
                    attempt_count = attempt_count + 1,
                    status = CASE
                        WHEN attempt_count + 1 >= $4 THEN 'failed'
                        ELSE 'retry'
                    END,
                    lease_owner = NULL,
                    lease_until = CASE
                        WHEN attempt_count + 1 >= $4 THEN NULL
                        ELSE now() + ($3::BIGINT * INTERVAL '1 second')
                    END,
                    last_error = $2,
                    updated_at = now()
                 WHERE id = $1 AND status = 'processing' AND lease_owner = $5
                   AND lease_until > now()",
                &[
                    &message_id,
                    &error_message,
                    &safe_delay,
                    &safe_attempts,
                    &worker_id,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    pub async fn cross_server_message_stats(
        &self,
        target_server_id: Option<&str>,
    ) -> DbResult<CrossServerMessageStats> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT
                    COUNT(*) FILTER (WHERE status = 'queued')::BIGINT AS queued,
                    COUNT(*) FILTER (WHERE status = 'retry')::BIGINT AS retry,
                    COUNT(*) FILTER (WHERE status = 'processing')::BIGINT AS processing,
                    COUNT(*) FILTER (WHERE status = 'failed')::BIGINT AS failed,
                    COUNT(*) FILTER (WHERE status = 'processed')::BIGINT AS processed,
                    COALESCE(
                        FLOOR(EXTRACT(EPOCH FROM (now() - MIN(created_at))))::BIGINT,
                        0
                    ) AS queue_lag_seconds
                 FROM cross_server_messages
                 WHERE ($1::TEXT IS NULL OR target_server_id = $1)
                   AND status IN ('queued', 'retry', 'processing', 'failed', 'processed')",
                &[&target_server_id],
            )
            .await
            .map_err(|error| error.to_string())?;

        Ok(CrossServerMessageStats {
            queued: row.get::<_, i64>("queued"),
            retry: row.get::<_, i64>("retry"),
            processing: row.get::<_, i64>("processing"),
            failed: row.get::<_, i64>("failed"),
            processed: row.get::<_, i64>("processed"),
            queue_lag_seconds: row.get::<_, i64>("queue_lag_seconds"),
        })
    }

    pub async fn requeue_failed_cross_server_messages(
        &self,
        target_server_id: Option<&str>,
        limit: i64,
    ) -> DbResult<i64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 5000);
        let affected = client
            .execute(
                "WITH candidates AS (
                    SELECT id
                    FROM cross_server_messages
                    WHERE status = 'failed'
                      AND ($1::TEXT IS NULL OR target_server_id = $1)
                    ORDER BY updated_at ASC, id ASC
                    LIMIT $2
                )
                UPDATE cross_server_messages m
                SET
                    status = 'retry',
                    lease_owner = NULL,
                    lease_until = NULL,
                    last_error = NULL,
                    updated_at = now()
                FROM candidates
                WHERE m.id = candidates.id",
                &[&target_server_id, &safe_limit],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected as i64)
    }

    pub async fn list_cross_server_messages(
        &self,
        target_server_id: Option<&str>,
        status: Option<&str>,
        limit: i64,
    ) -> DbResult<Vec<CrossServerMessageRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let rows = client
            .query(
                "SELECT
                    id,
                    source_server_id,
                    target_server_id,
                    message_type,
                    payload,
                    status,
                    attempt_count,
                    last_error
                 FROM cross_server_messages
                 WHERE ($1::TEXT IS NULL OR target_server_id = $1)
                   AND ($2::TEXT IS NULL OR status = $2)
                 ORDER BY updated_at DESC, id DESC
                 LIMIT $3",
                &[&target_server_id, &status, &safe_limit],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| map_cross_server_message_row(&row))
            .collect())
    }
}

fn map_shard_server_row(row: &tokio_postgres::Row) -> ShardServerRow {
    ShardServerRow {
        server_id: row.get::<_, String>("server_id"),
        server_type: row.get::<_, String>("server_type"),
        region: row.get::<_, String>("region"),
        endpoint: row.get::<_, String>("endpoint"),
        status: row.get::<_, String>("status"),
        current_load: row.get::<_, i64>("current_load"),
        max_capacity: row.get::<_, i64>("max_capacity"),
        health_score: row.get::<_, f64>("health_score"),
        last_heartbeat_unix: row.get::<_, i64>("last_heartbeat_unix"),
    }
}

fn map_cross_server_message_row(row: &tokio_postgres::Row) -> CrossServerMessageRow {
    CrossServerMessageRow {
        id: row.get::<_, i64>("id"),
        source_server_id: row.get::<_, String>("source_server_id"),
        target_server_id: row.get::<_, String>("target_server_id"),
        message_type: row.get::<_, String>("message_type"),
        payload: row.get::<_, Json<serde_json::Value>>("payload").0,
        status: row.get::<_, String>("status"),
        attempt_count: row.get::<_, i32>("attempt_count"),
        last_error: row.get::<_, Option<String>>("last_error"),
    }
}

/// Host and port of a server URL such as `https://shard-1.example:8443/api`.
fn endpoint_address(endpoint: &str) -> DbResult<(String, i32)> {
    let invalid = || format!("invalid shard server endpoint: {endpoint}");
    let (scheme, rest) = endpoint.trim().split_once("://").ok_or_else(invalid)?;
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        _ => return Err(invalid()),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        // The last colon of a bare "[::1]" is part of the address.
        Some((host, port)) if !port.ends_with(']') => {
            (host, port.parse::<u16>().map_err(|_| invalid())?)
        }
        _ => (authority, default_port),
    };
    if host.is_empty() || host.contains(['@', ' ']) || port == 0 {
        return Err(invalid());
    }
    Ok((host.to_string(), i32::from(port)))
}

fn load_percent(current_load: i64, max_capacity: i64) -> f64 {
    if max_capacity <= 0 {
        0.0
    } else {
        round_2((current_load as f64 * 100.0) / max_capacity as f64)
    }
}

fn round_2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::endpoint_address;

    #[test]
    fn endpoints_split_into_host_and_port() {
        for (endpoint, host, port) in [
            ("http://localhost:3000", "localhost", 3000),
            ("https://shard-1.example/api", "shard-1.example", 443),
            ("ws://10.0.0.4?x=1", "10.0.0.4", 80),
            ("http://[::1]:8080/", "[::1]", 8080),
            ("http://[::1]", "[::1]", 80),
        ] {
            assert_eq!(
                endpoint_address(endpoint),
                Ok((host.to_string(), port)),
                "{endpoint}"
            );
        }
        for endpoint in [
            "",
            "localhost:3000",
            "http://",
            "http://host:99999",
            "ftp://host",
            "http://u:p@host",
        ] {
            assert!(endpoint_address(endpoint).is_err(), "{endpoint}");
        }
    }
}
