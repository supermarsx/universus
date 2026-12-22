//! Moon destruction (RIP) requests.

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct RipDestroyRequestRow {
    pub id: i64,
    pub mission_id: String,
    pub source_moon_id: i64,
    pub target_moon_id: i64,
    pub num_deathstars: i32,
    pub speed_percent: f64,
    pub status: String,
    pub requested_at_unix: i64,
}

#[derive(Clone)]
pub struct RipDestroyRequestCreateInput {
    pub mission_id: String,
    pub source_moon_id: i64,
    pub target_moon_id: i64,
    pub num_deathstars: i32,
    pub speed_percent: f64,
    pub status: String,
    pub requested_at_unix: i64,
}

#[derive(Clone)]
pub struct RipDestroyRequestUpsert {
    pub mission_id: String,
    pub source_moon_id: i64,
    pub target_moon_id: i64,
    pub num_deathstars: i32,
    pub speed_percent: f64,
    pub status: String,
    pub requested_at_unix: i64,
}

impl Database {
    pub async fn queue_rip_attack(
        &self,
        input: RipDestroyRequestCreateInput,
    ) -> DbResult<RipDestroyRequestRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO rip_destroy_requests
                    (mission_id, source_moon_id, target_moon_id, num_deathstars, speed_percent, status, requested_at_unix)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)
                 RETURNING id, mission_id, source_moon_id, target_moon_id, num_deathstars, speed_percent, status, requested_at_unix",
                &[
                    &input.mission_id,
                    &input.source_moon_id,
                    &input.target_moon_id,
                    &input.num_deathstars,
                    &input.speed_percent,
                    &input.status,
                    &input.requested_at_unix,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_rip_destroy_request_row(&row))
    }

    pub async fn upsert_rip_attack(
        &self,
        input: RipDestroyRequestUpsert,
    ) -> DbResult<RipDestroyRequestRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO rip_destroy_requests
                    (mission_id, source_moon_id, target_moon_id, num_deathstars, speed_percent, status, requested_at_unix)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT (mission_id) DO UPDATE SET
                    source_moon_id = EXCLUDED.source_moon_id,
                    target_moon_id = EXCLUDED.target_moon_id,
                    num_deathstars = EXCLUDED.num_deathstars,
                    speed_percent = EXCLUDED.speed_percent,
                    status = EXCLUDED.status,
                    requested_at_unix = EXCLUDED.requested_at_unix,
                    updated_at = now()
                 RETURNING id, mission_id, source_moon_id, target_moon_id, num_deathstars, speed_percent, status, requested_at_unix",
                &[
                    &input.mission_id,
                    &input.source_moon_id,
                    &input.target_moon_id,
                    &input.num_deathstars,
                    &input.speed_percent,
                    &input.status,
                    &input.requested_at_unix,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_rip_destroy_request_row(&row))
    }

    pub async fn rip_attack_by_mission_id(
        &self,
        mission_id: &str,
    ) -> DbResult<Option<RipDestroyRequestRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT id, mission_id, source_moon_id, target_moon_id, num_deathstars, speed_percent, status, requested_at_unix
                 FROM rip_destroy_requests
                 WHERE mission_id = $1",
                &[&mission_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| map_rip_destroy_request_row(&row)))
    }

    pub async fn list_rip_attacks(&self, limit: i64) -> DbResult<Vec<RipDestroyRequestRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let safe_limit = limit.clamp(1, 500);
        let rows = client
            .query(
                "SELECT id, mission_id, source_moon_id, target_moon_id, num_deathstars, speed_percent, status, requested_at_unix
                 FROM rip_destroy_requests
                 ORDER BY id DESC
                 LIMIT $1",
                &[&safe_limit],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|row| map_rip_destroy_request_row(&row))
            .collect())
    }

    pub async fn delete_rip_attack(&self, mission_id: &str) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "DELETE FROM rip_destroy_requests WHERE mission_id = $1",
                &[&mission_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }
}

fn map_rip_destroy_request_row(row: &tokio_postgres::Row) -> RipDestroyRequestRow {
    RipDestroyRequestRow {
        id: row.get::<_, i64>("id"),
        mission_id: row.get::<_, String>("mission_id"),
        source_moon_id: row.get::<_, i64>("source_moon_id"),
        target_moon_id: row.get::<_, i64>("target_moon_id"),
        num_deathstars: row.get::<_, i32>("num_deathstars"),
        speed_percent: row.get::<_, f64>("speed_percent"),
        status: row.get::<_, String>("status"),
        requested_at_unix: row.get::<_, i64>("requested_at_unix"),
    }
}
