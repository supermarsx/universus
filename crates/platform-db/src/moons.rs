//! Moon records.

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct MoonRow {
    pub id: i64,
    pub planet_id: i64,
    pub name: String,
    pub diameter: i32,
    pub has_jump_gate: bool,
}

/// Moons are created and destroyed by fleet missions, in their transaction.
const MOON_SELECT: &str = "SELECT id::BIGINT AS id, planet_id::BIGINT AS planet_id, name, diameter,
        COALESCE(jump_gate, 0) > 0 AS has_jump_gate
 FROM moons
 WHERE destroyed_at IS NULL";

impl Database {
    pub async fn list_moons(&self) -> DbResult<Vec<MoonRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(&format!("{MOON_SELECT} ORDER BY id ASC"), &[])
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.into_iter().map(|row| map_moon_row(&row)).collect())
    }

    pub async fn moon_by_planet_id(&self, planet_id: i64) -> DbResult<Option<MoonRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                &format!("{MOON_SELECT} AND planet_id = $1::BIGINT"),
                &[&planet_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| map_moon_row(&row)))
    }

    pub async fn moon_by_id(&self, moon_id: i64) -> DbResult<Option<MoonRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(&format!("{MOON_SELECT} AND id = $1::BIGINT"), &[&moon_id])
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| map_moon_row(&row)))
    }
}

fn map_moon_row(row: &tokio_postgres::Row) -> MoonRow {
    MoonRow {
        id: row.get::<_, i64>("id"),
        planet_id: row.get::<_, i64>("planet_id"),
        name: row.get::<_, String>("name"),
        diameter: row.get::<_, i32>("diameter"),
        has_jump_gate: row.get::<_, bool>("has_jump_gate"),
    }
}
