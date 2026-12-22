//! Combat and moon destruction arrivals (section 8 of the game rules, sections
//! 2 and 5 of the moon mechanics).

use std::collections::BTreeMap;

use game_combat::{
    basis_points, resolve_battle, strength_multiplier_milli, Battle, BattleOutcome, BattleReport,
    CombatError, CombatRules, CombatTechnology, Combatant, CombatantReport, Debris, PlanetStock,
    UnitOutcome,
};
use game_economy::Unit;
use game_fleet::FleetTargetKind;
use game_moon::mechanics::{moon_chance_percent, resolve_destruction, roll_moon, MoonRules};
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::arrival::{set_fleet_cargo, take_points};
use super::notices::{notify_player, Notice, NoticeSubject};
use super::types::{
    cargo_that_fits, db_error_text, derive_phase_seed, hold_of, location_table_and_id,
    mission_target_json, short_phase_seed, ArrivalDisposition, ClaimedMission, LocationState,
    DEFENSE_TYPES, SHIP_TYPES, SOLAR_SATELLITE,
};
use crate::{
    load_balance_settings, record_alliance_war_battle, save_ships_in_dock, CombatSettings, DbResult,
};

type Losses = BTreeMap<Unit, i64>;

pub(crate) async fn resolve_combat_arrival(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    target: &LocationState,
    destroy_moon: bool,
) -> DbResult<ArrivalDisposition> {
    // One snapshot for the whole battle, and stored with it.
    let settings = load_balance_settings(transaction)
        .await
        .map_err(|error| error.to_string())?;
    let rules = combat_rules(&settings.combat).map_err(|error| error.to_string())?;
    let battle = Battle {
        attackers: vec![attacking_fleet(transaction, mission).await?],
        defenders: vec![garrison(transaction, target).await?],
        stock: PlanetStock {
            metal: target.metal,
            crystal: target.crystal,
            deuterium: target.deuterium,
        },
    };
    let battle_seed = derive_phase_seed(mission, b"combat");
    let report =
        resolve_battle(&battle, &rules, &battle_seed).map_err(|error| error.to_string())?;
    let (Some(attacker), Some(defender)) = (report.attackers.first(), report.defenders.first())
    else {
        return Err("battle report lacks a side".to_string());
    };

    set_fleet_survivors(transaction, mission.id, attacker).await?;
    set_location_after_battle(transaction, target, defender, &report).await?;
    // Ships that the space dock keeps do not become debris (BLD-011).
    let saved = match mission.target_kind {
        FleetTargetKind::Planet => {
            let lost = losses(defender, |unit| unit.lost)
                .into_iter()
                .collect::<Vec<_>>();
            save_ships_in_dock(transaction, target.planet_id, &lost)
                .await
                .map_err(|error| format!("space dock: {error:?}"))?
        }
        _ => Vec::new(),
    };
    let debris = report.debris_without(&saved, &rules);
    add_debris(transaction, mission, &debris).await?;

    // Units rebuilt for free were not lost for good.
    let mut attacker_losses = losses(attacker, |unit| unit.lost);
    let mut defender_losses = losses(defender, |unit| unit.lost - unit.rebuilt);
    let mut survivors = attacker
        .units
        .iter()
        .map(|(unit, outcome)| (unit.key().to_string(), outcome.survived))
        .collect::<BTreeMap<_, _>>();

    let moon_creation = match mission.target_kind {
        FleetTargetKind::Planet => {
            roll_for_moon(transaction, mission, target, &debris, &settings.moon).await?
        }
        _ => None,
    };
    let deathstars = survivors
        .get(Unit::Deathstar.key())
        .copied()
        .unwrap_or_default();
    let mut moon_destruction = None;
    if destroy_moon && report.outcome == BattleOutcome::Attacker && deathstars > 0 {
        let moon_id = target
            .moon_id
            .ok_or_else(|| "moon-destruction mission lost its target moon".to_string())?;
        let diameter = target
            .moon_diameter
            .ok_or_else(|| "target moon has no diameter".to_string())?;
        let attempt = resolve_destruction(
            deathstars,
            diameter,
            short_phase_seed(mission, b"moon-destruction"),
            &settings.moon,
        );
        if attempt.moon_destroyed {
            mark_moon_destroyed(transaction, moon_id).await?;
            // Whatever still stood on the moon goes down with it.
            for (unit, outcome) in &defender.units {
                *defender_losses.entry(*unit).or_default() += outcome.survived + outcome.rebuilt;
            }
        }
        if attempt.deathstars_lost > 0 {
            survivors.insert(
                Unit::Deathstar.key().to_string(),
                deathstars - attempt.deathstars_lost,
            );
            *attacker_losses.entry(Unit::Deathstar).or_default() += attempt.deathstars_lost;
            set_fleet_count(
                transaction,
                mission.id,
                Unit::Deathstar,
                deathstars - attempt.deathstars_lost,
            )
            .await?;
        }
        moon_destruction = Some(serde_json::json!({
            "deathstars": deathstars,
            "deathstarsLost": attempt.deathstars_lost,
            "destroyChancePercent": attempt.destroy_chance_percent,
            "lossChancePercent": attempt.loss_chance_percent,
            "moonDestroyed": attempt.moon_destroyed,
            "fleetDestroyed": survivors.values().all(|count| *count == 0)
        }));
    }

    // Cargo goes down with the ships that carried it, first in the battle and
    // then with deathstars lost at the moon.
    let loaded = [
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    ];
    let [metal, crystal, deuterium] = cargo_that_fits(loaded, attacker.cargo_capacity);
    let cargo = [
        metal + report.loot.metal,
        crystal + report.loot.crystal,
        deuterium + report.loot.deuterium,
    ];
    set_fleet_cargo(
        transaction,
        mission.id,
        cargo_that_fits(cargo, hold_of(mission, &survivors)?),
    )
    .await?;

    let winner = match report.outcome {
        BattleOutcome::Attacker => "attacker",
        BattleOutcome::Defender => "defender",
        BattleOutcome::Draw => "draw",
    };
    let report_id = store_report(
        transaction,
        mission,
        target,
        BattleRecord {
            battle: &battle,
            rules: &rules,
            moon_rules: &settings.moon,
            seed: &battle_seed,
            report: &report,
            debris: &debris,
            saved_in_dock: &saved,
            attacker,
            defender,
            winner,
            moon_creation: &moon_creation,
            moon_destruction: &moon_destruction,
        },
    )
    .await?;

    let mut scores = [
        (
            mission.user_id,
            attacker_losses.into_iter().collect::<Vec<_>>(),
        ),
        (target.owner_id, defender_losses.into_iter().collect()),
    ];
    record_alliance_war_battle(
        transaction,
        report_id,
        mission.user_id,
        target.owner_id,
        &scores[0].1,
        &scores[1].1,
    )
    .await
    .map_err(|error| error.to_string())?;
    // Several players: always in the order of their ids.
    scores.sort_by_key(|(user_id, _)| *user_id);
    for (user_id, lost) in &scores {
        take_points(transaction, *user_id, lost).await?;
    }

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
                    "winner": winner,
                    "target": mission_target_json(mission),
                    "moonCreation": moon_creation,
                    "moonDestruction": moon_destruction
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
        "winner": winner,
        "loot": report.loot,
        "moonCreation": moon_creation,
        "moonDestruction": moon_destruction
    });
    if survivors.values().all(|count| *count == 0) {
        Ok(ArrivalDisposition::Destroyed(result))
    } else {
        Ok(ArrivalDisposition::Returning(result))
    }
}

