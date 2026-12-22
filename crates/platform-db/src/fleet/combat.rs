//! Combat and moon destruction arrivals.

use std::collections::{BTreeMap, HashMap};

use game_combat::{generate_combat_report_with_seed_256, CombatConfig, CombatInput};
use game_moon::{calculate_moon_destruction, MoonDestructionInput};
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::arrival::lock_resolution_target;
use super::notices::insert_notification;
use super::types::{
    derive_phase_seed, location_table_and_id, ArrivalDisposition, ClaimedMission, LocationState,
    DEFENSE_TYPES, SHIP_TYPES,
};
use crate::DbResult;

pub(crate) async fn resolve_combat_arrival(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    destroy_moon: bool,
) -> DbResult<ArrivalDisposition> {
    let target = lock_resolution_target(transaction, mission).await?;
    let attacker_ships = counts_as_i32(&mission.ships)?;
    let defender_ships = counts_as_i32(&target.ships)?;
    let defender_defenses = counts_as_i32(&target.defenses)?;
    let attacker_tech = load_combat_tech(transaction, mission.user_id).await?;
    let defender_tech = load_combat_tech(transaction, target.owner_id).await?;
    let input = CombatInput {
        attacker_ships: attacker_ships.clone(),
        defender_ships: defender_ships.clone(),
        defender_defenses: defender_defenses.clone(),
        attacker_tech,
        defender_tech,
        planet_metal: target.metal,
        planet_crystal: target.crystal,
        planet_deuterium: target.deuterium,
        // The authoritative entry point ignores this compatibility field; the
        // full seed remains out-of-band and is never serialized.
        seed: String::new(),
        universe: mission.universe_id.to_string(),
        max_rounds: None,
    };
    let phase_seed = derive_phase_seed(mission, b"combat");
    let mut report =
        generate_combat_report_with_seed_256(&input, &CombatConfig::default(), &phase_seed);
    let occupied = mission
        .cargo_metal
        .checked_add(mission.cargo_crystal)
        .and_then(|value| value.checked_add(mission.cargo_deuterium))
        .ok_or_else(|| "fleet cargo overflow".to_string())?;
    let mut free = mission.cargo_capacity.saturating_sub(occupied);
    report.result.loot.metal = report.result.loot.metal.min(free).max(0);
    free -= report.result.loot.metal;
    report.result.loot.crystal = report.result.loot.crystal.min(free).max(0);
    free -= report.result.loot.crystal;
    report.result.loot.deuterium = report.result.loot.deuterium.min(free).max(0);

    let attacker_survivors = survivor_counts(&attacker_ships, &report.result.attacker_losses);
    let defender_survivors = survivor_counts(&defender_ships, &report.result.defender_losses);
    let mut defense_survivors = survivor_counts(&defender_defenses, &report.result.defender_losses);
    for (defense, rebuilt) in &report.defense_rebuilt {
        *defense_survivors.entry(defense.clone()).or_insert(0) += i64::from(*rebuilt);
    }
    set_fleet_counts(transaction, mission.id, &attacker_survivors).await?;
    set_location_counts(
        transaction,
        &target,
        &defender_survivors,
        &defense_survivors,
    )
    .await?;

    let remaining_metal = target.metal.saturating_sub(report.result.loot.metal);
    let remaining_crystal = target.crystal.saturating_sub(report.result.loot.crystal);
    let remaining_deuterium = target
        .deuterium
        .saturating_sub(report.result.loot.deuterium);
    set_location_resources(
        transaction,
        &target,
        remaining_metal,
        remaining_crystal,
        remaining_deuterium,
    )
    .await?;
    transaction
        .execute(
            "UPDATE fleets
             SET cargo_metal = cargo_metal + $2,
                 cargo_crystal = cargo_crystal + $3,
                 cargo_deuterium = cargo_deuterium + $4
             WHERE id = $1",
            &[
                &mission.id,
                &report.result.loot.metal,
                &report.result.loot.crystal,
                &report.result.loot.deuterium,
            ],
        )
        .await
        .map_err(|error| error.to_string())?;

    let (debris_metal, debris_crystal) = canonical_combat_debris(
        &report.result.attacker_losses,
        &report.result.defender_losses,
    );
    report.result.debris.metal = debris_metal;
    report.result.debris.crystal = debris_crystal;
    transaction
        .execute(
            "INSERT INTO debris_fields
                (universe_id, galaxy, system, position, metal, crystal, deuterium)
             VALUES ($1, $2, $3, $4, $5, $6, 0)
             ON CONFLICT (universe_id, galaxy, system, position)
             DO UPDATE SET metal = debris_fields.metal + EXCLUDED.metal,
                           crystal = debris_fields.crystal + EXCLUDED.crystal,
                           updated_at = clock_timestamp()",
            &[
                &mission.universe_id,
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
                &debris_metal,
                &debris_crystal,
            ],
        )
        .await
        .map_err(|error| error.to_string())?;
    let report_json = serde_json::to_value(&report).map_err(|error| error.to_string())?;
    let combat_report_id = transaction
        .query_one(
            "INSERT INTO combat_reports
                (attacker_id, defender_id, planet_galaxy, planet_system, planet_position,
                 rounds, winner, attacker_losses, defender_losses,
                 loot_metal, loot_crystal, loot_deuterium, debris_metal, debris_crystal,
                 universe_id, fleet_id, target_kind, target_planet_id, target_moon_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     $10, $11, $12, $13, $14, $15, $16, $17, $18, $19)
             RETURNING id",
            &[
                &mission.user_id,
                &target.owner_id,
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
                &Json(&report.rounds),
                &report.result.winner,
                &Json(&report.result.attacker_losses),
                &Json(&report.result.defender_losses),
                &report.result.loot.metal,
                &report.result.loot.crystal,
                &report.result.loot.deuterium,
                &debris_metal,
                &debris_crystal,
                &mission.universe_id,
                &mission.id,
                &mission.target_kind.as_str(),
                &mission.target_planet_id,
                &mission.target_moon_id,
            ],
        )
        .await
        .map_err(|error| error.to_string())?
        .get::<_, i32>("id");
    insert_notification(
        transaction,
        target.owner_id,
        "fleet_arrived",
        "Combat resolved",
        "A combat at your position has been resolved.",
        4,
        mission.id,
    )
    .await
    .map_err(|error| error.to_string())?;

    let mut fleet_destroyed = attacker_survivors.values().all(|count| *count <= 0);
    let mut moon_result = None;
    if destroy_moon && !fleet_destroyed {
        let moon_id = mission
            .target_moon_id
            .ok_or_else(|| "moon-destruction mission lost its target moon".to_string())?;
        let rip_count = attacker_survivors.get("deathstar").copied().unwrap_or(0);
        let rip_count = i32::try_from(rip_count)
            .map_err(|_| "deathstar survivor count exceeds moon-destruction bounds".to_string())?;
        let moon_seed = u64::from_le_bytes(
            derive_phase_seed(mission, b"moon-destruction")[..8]
                .try_into()
                .map_err(|_| "moon seed derivation failed".to_string())?,
        );
        let outcome = calculate_moon_destruction(
            &MoonDestructionInput {
                attacker_id: i64::from(mission.user_id),
                defender_id: i64::from(target.owner_id),
                moon_id: i64::from(moon_id),
                rip_count,
                moon_diameter: target.moon_diameter.unwrap_or(0),
            },
            moon_seed,
        );
        if outcome.moon_destroyed {
            mark_moon_destroyed(transaction, moon_id).await?;
        }
        if outcome.fleet_destroyed {
            fleet_destroyed = true;
            transaction
                .execute(
                    "UPDATE fleet_mission_ships SET current_count = 0 WHERE fleet_id = $1",
                    &[&mission.id],
                )
                .await
                .map_err(|error| error.to_string())?;
        }
        moon_result = Some(outcome);
    }
    if let Some(group_id) = mission.acs_group_id {
        transaction
            .execute(
                "UPDATE acs_groups SET status = 'arrived'
                 WHERE universe_id = $1 AND id = $2 AND status IN ('forming', 'launched')",
                &[&mission.universe_id, &group_id],
            )
            .await
            .map_err(|error| error.to_string())?;
    }
    let result = serde_json::json!({
        "mission": mission.mission_type.as_str(),
        "combatReportId": combat_report_id,
        "combat": report_json,
        "moonDestruction": moon_result
    });
    if fleet_destroyed {
        Ok(ArrivalDisposition::Destroyed(result))
    } else {
        Ok(ArrivalDisposition::Returning(result))
    }
}

