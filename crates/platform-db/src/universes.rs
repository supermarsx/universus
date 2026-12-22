//! Universe records and statistics.

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct UniverseRow {
    pub id: i64,
    pub name: String,
    pub speed: i32,
    pub registration_open: bool,
}

#[derive(Clone)]
pub struct UniverseCreateInput {
    pub name: String,
    pub speed: i32,
    pub registration_open: bool,
}

#[derive(Clone)]
pub struct UniverseUpsert {
    pub id: i64,
    pub name: String,
    pub speed: i32,
    pub registration_open: bool,
}

#[derive(Clone)]
pub struct UniverseStatsRow {
    pub universe_id: i64,
    pub active_players: i64,
    pub occupied_planets: i64,
    pub active_wars: i64,
}

impl Database {
    pub async fn list_universes(&self) -> DbResult<Vec<UniverseRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT id, name, speed, registration_open
                 FROM universes
                 ORDER BY id ASC",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.into_iter().map(|row| map_universe_row(&row)).collect())
    }

    pub async fn get_universe(&self, id: i64) -> DbResult<Option<UniverseRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT id, name, speed, registration_open
                 FROM universes
                 WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| map_universe_row(&row)))
    }

    pub async fn create_universe(&self, input: UniverseCreateInput) -> DbResult<UniverseRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO universes (name, speed, registration_open)
                 VALUES ($1, $2, $3)
                 RETURNING id, name, speed, registration_open",
                &[&input.name, &input.speed, &input.registration_open],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_universe_row(&row))
    }

    pub async fn upsert_universe(&self, input: UniverseUpsert) -> DbResult<UniverseRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "INSERT INTO universes (id, name, speed, registration_open)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (id) DO UPDATE SET
                    name = EXCLUDED.name,
                    speed = EXCLUDED.speed,
                    registration_open = EXCLUDED.registration_open,
                    updated_at = now()
                 RETURNING id, name, speed, registration_open",
                &[
                    &input.id,
                    &input.name,
                    &input.speed,
                    &input.registration_open,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(map_universe_row(&row))
    }

    pub async fn delete_universe(&self, id: i64) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute("DELETE FROM universes WHERE id = $1", &[&id])
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// Counts for one universe. A player is active who logged in within seven
    /// days. Alliances carry no universe yet, so a war counts where the
    /// attacking alliance was founded.
    pub async fn universe_stats(&self, id: i64) -> DbResult<UniverseStatsRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT
                    $1::BIGINT AS universe_id,
                    (SELECT COUNT(*) FROM users
                     WHERE universe_id = $1
                       AND last_login > now() - INTERVAL '7 days') AS active_players,
                    (SELECT COUNT(*) FROM planets
                     WHERE universe_id = $1) AS occupied_planets,
                    (SELECT COUNT(*) FROM alliance_wars AS war
                     JOIN alliances AS alliance ON alliance.id = war.attacker_alliance_id
                     JOIN users AS founder ON founder.id = alliance.founder_id
                     WHERE war.status = 'active'
                       AND founder.universe_id = $1) AS active_wars",
                &[&id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(UniverseStatsRow {
            universe_id: row.get::<_, i64>("universe_id"),
            active_players: row.get::<_, i64>("active_players"),
            occupied_planets: row.get::<_, i64>("occupied_planets"),
            active_wars: row.get::<_, i64>("active_wars"),
        })
    }
}

fn map_universe_row(row: &tokio_postgres::Row) -> UniverseRow {
    UniverseRow {
        id: row.get::<_, i64>("id"),
        name: row.get::<_, String>("name"),
        speed: row.get::<_, i32>("speed"),
        registration_open: row.get::<_, bool>("registration_open"),
    }
}
