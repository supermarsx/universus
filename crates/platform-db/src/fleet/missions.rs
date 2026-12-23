//! Schema readiness and mission reads.

use std::collections::{BTreeMap, HashMap};

use super::types::{parse_optional_i32, FleetMissionEventRow, FleetMissionRow};
use crate::{older_than, Database, DbResult};

impl Database {
    pub async fn fleet_repository_ready(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT
                    to_regclass('public.fleet_mission_ships') IS NOT NULL
                    AND to_regclass('public.fleet_mission_events') IS NOT NULL
                    AND to_regclass('public.idx_fleets_universe_command') IS NOT NULL
                    AND to_regclass('public.idx_fleets_due_phase') IS NOT NULL
                    AND EXISTS (
                        SELECT 1 FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'fleets'
                          AND column_name = 'request_fingerprint'
                    ) AS ready",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        if row.get::<_, bool>("ready") {
            Ok(())
        } else {
            Err("durable fleet schema is incomplete; run ordered database migrations".to_string())
        }
    }

    /// Fleets under way, the latest launch first (FLT-023). Finished ones are in
    /// [`Database::past_fleet_missions_for_user`].
    pub async fn fleet_missions_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
    ) -> DbResult<Vec<FleetMissionRow>> {
        let Some(user_id) = parse_optional_i32(user_id) else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                &format!(
                    "{} WHERE universe_id = $1 AND user_id = $2
                       AND status IN ('outbound', 'holding', 'returning')
                     ORDER BY departed_at DESC, fleets.id DESC",
                    fleet_select_sql()
                ),
                &[&universe_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        map_fleet_rows(&client, &rows, Crew::Aboard).await
    }

    /// Finished flights, the latest launch first, with the ships that were sent.
    /// `before` is the id of the last one already seen. (`id` alone would name the
    /// text in the select list.)
    pub async fn past_fleet_missions_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        before: Option<i32>,
        limit: i64,
    ) -> DbResult<Vec<FleetMissionRow>> {
        let Some(user_id) = parse_optional_i32(user_id) else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                &format!(
                    "{} WHERE universe_id = $1 AND user_id = $2
                       AND status IN ('completed', 'destroyed')
                       AND {older}
                     ORDER BY fleets.departed_at DESC, fleets.id DESC LIMIT $4",
                    fleet_select_sql(),
                    older = older_than("fleets", "fleets.", "departed_at", "$3::INTEGER")
                ),
                &[&universe_id, &user_id, &before, &limit],
            )
            .await
            .map_err(|error| error.to_string())?;
        map_fleet_rows(&client, &rows, Crew::Launched).await
    }

    pub async fn fleet_mission_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        fleet_id: &str,
    ) -> DbResult<Option<FleetMissionRow>> {
        let (Some(user_id), Some(fleet_id)) =
            (parse_optional_i32(user_id), parse_optional_i32(fleet_id))
        else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                &format!(
                    "{} WHERE universe_id = $1 AND user_id = $2 AND id = $3",
                    fleet_select_sql()
                ),
                &[&universe_id, &user_id, &fleet_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        match row {
            Some(row) => Ok(map_fleet_rows(&client, &[row], Crew::Aboard).await?.pop()),
            None => Ok(None),
        }
    }

    pub async fn fleet_mission_events_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        fleet_id: &str,
    ) -> DbResult<Vec<FleetMissionEventRow>> {
        let (Some(user_id), Some(fleet_id)) =
            (parse_optional_i32(user_id), parse_optional_i32(fleet_id))
        else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT event.sequence, event.event_key, event.event_type,
                        event.phase_generation,
                        event.actor_user_id::TEXT AS actor_user_id,
                        event.payload,
                        EXTRACT(EPOCH FROM event.occurred_at)::BIGINT AS occurred_at_unix
                 FROM fleet_mission_events AS event
                 JOIN fleets AS fleet
                   ON fleet.universe_id = event.universe_id AND fleet.id = event.fleet_id
                 WHERE event.universe_id = $1 AND event.fleet_id = $2 AND fleet.user_id = $3
                 ORDER BY event.sequence",
                &[&universe_id, &fleet_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .iter()
            .map(|row| FleetMissionEventRow {
                sequence: row.get("sequence"),
                event_key: row.get("event_key"),
                event_type: row.get("event_type"),
                phase_generation: row.get("phase_generation"),
                actor_user_id: row.get("actor_user_id"),
                payload: row.get("payload"),
                occurred_at_unix: row.get("occurred_at_unix"),
            })
            .collect())
    }
}