fn combat_rules(settings: &CombatSettings) -> Result<CombatRules, CombatError> {
    let debris_share = basis_points(settings.debris_fraction)?;
    Ok(CombatRules {
        max_rounds: u32::try_from(settings.max_rounds)
            .map_err(|_| CombatError::InvalidSetting("max_rounds"))?,
        rapid_fire: settings.rapid_fire_enabled,
        loot_share: basis_points(settings.loot_fraction)?,
        debris_metal_share: debris_share,
        debris_crystal_share: debris_share,
        defence_rebuild_chance: basis_points(settings.defense_rebuild_chance)?,
        weapon_multiplier_milli: strength_multiplier_milli(settings.damage_multiplier)?,
        shield_multiplier_milli: strength_multiplier_milli(settings.shield_multiplier)?,
        hull_multiplier_milli: strength_multiplier_milli(settings.hull_multiplier)?,
    })
}

async fn attacking_fleet(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<Combatant> {
    let cargo_loaded = mission
        .cargo_metal
        .checked_add(mission.cargo_crystal)
        .and_then(|value| value.checked_add(mission.cargo_deuterium))
        .ok_or_else(|| "fleet cargo overflow".to_string())?;
    let mut fleet = Combatant::from_names(
        combat_technology(transaction, mission.user_id).await?,
        present(&mission.ships),
        cargo_loaded,
    )
    .map_err(|error| error.to_string())?;
    fleet.cargo_multiplier_milli = u32::try_from(mission.cargo_multiplier_milli)
        .map_err(|_| "persisted cargo multiplier is negative".to_string())?;
    Ok(fleet)
}

/// Ships at rest, satellites and defences of the target.
async fn garrison(transaction: &Transaction<'_>, target: &LocationState) -> DbResult<Combatant> {
    let satellites = BTreeMap::from([(SOLAR_SATELLITE.to_string(), target.solar_satellites)]);
    Combatant::from_names(
        combat_technology(transaction, target.owner_id).await?,
        present(&target.ships)
            .chain(present(&target.defenses))
            .chain(present(&satellites)),
        0,
    )
    .map_err(|error| error.to_string())
}

/// Units there are any of. A negative count is passed on, to be refused.
fn present(units: &BTreeMap<String, i64>) -> impl Iterator<Item = (&str, i64)> {
    units
        .iter()
        .filter(|(_, count)| **count != 0)
        .map(|(name, count)| (name.as_str(), *count))
}

/// A player without a research row has no research.
async fn combat_technology(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> DbResult<CombatTechnology> {
    let row = transaction
        .query_opt(
            "SELECT weapons_technology, shielding_technology, armor_technology
             FROM research WHERE user_id = $1",
            &[&user_id],
        )
        .await
        .map_err(db_error_text)?;
    Ok(
        row.map_or_else(CombatTechnology::default, |row| CombatTechnology {
            weapons: row.get("weapons_technology"),
            shielding: row.get("shielding_technology"),
            armour: row.get("armor_technology"),
        }),
    )
}

fn losses(side: &CombatantReport, count: impl Fn(&UnitOutcome) -> i64) -> Losses {
    side.units
        .iter()
        .map(|(unit, outcome)| (*unit, count(outcome)))
        .collect()
}

async fn set_fleet_survivors(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    fleet: &CombatantReport,
) -> DbResult<()> {
    for (unit, outcome) in fleet.units.iter().filter(|(_, outcome)| outcome.lost > 0) {
        set_fleet_count(transaction, fleet_id, *unit, outcome.survived).await?;
    }
    Ok(())
}

async fn set_fleet_count(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    unit: Unit,
    count: i64,
) -> DbResult<()> {
    let changed = transaction
        .execute(
            "UPDATE fleet_mission_ships SET current_count = $3
             WHERE fleet_id = $1 AND ship_type = $2 AND current_count >= $3",
            &[&fleet_id, &unit.key(), &count],
        )
        .await
        .map_err(db_error_text)?;
    if changed == 1 {
        Ok(())
    } else {
        Err(format!("fleet has fewer {unit} than survived the battle"))
    }
}

async fn set_location_after_battle(
    transaction: &Transaction<'_>,
    target: &LocationState,
    defender: &CombatantReport,
    report: &BattleReport,
) -> DbResult<()> {
    let (table, location_id) = location_table_and_id(target).map_err(|error| error.to_string())?;
    let updated = transaction
        .execute(
            &format!(
                "UPDATE {table} SET metal = metal - $2, crystal = crystal - $3,
                                    deuterium = deuterium - $4 WHERE id = $1"
            ),
            &[
                &location_id,
                &report.loot.metal,
                &report.loot.crystal,
                &report.loot.deuterium,
            ],
        )
        .await
        .map_err(db_error_text)?;
    if updated != 1 {
        return Err("battle location disappeared during resolution".to_string());
    }
    let counts = defender
        .units
        .iter()
        .filter(|(_, outcome)| outcome.lost > 0)
        .map(|(unit, outcome)| format!("{} = {}", unit.key(), outcome.survived + outcome.rebuilt))
        .collect::<Vec<_>>()
        .join(", ");
    if !counts.is_empty() {
        transaction
            .execute(
                &format!("UPDATE {table} SET {counts} WHERE id = $1"),
                &[&location_id],
            )
            .await
            .map_err(db_error_text)?;
    }
    Ok(())
}

async fn add_debris(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    debris: &Debris,
) -> DbResult<()> {
    if debris.metal == 0 && debris.crystal == 0 {
        return Ok(());
    }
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
                &debris.metal,
                &debris.crystal,
            ],
        )
        .await
        .map(|_| ())
        .map_err(db_error_text)
}