fn counts_as_i32(counts: &BTreeMap<String, i64>) -> DbResult<HashMap<String, i32>> {
    counts
        .iter()
        .map(|(key, count)| {
            i32::try_from(*count)
                .map(|count| (key.clone(), count))
                .map_err(|_| format!("persisted unit count for {key} exceeds combat bounds"))
        })
        .collect()
}

async fn load_combat_tech(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> DbResult<HashMap<String, i32>> {
    let row = transaction
        .query_opt(
            "SELECT weapons_technology, shielding_technology, armor_technology
             FROM research WHERE user_id = $1",
            &[&user_id],
        )
        .await
        .map_err(|error| error.to_string())?;
    let mut tech = HashMap::new();
    if let Some(row) = row {
        tech.insert(
            "weapons_technology".to_string(),
            row.get("weapons_technology"),
        );
        tech.insert(
            "shielding_technology".to_string(),
            row.get("shielding_technology"),
        );
        tech.insert("armor_technology".to_string(), row.get("armor_technology"));
    }
    Ok(tech)
}

fn survivor_counts(
    initial: &HashMap<String, i32>,
    losses: &HashMap<String, i32>,
) -> BTreeMap<String, i64> {
    initial
        .iter()
        .map(|(kind, count)| {
            (
                kind.clone(),
                i64::from((*count - losses.get(kind).copied().unwrap_or(0)).max(0)),
            )
        })
        .collect()
}

async fn set_fleet_counts(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    counts: &BTreeMap<String, i64>,
) -> DbResult<()> {
    for (ship_type, count) in counts {
        transaction
            .execute(
                "UPDATE fleet_mission_ships SET current_count = $3
                 WHERE fleet_id = $1 AND ship_type = $2 AND current_count >= $3",
                &[&fleet_id, ship_type, count],
            )
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

async fn set_location_counts(
    transaction: &Transaction<'_>,
    target: &LocationState,
    ships: &BTreeMap<String, i64>,
    defenses: &BTreeMap<String, i64>,
) -> DbResult<()> {
    let (table, location_id) = location_table_and_id(target).map_err(|error| error.to_string())?;
    for (kind, count) in ships.iter().chain(defenses.iter()) {
        if !SHIP_TYPES.contains(&kind.as_str()) && !DEFENSE_TYPES.contains(&kind.as_str()) {
            return Err("combat returned an unsupported target unit".to_string());
        }
        transaction
            .execute(
                &format!("UPDATE {table} SET {kind} = $2 WHERE id = $1"),
                &[&location_id, count],
            )
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

async fn set_location_resources(
    transaction: &Transaction<'_>,
    target: &LocationState,
    metal: i64,
    crystal: i64,
    deuterium: i64,
) -> DbResult<()> {
    let (table, location_id) = location_table_and_id(target).map_err(|error| error.to_string())?;
    transaction
        .execute(
            &format!("UPDATE {table} SET metal = $2, crystal = $3, deuterium = $4 WHERE id = $1"),
            &[&location_id, &metal, &crystal, &deuterium],
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn canonical_combat_debris(
    attacker_losses: &HashMap<String, i32>,
    defender_losses: &HashMap<String, i32>,
) -> (i64, i64) {
    attacker_losses.iter().chain(defender_losses.iter()).fold(
        (0_i64, 0_i64),
        |(metal, crystal), (kind, count)| {
            let (unit_metal, unit_crystal) = canonical_unit_cost(kind);
            let count = i64::from((*count).max(0));
            (
                metal.saturating_add(unit_metal.saturating_mul(count) * 3 / 10),
                crystal.saturating_add(unit_crystal.saturating_mul(count) * 3 / 10),
            )
        },
    )
}

fn canonical_unit_cost(kind: &str) -> (i64, i64) {
    match kind {
        "small_cargo" => (2_000, 2_000),
        "large_cargo" => (6_000, 6_000),
        "light_fighter" => (3_000, 1_000),
        "heavy_fighter" => (6_000, 4_000),
        "cruiser" => (20_000, 7_000),
        "battleship" => (45_000, 15_000),
        "battlecruiser" => (30_000, 40_000),
        "bomber" => (50_000, 25_000),
        "destroyer" => (60_000, 50_000),
        "deathstar" => (5_000_000, 4_000_000),
        "recycler" => (10_000, 6_000),
        "espionage_probe" => (0, 1_000),
        "colony_ship" => (10_000, 20_000),
        "rocket_launcher" => (2_000, 0),
        "light_laser" => (1_500, 500),
        "heavy_laser" => (6_000, 2_000),
        "gauss_cannon" => (20_000, 15_000),
        "ion_cannon" => (2_000, 6_000),
        "plasma_turret" => (50_000, 50_000),
        "small_shield_dome" => (10_000, 10_000),
        "large_shield_dome" => (50_000, 50_000),
        _ => (0, 0),
    }
}

async fn mark_moon_destroyed(transaction: &Transaction<'_>, moon_id: i32) -> DbResult<()> {
    let zero_units = SHIP_TYPES
        .iter()
        .chain(DEFENSE_TYPES.iter())
        .map(|unit| format!("{unit} = 0"))
        .collect::<Vec<_>>()
        .join(", ");
    transaction
        .execute(
            &format!(
                "UPDATE moons SET destroyed_at = clock_timestamp(), metal = 0, crystal = 0,
                                  deuterium = 0, {zero_units}
                 WHERE id = $1 AND destroyed_at IS NULL"
            ),
            &[&moon_id],
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}