fn fleet_select_sql() -> &'static str {
    "SELECT id::TEXT AS id, universe_id, user_id::TEXT AS user_id, command_id,
            mission_type, status, origin_kind, origin_planet_id::TEXT AS origin_planet_id,
            origin_moon_id::TEXT AS origin_moon_id,
            origin_galaxy, origin_system, origin_position,
            target_kind, target_planet_id::TEXT AS target_planet_id,
            target_moon_id::TEXT AS target_moon_id,
            target_galaxy, target_system, target_position, acs_group_id,
            EXTRACT(EPOCH FROM departed_at)::BIGINT AS departed_at_unix,
            EXTRACT(EPOCH FROM arrives_at)::BIGINT AS arrives_at_unix,
            EXTRACT(EPOCH FROM returns_at)::BIGINT AS returns_at_unix,
            EXTRACT(EPOCH FROM phase_due_at)::BIGINT AS phase_due_at_unix,
            distance, fleet_speed, duration_seconds, hold_seconds,
            movement_fuel_consumed, holding_fuel_consumed, fuel_consumed, cargo_capacity,
            applied_universe_speed, applied_speed_percent,
            applied_fuel_multiplier_milli, applied_cargo_multiplier_milli,
            cargo_metal, cargo_crystal, cargo_deuterium,
            CASE WHEN recalled_at IS NULL THEN NULL
                 ELSE EXTRACT(EPOCH FROM recalled_at)::BIGINT END AS recalled_at_unix,
            CASE WHEN arrival_resolved_at IS NULL THEN NULL
                 ELSE EXTRACT(EPOCH FROM arrival_resolved_at)::BIGINT END AS arrival_resolved_at_unix,
            CASE WHEN hold_resolved_at IS NULL THEN NULL
                 ELSE EXTRACT(EPOCH FROM hold_resolved_at)::BIGINT END AS hold_resolved_at_unix,
            CASE WHEN return_resolved_at IS NULL THEN NULL
                 ELSE EXTRACT(EPOCH FROM return_resolved_at)::BIGINT END AS return_resolved_at_unix,
            CASE WHEN terminal_at IS NULL THEN NULL
                 ELSE EXTRACT(EPOCH FROM terminal_at)::BIGINT END AS terminal_at_unix,
            result
     FROM fleets"
}

/// Which ships of a fleet to count.
enum Crew {
    /// Those it has now: none after its landing.
    Aboard,
    Launched,
}

/// The ships of all these fleets are read at once.
async fn map_fleet_rows(
    client: &deadpool_postgres::Client,
    rows: &[tokio_postgres::Row],
    crew: Crew,
) -> DbResult<Vec<FleetMissionRow>> {
    let ids = rows
        .iter()
        .map(|row| {
            row.get::<_, String>("id")
                .parse::<i32>()
                .map_err(|_| "invalid fleet id".to_string())
        })
        .collect::<DbResult<Vec<_>>>()?;
    let count = match crew {
        Crew::Aboard => "current_count",
        Crew::Launched => "initial_count",
    };
    let mut ships = HashMap::<i32, BTreeMap<String, i64>>::new();
    for ship in client
        .query(
            "SELECT fleet_id, ship_type, current_count, initial_count
             FROM fleet_mission_ships WHERE fleet_id = ANY($1)",
            &[&ids],
        )
        .await
        .map_err(|error| error.to_string())?
    {
        ships
            .entry(ship.get("fleet_id"))
            .or_default()
            .insert(ship.get("ship_type"), ship.get(count));
    }
    Ok(rows
        .iter()
        .zip(ids)
        .map(|(row, id)| map_fleet_row(row, ships.remove(&id).unwrap_or_default()))
        .collect())
}

fn map_fleet_row(row: &tokio_postgres::Row, ships: BTreeMap<String, i64>) -> FleetMissionRow {
    FleetMissionRow {
        id: row.get("id"),
        universe_id: row.get("universe_id"),
        user_id: row.get("user_id"),
        command_id: row.get("command_id"),
        mission_type: row.get("mission_type"),
        status: row.get("status"),
        origin_kind: row.get("origin_kind"),
        origin_planet_id: row.get("origin_planet_id"),
        origin_moon_id: row.get("origin_moon_id"),
        origin_galaxy: row.get("origin_galaxy"),
        origin_system: row.get("origin_system"),
        origin_position: row.get("origin_position"),
        target_kind: row.get("target_kind"),
        target_planet_id: row.get("target_planet_id"),
        target_moon_id: row.get("target_moon_id"),
        target_galaxy: row.get("target_galaxy"),
        target_system: row.get("target_system"),
        target_position: row.get("target_position"),
        acs_group_id: row.get("acs_group_id"),
        departed_at_unix: row.get("departed_at_unix"),
        arrives_at_unix: row.get("arrives_at_unix"),
        returns_at_unix: row.get("returns_at_unix"),
        phase_due_at_unix: row.get("phase_due_at_unix"),
        distance: row.get("distance"),
        fleet_speed: row.get("fleet_speed"),
        duration_seconds: row.get("duration_seconds"),
        hold_seconds: row.get("hold_seconds"),
        movement_fuel_consumed: row.get("movement_fuel_consumed"),
        holding_fuel_consumed: row.get("holding_fuel_consumed"),
        fuel_consumed: row.get("fuel_consumed"),
        cargo_capacity: row.get("cargo_capacity"),
        applied_universe_speed: row.get("applied_universe_speed"),
        applied_speed_percent: row.get("applied_speed_percent"),
        applied_fuel_multiplier_milli: row.get("applied_fuel_multiplier_milli"),
        applied_cargo_multiplier_milli: row.get("applied_cargo_multiplier_milli"),
        cargo_metal: row.get("cargo_metal"),
        cargo_crystal: row.get("cargo_crystal"),
        cargo_deuterium: row.get("cargo_deuterium"),
        recalled_at_unix: row.get("recalled_at_unix"),
        arrival_resolved_at_unix: row.get("arrival_resolved_at_unix"),
        hold_resolved_at_unix: row.get("hold_resolved_at_unix"),
        return_resolved_at_unix: row.get("return_resolved_at_unix"),
        terminal_at_unix: row.get("terminal_at_unix"),
        result: row.get("result"),
        ships,
    }
}
