//! Combat and moon destruction arrivals.

use std::collections::{BTreeMap, HashMap};

use game_combat::{try_generate_combat_report_with_seed_256, CombatConfig, CombatInput};
use game_moon::{calculate_moon_destruction, MoonDestructionInput};
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::arrival::lock_resolution_target;
use super::notices::{notify_player, Notice, NoticeSubject};
use super::types::{
    db_error_text, derive_phase_seed, location_table_and_id, mission_target_json,
    ArrivalDisposition, ClaimedMission, LocationState, DEFENSE_TYPES, SHIP_TYPES,
};
use crate::DbResult;

/// What the rest of this file needs to know about a battle.
struct Battle {
    winner: String,
    rounds: serde_json::Value,
    attacker_losses: HashMap<String, i32>,
    defender_losses: HashMap<String, i32>,
    defense_rebuilt: HashMap<String, i32>,
    loot_metal: i64,
    loot_crystal: i64,
    loot_deuterium: i64,
}

/// The only call into the combat engine. Another engine replaces this body.
fn fight(
    mission: &ClaimedMission,
    target: &LocationState,
    attacker_tech: &HashMap<String, i32>,
    defender_tech: &HashMap<String, i32>,
    seed: &[u8; 32],
) -> DbResult<Battle> {
    let input = CombatInput {
        attacker_ships: counts_as_i32(&mission.ships)?,
        defender_ships: counts_as_i32(&target.ships)?,
        defender_defenses: counts_as_i32(&target.defenses)?,
        attacker_tech: attacker_tech.clone(),
        defender_tech: defender_tech.clone(),
        planet_metal: target.metal,
        planet_crystal: target.crystal,
        planet_deuterium: target.deuterium,
        // The authoritative entry point ignores this compatibility field; the
        // full seed remains out-of-band and is never serialized.
        seed: String::new(),
        universe: mission.universe_id.to_string(),
        max_rounds: None,
    };
    let report = try_generate_combat_report_with_seed_256(&input, &CombatConfig::default(), seed)
        .map_err(|error| error.to_string())?;
    Ok(Battle {
        winner: report.result.winner,
        rounds: serde_json::to_value(&report.rounds).map_err(|error| error.to_string())?,
        attacker_losses: report.result.attacker_losses,
        defender_losses: report.result.defender_losses,
        defense_rebuilt: report.defense_rebuilt,
        loot_metal: report.result.loot.metal,
        loot_crystal: report.result.loot.crystal,
        loot_deuterium: report.result.loot.deuterium,
    })
}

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
    let battle_seed = derive_phase_seed(mission, b"combat");
    let mut battle = fight(
        mission,
        &target,
        &attacker_tech,
        &defender_tech,
        &battle_seed,
    )?;
    let occupied = mission
        .cargo_metal
        .checked_add(mission.cargo_crystal)
        .and_then(|value| value.checked_add(mission.cargo_deuterium))
        .ok_or_else(|| "fleet cargo overflow".to_string())?;
    let mut free = mission.cargo_capacity.saturating_sub(occupied);
    battle.loot_metal = battle.loot_metal.min(free).max(0);
    free -= battle.loot_metal;
    battle.loot_crystal = battle.loot_crystal.min(free).max(0);
    free -= battle.loot_crystal;
    battle.loot_deuterium = battle.loot_deuterium.min(free).max(0);

    let attacker_survivors = survivor_counts(&attacker_ships, &battle.attacker_losses);
    let defender_survivors = survivor_counts(&defender_ships, &battle.defender_losses);
    let mut defense_survivors = survivor_counts(&defender_defenses, &battle.defender_losses);
    for (defense, rebuilt) in &battle.defense_rebuilt {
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
    set_location_resources(
        transaction,
        &target,
        target.metal.saturating_sub(battle.loot_metal),
        target.crystal.saturating_sub(battle.loot_crystal),
        target.deuterium.saturating_sub(battle.loot_deuterium),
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
                &battle.loot_metal,
                &battle.loot_crystal,
                &battle.loot_deuterium,
            ],
        )
        .await
        .map_err(db_error_text)?;

    let (debris_metal, debris_crystal) =
        canonical_combat_debris(&battle.attacker_losses, &battle.defender_losses);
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
        .map_err(db_error_text)?;

    let mut fleet_destroyed = attacker_survivors.values().all(|count| *count <= 0);
    let mut moon_destruction = None;
    if destroy_moon && !fleet_destroyed {
        let deathstars = attacker_survivors.get("deathstar").copied().unwrap_or(0);
        let attempt = attempt_moon_destruction(transaction, mission, &target, deathstars).await?;
        fleet_destroyed = attempt.fleet_destroyed;
        moon_destruction = Some(serde_json::json!({
            "deathstars": deathstars,
            "destroyChancePercent": attempt.moon_destruction_chance,
            "lossChancePercent": attempt.fleet_destruction_chance,
            "moonDestroyed": attempt.moon_destroyed,
            "fleetDestroyed": attempt.fleet_destroyed
        }));
    }

    let present = |counts: &HashMap<String, i32>| {
        counts
            .iter()
            .filter(|(_, count)| **count > 0)
            .map(|(unit, count)| (unit.clone(), *count))
            .collect::<BTreeMap<_, _>>()
    };
    let mut defender_forces = present(&defender_ships);
    defender_forces.extend(present(&defender_defenses));
    let report_id = transaction
        .query_one(
            "INSERT INTO combat_reports
                (attacker_id, defender_id, planet_galaxy, planet_system, planet_position,
                 rounds, winner, attacker_losses, defender_losses,
                 loot_metal, loot_crystal, loot_deuterium, debris_metal, debris_crystal,
                 universe_id, fleet_id, target_kind, target_planet_id, target_moon_id,
                 attacker_forces, defender_forces, attacker_technology, defender_technology,
                 defense_rebuilt, moon_destruction, battle_seed)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     $10, $11, $12, $13, $14, $15, $16, $17, $18, $19,
                     $20, $21, $22, $23, $24, $25, $26)
             RETURNING id",
            &[
                &mission.user_id,
                &target.owner_id,
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
                &battle.rounds,
                &battle.winner,
                &Json(present(&battle.attacker_losses)),
                &Json(present(&battle.defender_losses)),
                &battle.loot_metal,
                &battle.loot_crystal,
                &battle.loot_deuterium,
                &debris_metal,
                &debris_crystal,
                &mission.universe_id,
                &mission.id,
                &mission.target_kind.as_str(),
                &mission.target_planet_id,
                &mission.target_moon_id,
                &Json(present(&attacker_ships)),
                &Json(defender_forces),
                &Json(&attacker_tech),
                &Json(&defender_tech),
                &Json(present(&battle.defense_rebuilt)),
                &moon_destruction,
                &&battle_seed[..],
            ],
        )
        .await
        .map_err(db_error_text)?
        .get::<_, i32>("id");
    for (user_id, role) in [(mission.user_id, "attacker"), (target.owner_id, "defender")] {
        notify_player(
            transaction,
            Notice {
                user_id,
                kind: "combat_report",
                title: "Battle report",
                message: "A battle has been fought. The report is ready.",
                priority: 3,
                subject: NoticeSubject::CombatReport(report_id),
                metadata: serde_json::json!({
                    "event": "combat_report",
                    "combatReportId": report_id,
                    "role": role,
                    "winner": battle.winner,
                    "target": mission_target_json(mission)
                }),
            },
        )
        .await
        .map_err(|error| error.to_string())?;
    }
    if let Some(group_id) = mission.acs_group_id {
        transaction
            .execute(
                "UPDATE acs_groups SET status = 'arrived'
                 WHERE universe_id = $1 AND id = $2 AND status IN ('forming', 'launched')",
                &[&mission.universe_id, &group_id],
            )
            .await
            .map_err(db_error_text)?;
    }
    // The battle itself is in the report; the timeline only points to it.
    let result = serde_json::json!({
        "mission": mission.mission_type.as_str(),
        "combatReportId": report_id,
        "winner": battle.winner,
        "loot": {
            "metal": battle.loot_metal,
            "crystal": battle.loot_crystal,
            "deuterium": battle.loot_deuterium
        },
        "moonDestruction": moon_destruction
    });
    if fleet_destroyed {
        Ok(ArrivalDisposition::Destroyed(result))
    } else {
        Ok(ArrivalDisposition::Returning(result))
    }
}