/// MOO-001 to MOO-005: one roll from this battle's own debris, unless the
/// planet already has a moon.
async fn roll_for_moon(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    target: &LocationState,
    debris: &Debris,
    rules: &MoonRules,
) -> DbResult<Option<serde_json::Value>> {
    let has_moon = transaction
        .query_opt(
            "SELECT id FROM moons WHERE planet_id = $1 AND destroyed_at IS NULL",
            &[&target.planet_id],
        )
        .await
        .map_err(db_error_text)?
        .is_some();
    if has_moon {
        return Ok(None);
    }
    let chance = moon_chance_percent(debris.metal, debris.crystal, rules);
    let Some(moon) = roll_moon(
        debris.metal,
        debris.crystal,
        short_phase_seed(mission, b"moon-creation"),
        rules,
    ) else {
        return Ok(Some(
            serde_json::json!({"chancePercent": chance, "created": false}),
        ));
    };
    let moon_id = transaction
        .query_one(
            "INSERT INTO moons
                (planet_id, user_id, universe_id, name, diameter, total_fields)
             VALUES ($1, $2, $3, 'Moon', $4, $5)
             RETURNING id",
            &[
                &target.planet_id,
                &target.owner_id,
                &mission.universe_id,
                &moon.diameter,
                &moon.fields,
            ],
        )
        .await
        .map_err(db_error_text)?
        .get::<_, i32>("id");
    Ok(Some(serde_json::json!({
        "chancePercent": chance,
        "created": true,
        "moonId": moon_id,
        "diameter": moon.diameter
    })))
}

struct BattleRecord<'a> {
    battle: &'a Battle,
    rules: &'a CombatRules,
    moon_rules: &'a MoonRules,
    seed: &'a [u8; 32],
    report: &'a BattleReport,
    debris: &'a Debris,
    saved_in_dock: &'a [(Unit, i64)],
    attacker: &'a CombatantReport,
    defender: &'a CombatantReport,
    winner: &'a str,
    moon_creation: &'a Option<serde_json::Value>,
    moon_destruction: &'a Option<serde_json::Value>,
}

async fn store_report(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    target: &LocationState,
    record: BattleRecord<'_>,
) -> DbResult<i32> {
    let counted = |side: &CombatantReport, count: fn(&UnitOutcome) -> i64| {
        let mut counts = losses(side, count);
        counts.retain(|_, count| *count > 0);
        Json(counts)
    };
    let technology = |side: &CombatantReport| {
        Json(serde_json::json!({
            "weapons_technology": side.technology.weapons,
            "shielding_technology": side.technology.shielding,
            "armor_technology": side.technology.armour
        }))
    };
    let report = record.report;
    transaction
        .query_one(
            "INSERT INTO combat_reports
                (attacker_id, defender_id, planet_galaxy, planet_system, planet_position,
                 rounds, winner, attacker_losses, defender_losses,
                 loot_metal, loot_crystal, loot_deuterium, debris_metal, debris_crystal,
                 universe_id, fleet_id, target_kind, target_planet_id, target_moon_id,
                 attacker_forces, defender_forces, attacker_technology, defender_technology,
                 defense_rebuilt, moon_destruction, battle_seed, battle_input, moon_creation)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     $10, $11, $12, $13, $14, $15, $16, $17, $18, $19,
                     $20, $21, $22, $23, $24, $25, $26, $27, $28)
             RETURNING id",
            &[
                &mission.user_id,
                &target.owner_id,
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
                &Json(&report.rounds),
                &record.winner,
                &counted(record.attacker, |unit| unit.lost),
                &counted(record.defender, |unit| unit.lost),
                &report.loot.metal,
                &report.loot.crystal,
                &report.loot.deuterium,
                &record.debris.metal,
                &record.debris.crystal,
                &mission.universe_id,
                &mission.id,
                &mission.target_kind.as_str(),
                &mission.target_planet_id,
                &mission.target_moon_id,
                &counted(record.attacker, |unit| unit.start),
                &counted(record.defender, |unit| unit.start),
                &technology(record.attacker),
                &technology(record.defender),
                &counted(record.defender, |unit| unit.rebuilt),
                record.moon_destruction,
                &&record.seed[..],
                &Json(serde_json::json!({
                    "battle": record.battle,
                    "rules": record.rules,
                    "moonRules": record.moon_rules,
                    "savedInDock": record.saved_in_dock
                        .iter()
                        .copied()
                        .collect::<Losses>()
                })),
                record.moon_creation,
            ],
        )
        .await
        .map(|row| row.get("id"))
        .map_err(db_error_text)
}

async fn mark_moon_destroyed(transaction: &Transaction<'_>, moon_id: i32) -> DbResult<()> {
    let zero_units = SHIP_TYPES
        .iter()
        .chain(DEFENSE_TYPES.iter())
        .chain([&SOLAR_SATELLITE])
        .map(|unit| format!("{unit} = 0"))
        .collect::<Vec<_>>()
        .join(", ");
    let destroyed = transaction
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
    if destroyed == 1 {
        Ok(())
    } else {
        Err("target moon disappeared during resolution".to_string())
    }
}