async fn attempt_moon_destruction(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    target: &LocationState,
    deathstars: i64,
) -> DbResult<game_moon::MoonDestructionResult> {
    let moon_id = mission
        .target_moon_id
        .ok_or_else(|| "moon-destruction mission lost its target moon".to_string())?;
    let rip_count = i32::try_from(deathstars)
        .map_err(|_| "deathstar survivor count exceeds moon-destruction bounds".to_string())?;
    let mut moon_seed = [0_u8; 8];
    moon_seed.copy_from_slice(&derive_phase_seed(mission, b"moon-destruction")[..8]);
    let outcome = calculate_moon_destruction(
        &MoonDestructionInput {
            attacker_id: i64::from(mission.user_id),
            defender_id: i64::from(target.owner_id),
            moon_id: i64::from(moon_id),
            rip_count,
            moon_diameter: target.moon_diameter.unwrap_or(0),
        },
        u64::from_le_bytes(moon_seed),
    );
    if outcome.moon_destroyed {
        mark_moon_destroyed(transaction, moon_id).await?;
    }
    if outcome.fleet_destroyed {
        transaction
            .execute(
                "UPDATE fleet_mission_ships SET current_count = 0 WHERE fleet_id = $1",
                &[&mission.id],
            )
            .await
            .map_err(db_error_text)?;
    }
    Ok(outcome)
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
        .map_err(db_error_text)?;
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
            .map_err(db_error_text)?;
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
                // Ship columns are BIGINT, defence columns INTEGER.
                &format!("UPDATE {table} SET {kind} = $2::BIGINT WHERE id = $1"),
                &[&location_id, count],
            )
            .await
            .map_err(db_error_text)?;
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
        .map_err(db_error_text)?;
    Ok(())
}

fn canonical_combat_debris(
    attacker_losses: &HashMap<String, i32>,
    defender_losses: &HashMap<String, i32>,
) -> (i64, i64) {
    attacker_losses.iter().chain(defender_losses.iter()).fold(
        (0_i64, 0_i64),
        |(metal, crystal), (kind, count)| {
            let Ok(spec) = game_economy::unit_spec(kind) else {
                return (metal, crystal);
            };
            if !spec.leaves_debris() {
                return (metal, crystal);
            }
            let (unit_metal, unit_crystal) = (spec.cost.metal, spec.cost.crystal);
            let count = i64::from((*count).max(0));
            (
                metal.saturating_add(unit_metal.saturating_mul(count) * 3 / 10),
                crystal.saturating_add(unit_crystal.saturating_mul(count) * 3 / 10),
            )
        },
    )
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
        .map_err(db_error_text)?;
    Ok(())
}
