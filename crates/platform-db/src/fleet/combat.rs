//! Combat and moon destruction arrivals (section 8 of the game rules, sections
//! 2 and 5 of the moon mechanics).

use std::collections::{BTreeMap, BTreeSet};

use game_combat::{
    basis_points, resolve_battle, strength_multiplier_milli, Battle, BattleOutcome, BattleReport,
    CombatError, CombatRules, CombatTechnology, Combatant, CombatantReport, Debris, PlanetStock,
    UnitOutcome,
};
use game_economy::Unit;
use game_fleet::FleetTargetKind;
use game_moon::mechanics::{moon_chance_percent, resolve_destruction, roll_moon, MoonRules};
use tokio_postgres::types::Json;

use crate::cached::{Cached, Transaction};

use super::arrival::{set_fleet_cargo, take_points};
use super::moon_hooks::raze_moon;
use super::notices::{try_notify_player, Notice, NoticeSubject};
use super::types::{
    cargo_that_fits, db_error_text, derive_phase_seed, hold_of, location_table_and_id,
    mission_target_json, short_phase_seed, ArrivalDisposition, ClaimedMission, LocationState,
    SOLAR_SATELLITE,
};
use crate::config::kept_balance_settings;
use crate::{
    change_score, premium_bonuses, record_alliance_war_battle, save_ships_in_dock, CombatSettings,
    DbResult, GameplayCompletionKind, PremiumBonuses,
};

type Losses = BTreeMap<Unit, i64>;

/// Fight one battle and save all of it (CMB-016): losses, debris, loot, the moon,
/// scores, the report and what becomes of each fleet.
///
/// `attackers` is not empty and starts with the leader, whose seed decides the
/// battle. `holders` are the ships of allies at the target. The end of every
/// attacker comes back, and that of each holder that was destroyed; the others
/// go on holding.
pub(crate) async fn resolve_combat_arrival(
    transaction: &Transaction<'_>,
    attackers: Vec<ClaimedMission>,
    holders: Vec<ClaimedMission>,
    target: &LocationState,
    destroy_moon: bool,
) -> DbResult<Vec<(ClaimedMission, ArrivalDisposition)>> {
    let Some(lead) = attackers.first() else {
        return Err("a battle needs an attacker".to_string());
    };
    // One snapshot for the whole battle, and stored with it.
    let settings = kept_balance_settings(transaction, lead.universe_id)
        .await
        .map_err(|error| error.to_string())?;
    // PRM-004: what the owner of the target has, and only once. Guests lose nothing
    // to a raid, so theirs does not count.
    let protection = premium_bonuses(&**transaction, target.owner_id)
        .await
        .map_err(db_error_text)?
        .protection_percent;
    let rules = battle_rules(&settings.combat, protection).map_err(|error| error.to_string())?;
    let mut battle = Battle {
        attackers: Vec::with_capacity(attackers.len()),
        defenders: vec![garrison(transaction, target).await?],
        stock: PlanetStock {
            metal: target.metal,
            crystal: target.crystal,
            deuterium: target.deuterium,
        },
    };
    for mission in &attackers {
        battle
            .attackers
            .push(fleet_in_battle(transaction, mission).await?);
    }
    for mission in &holders {
        battle
            .defenders
            .push(fleet_in_battle(transaction, mission).await?);
    }
    let battle_seed = derive_phase_seed(lead, b"combat");
    let report =
        resolve_battle(&battle, &rules, &battle_seed).map_err(|error| error.to_string())?;
    let Some((defender, guests)) = report.defenders.split_first() else {
        return Err("battle report lacks a side".to_string());
    };
    if report.attackers.len() != attackers.len() || guests.len() != holders.len() {
        return Err("battle report lacks a participant".to_string());
    }

    for (mission, outcome) in attackers
        .iter()
        .zip(&report.attackers)
        .chain(holders.iter().zip(guests))
    {
        set_fleet_survivors(transaction, mission.id, outcome).await?;
    }
    set_location_after_battle(transaction, target, defender, &report).await?;
    // Ships that the space dock keeps do not become debris (BLD-011). It is for
    // those of the planet, not for guests.
    let saved = match lead.target_kind {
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
    let mut debris = report.debris_without(&saved, &rules);

    // Units rebuilt for free were not lost for good.
    let mut attacker_losses = report
        .attackers
        .iter()
        .map(|fleet| losses(fleet, |unit| unit.lost))
        .collect::<Vec<_>>();
    let mut defender_losses = report
        .defenders
        .iter()
        .map(|side| losses(side, |unit| unit.lost - unit.rebuilt))
        .collect::<Vec<_>>();
    let mut survivors = report
        .attackers
        .iter()
        .map(surviving_ships)
        .collect::<Vec<_>>();

    let moon_creation = match lead.target_kind {
        FleetTargetKind::Planet => {
            roll_for_moon(transaction, lead, target, &debris, &settings.moon).await?
        }
        _ => None,
    };
    // A moon destruction mission is always alone (ACS-010).
    let deathstars = survivors[0]
        .get(Unit::Deathstar.key())
        .copied()
        .unwrap_or_default();
    let mut moon_destruction = None;
    let mut buildings_lost = 0;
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
            short_phase_seed(lead, b"moon-destruction"),
            &settings.moon,
        );
        if attempt.moon_destroyed {
            buildings_lost = raze_moon(transaction, moon_id).await?;
            // Whatever still stood on the moon goes down with it.
            for (unit, outcome) in &defender.units {
                *defender_losses[0].entry(*unit).or_default() += outcome.survived + outcome.rebuilt;
            }
        }
        if attempt.deathstars_lost > 0 {
            survivors[0].insert(
                Unit::Deathstar.key().to_string(),
                deathstars - attempt.deathstars_lost,
            );
            *attacker_losses[0].entry(Unit::Deathstar).or_default() += attempt.deathstars_lost;
            set_fleet_count(
                transaction,
                lead.id,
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
            "fleetDestroyed": survivors[0].values().all(|count| *count == 0)
        }));
    }

    // Cargo goes down with the ships that carried it, first in the battle and
    // then with deathstars lost at the moon.
    // The entire attacking side shares one tenth of the fresh debris. Never
    // collect old fields, dock repairs or more than fits after loot. ACS fleets
    // use their stable combat order, starting with the leader.
    let mut available = [debris.metal / 10, debris.crystal / 10];
    // A second tenth is available only to surviving General Reapers.
    // Allocate it once per debris field, even with multiple ACS participants.
    let mut specialist = available;
    let mut recovered = BTreeMap::new();
    for ((mission, fleet), left) in attackers.iter().zip(&report.attackers).zip(&survivors) {
        let [metal, crystal, deuterium] = cargo_that_fits(loaded(mission), fleet.cargo_capacity);
        let cargo = [
            metal + fleet.loot.metal,
            crystal + fleet.loot.crystal,
            deuterium + fleet.loot.deuterium,
        ];
        let capacity = hold_of(mission, left)?;
        let mut cargo = cargo_that_fits(cargo, capacity);
        if left.get("salvager").is_some_and(|count| *count > 0) {
            let holds = hold_of(mission, left.iter().filter(|(ship, _)| *ship == "salvager"))?;
            let free = holds.min(capacity - cargo.iter().sum::<i64>());
            let [mut metal, mut crystal] = salvage(&mut available, free);
            if free > metal + crystal
                && specialist != [0, 0]
                && transaction
                    .query_one(
                        "SELECT active_player_class($1)='general'",
                        &[&mission.user_id],
                    )
                    .await
                    .map_err(db_error_text)?
                    .get::<_, bool>(0)
            {
                let extra = salvage(&mut specialist, free - metal - crystal);
                metal += extra[0];
                crystal += extra[1];
            }
            cargo[0] += metal;
            cargo[1] += crystal;
            debris.metal -= metal;
            debris.crystal -= crystal;
            recovered.insert(mission.id, Debris { metal, crystal });
        }
        mission.leaves_with(cargo)?;
    }
    add_debris(transaction, lead, &debris).await?;
    for (mission, fleet) in holders.iter().zip(guests) {
        // They go on holding, except those that are destroyed.
        let cargo = cargo_that_fits(loaded(mission), fleet.cargo_capacity);
        if cargo != loaded(mission) {
            set_fleet_cargo(transaction, mission.id, cargo).await?;
        }
    }

    let winner = match report.outcome {
        BattleOutcome::Attacker => "attacker",
        BattleOutcome::Defender => "defender",
        BattleOutcome::Draw => "draw",
    };
    let report_id = store_report(
        transaction,
        lead,
        target,
        BattleRecord {
            battle: &battle,
            rules: &rules,
            moon_rules: &settings.moon,
            seed: &battle_seed,
            report: &report,
            debris: &debris,
            saved_in_dock: &saved,
            attacker: &report.attackers[0],
            defender,
            winner,
            moon_creation: &moon_creation,
            moon_destruction: &moon_destruction,
        },
    )
    .await?;
    let attacking = attackers
        .iter()
        .map(|mission| (mission.user_id, Some(mission)))
        .zip(&report.attackers);
    let defending = std::iter::once((target.owner_id, None))
        .chain(
            holders
                .iter()
                .map(|mission| (mission.user_id, Some(mission))),
        )
        .zip(&report.defenders);
    for (slot, ((user_id, mission), outcome)) in attacking.enumerate() {
        store_participant(
            transaction,
            report_id,
            "attacker",
            slot,
            user_id,
            mission,
            outcome,
        )
        .await?;
    }
    for (slot, ((user_id, mission), outcome)) in defending.enumerate() {
        store_participant(
            transaction,
            report_id,
            "defender",
            slot,
            user_id,
            mission,
            outcome,
        )
        .await?;
    }

    let attacking_players = attackers
        .iter()
        .map(|mission| mission.user_id)
        .collect::<Vec<_>>();
    let defending_players = std::iter::once(target.owner_id)
        .chain(holders.iter().map(|mission| mission.user_id))
        .collect::<Vec<_>>();
    let attack = per_player(&attacking_players, &attacker_losses);
    let defence = per_player(&defending_players, &defender_losses);
    record_honor(
        transaction,
        lead.universe_id,
        target.owner_id,
        &attack,
        &defence,
    )
    .await?;
    record_war_losses(transaction, report_id, &attack, &defence).await?;
    // Several players: always in the order of their ids. A player with two
    // fleets in the battle loses the points of both at once.
    let everyone = [attacking_players.as_slice(), defending_players.as_slice()].concat();
    attacker_losses.append(&mut defender_losses);
    for (user_id, lost) in per_player(&everyone, &attacker_losses) {
        take_points(transaction, user_id, &lost.into_iter().collect::<Vec<_>>()).await?;
        if user_id == target.owner_id && buildings_lost > 0 {
            change_score(
                transaction,
                user_id,
                GameplayCompletionKind::Building,
                -buildings_lost,
            )
            .await
            .map_err(|error| format!("score of the moon: {error:?}"))?;
        }
    }

    let mut told = BTreeSet::new();
    for (place, user_id) in everyone.iter().enumerate() {
        if !told.insert(*user_id) {
            continue;
        }
        let role = if place < attacking_players.len() {
            "attacker"
        } else {
            "defender"
        };
        try_notify_player(
            transaction,
            Notice {
                user_id: *user_id,
                kind: "combat_report",
                priority: 3,
                subject: NoticeSubject::CombatReport(report_id),
                metadata: serde_json::json!({
                    "event": "combat_report",
                    "combatReportId": report_id,
                    "role": role,
                    "winner": winner,
                    "target": mission_target_json(lead),
                    "moonCreation": moon_creation,
                    "moonDestruction": moon_destruction
                }),
            },
        )
        .await?;
    }

    // The battle itself is in the report; the timeline only points to it.
    let mut ends = Vec::with_capacity(attackers.len());
    let destroyed_guests = holders
        .into_iter()
        .zip(guests)
        .filter(|(_, fleet)| fleet.units.values().all(|unit| unit.survived == 0))
        .map(|(mission, _)| {
            let result = serde_json::json!({
                "mission": mission.mission_type.as_str(),
                "combatReportId": report_id,
                "winner": winner
            });
            (mission, ArrivalDisposition::Destroyed(result))
        })
        .collect::<Vec<_>>();
    for ((mission, fleet), left) in attackers.into_iter().zip(&report.attackers).zip(&survivors) {
        let mut result = serde_json::json!({
            "mission": mission.mission_type.as_str(),
            "combatReportId": report_id,
            "winner": winner,
            "loot": fleet.loot,
            "moonCreation": moon_creation,
            "moonDestruction": moon_destruction
        });
        if let Some(taken) = recovered.get(&mission.id) {
            result["salvaged"] = serde_json::json!(taken);
        }
        let end = if left.values().all(|count| *count == 0) {
            ArrivalDisposition::Destroyed(result)
        } else {
            ArrivalDisposition::Returning(result)
        };
        ends.push((mission, end));
    }
    ends.extend(destroyed_guests);
    Ok(ends)
}

fn salvage(available: &mut [i64; 2], free: i64) -> [i64; 2] {
    let metal = available[0].min(free);
    let crystal = available[1].min(free - metal);
    available[0] -= metal;
    available[1] -= crystal;
    [metal, crystal]
}

fn surviving_ships(fleet: &CombatantReport) -> BTreeMap<String, i64> {
    fleet
        .units
        .iter()
        .map(|(unit, outcome)| (unit.key().to_string(), outcome.survived))
        .collect()
}

fn loaded(mission: &ClaimedMission) -> [i64; 3] {
    [
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    ]
}

/// Losses added up per player, who may have several fleets in one battle.
fn per_player(players: &[i32], lost: &[Losses]) -> BTreeMap<i32, Losses> {
    let mut sums = BTreeMap::<i32, Losses>::new();
    for (user_id, lost) in players.iter().zip(lost) {
        let sum = sums.entry(*user_id).or_default();
        for (unit, count) in lost {
            *sum.entry(*unit).or_default() += count;
        }
    }
    sums
}

/// One award per side in the same transaction as the battle. Count permanent
/// losses only and split by distinct player, never by number of ACS fleets.
async fn record_honor(
    transaction: &Transaction<'_>,
    universe: i64,
    target: i32,
    attackers: &BTreeMap<i32, Losses>,
    defenders: &BTreeMap<i32, Losses>,
) -> DbResult<()> {
    let players = attackers
        .keys()
        .chain(defenders.keys())
        .copied()
        .collect::<Vec<_>>();
    let rows = transaction
        .query(
            "SELECT u.id, u.honor_points, COALESCE(s.total_score, 0)::bigint AS score,
                c.honor_ratio, c.honor_cap, c.bandit_threshold
         FROM combat_policy($1) c CROSS JOIN users u
         LEFT JOIN player_scores s ON s.user_id = u.id
         WHERE c.honor_enabled AND u.universe_id = $1 AND u.id = ANY($2)
           AND NOT u.is_bot AND u.privacy_erased_at IS NULL
         ORDER BY u.id FOR NO KEY UPDATE OF u",
            &[&universe, &players],
        )
        .await
        .map_err(db_error_text)?;
    // No bot farms or participants on both sides.
    if rows.len() != players.len() || rows.is_empty() {
        return Ok(());
    }
    let policy = &rows[0];
    let mut attack_score = 0_i128;
    let mut defence_score = 0_i128;
    let mut bandit = false;
    for row in &rows {
        let id = row.get::<_, i32>("id");
        let score = i128::from(row.get::<_, i64>("score").max(0));
        if attackers.contains_key(&id) {
            attack_score += score;
        } else {
            defence_score += score;
        }
        if id == target {
            bandit = row.get::<_, i64>("honor_points")
                <= -i64::from(policy.get::<_, i32>("bandit_threshold"));
        }
    }
    let award = |side: &BTreeMap<i32, Losses>, recipients: usize| {
        let lost: i128 = side
            .values()
            .flatten()
            .map(|(unit, count)| {
                let cost = &unit.spec().cost;
                i128::from(cost.metal + cost.crystal + cost.deuterium) * i128::from(*count)
            })
            .sum();
        let capped = (lost / 1000).min(i128::from(policy.get::<_, i32>("honor_cap")));
        i64::try_from(capped).unwrap_or_default() / i64::try_from(recipients).unwrap_or(1).max(1)
    };
    let mut attack = award(defenders, attackers.len());
    if !bandit && attack_score > defence_score * i128::from(policy.get::<_, i32>("honor_ratio")) {
        attack = -attack;
    }
    let defence = award(attackers, defenders.len());
    if attack != 0 || defence != 0 {
        let deltas = players
            .iter()
            .map(|id| {
                if attackers.contains_key(id) {
                    attack
                } else {
                    defence
                }
            })
            .collect::<Vec<_>>();
        transaction.execute(
            "UPDATE users SET honor_points = GREATEST(-9000000000000000, LEAST(9000000000000000, honor_points + delta))
             FROM unnest($1::int[], $2::bigint[]) AS changes(player,delta)
             WHERE users.id = player AND delta <> 0",
            &[&players, &deltas],
        ).await.map_err(db_error_text)?;
    }
    Ok(())
}

/// Count the battle for every war between an alliance on one side and one on the
/// other: once per war, with all that the members of each lost in it.
async fn record_war_losses(
    transaction: &Transaction<'_>,
    report_id: i32,
    attackers: &BTreeMap<i32, Losses>,
    defenders: &BTreeMap<i32, Losses>,
) -> DbResult<()> {
    let players = attackers
        .keys()
        .chain(defenders.keys())
        .copied()
        .collect::<Vec<_>>();
    let alliances = transaction
        .query(
            "SELECT id, alliance_id FROM users WHERE id = ANY($1) AND alliance_id IS NOT NULL",
            &[&players],
        )
        .await
        .map_err(db_error_text)?
        .iter()
        .map(|row| (row.get::<_, i32>("id"), row.get::<_, i32>("alliance_id")))
        .collect::<BTreeMap<_, _>>();
    // One player speaks for the alliance.
    let by_alliance = |side: &BTreeMap<i32, Losses>| {
        let mut sums = BTreeMap::<i32, (i32, Losses)>::new();
        for (user_id, lost) in side {
            if let Some(alliance_id) = alliances.get(user_id) {
                let (_, sum) = sums
                    .entry(*alliance_id)
                    .or_insert_with(|| (*user_id, Losses::new()));
                for (unit, count) in lost {
                    *sum.entry(*unit).or_default() += count;
                }
            }
        }
        sums
    };
    let (attacking, defending) = (by_alliance(attackers), by_alliance(defenders));
    let mut pairs = attacking
        .iter()
        .flat_map(|(one, by)| {
            defending
                .iter()
                .map(move |(other, to)| (one, by, other, to))
        })
        .collect::<Vec<_>>();
    // Two battles lock the same wars in the same order.
    pairs.sort_by_key(|(one, _, other, _)| (**one.min(other), **one.max(other)));
    for (_, (attacker_id, attacker_lost), _, (defender_id, defender_lost)) in pairs {
        record_alliance_war_battle(
            transaction,
            report_id,
            *attacker_id,
            *defender_id,
            &units(attacker_lost),
            &units(defender_lost),
        )
        .await
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn units(lost: &Losses) -> Vec<(Unit, i64)> {
    lost.iter().map(|(unit, count)| (*unit, *count)).collect()
}

/// The rules of a battle for a target whose owner has this much protection. The
/// simulator uses them too.
pub(super) fn battle_rules(
    settings: &CombatSettings,
    protection_percent: f64,
) -> Result<CombatRules, CombatError> {
    let mut rules = combat_rules(settings)?;
    rules.loot_share =
        (f64::from(rules.loot_share) / (1.0 + protection_percent.max(0.0) / 100.0)) as u32;
    Ok(rules)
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

/// A fleet as it arrived, or as it holds.
pub(super) async fn fleet_in_battle(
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
    apply_officers(transaction, mission.user_id, &mut fleet).await?;
    Ok(fleet)
}

/// Ships at rest, satellites and defences of the target.
async fn garrison(transaction: &Transaction<'_>, target: &LocationState) -> DbResult<Combatant> {
    let stationary = BTreeMap::from([
        (SOLAR_SATELLITE.to_string(), target.solar_satellites),
        (Unit::Excavator.key().to_string(), target.excavators),
    ]);
    let mut garrison = Combatant::from_names(
        combat_technology(transaction, target.owner_id).await?,
        present(&target.ships)
            .chain(present(&target.defenses))
            .chain(present(&stationary)),
        0,
    )
    .map_err(|error| error.to_string())?;
    apply_officers(transaction, target.owner_id, &mut garrison).await?;
    Ok(garrison)
}

async fn apply_officers(
    transaction: &Transaction<'_>,
    user_id: i32,
    side: &mut Combatant,
) -> DbResult<()> {
    let bonuses = premium_bonuses(&**transaction, user_id)
        .await
        .map_err(db_error_text)?;
    apply_bonuses(side, &bonuses);
    Ok(())
}

/// Admiral and engineer (PRM-004). Stored with the battle, so a replay needs
/// no officer.
pub(super) fn apply_bonuses(side: &mut Combatant, bonuses: &PremiumBonuses) {
    side.defence_multiplier_milli =
        1_000 + (bonuses.defence_percent.clamp(0.0, 900.0) * 10.0).round() as u32;
    side.ships_saved = (bonuses.ship_losses_percent.clamp(0.0, 100.0) * 100.0).round() as u32;
}

/// Units there are any of. A negative count is passed on, to be refused.
pub(super) fn present(units: &BTreeMap<String, i64>) -> impl Iterator<Item = (&str, i64)> {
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
        // Every battle has a text of its own, which is not worth keeping.
        let update = format!("UPDATE {table} SET {counts} WHERE id = $1");
        tokio_postgres::Transaction::execute(transaction, &update, &[&location_id])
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
    // 52 bits, as for planets. Every battle has a seed of its own.
    let picture_seed = (short_phase_seed(mission, b"moon-picture") >> 12) as i64;
    let moon_id = transaction
        .query_one(
            "INSERT INTO moons
                (planet_id, user_id, universe_id, name, diameter, total_fields, visual_seed)
             VALUES ($1, $2, $3, 'Moon', $4, $5, $6)
             RETURNING id",
            &[
                &target.planet_id,
                &target.owner_id,
                &mission.universe_id,
                &moon.diameter,
                &moon.fields,
                &picture_seed,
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

/// Units with a count above zero.
fn counted(side: &CombatantReport, count: fn(&UnitOutcome) -> i64) -> Json<Losses> {
    let mut counts = losses(side, count);
    counts.retain(|_, count| *count > 0);
    Json(counts)
}

fn technology(side: &CombatantReport) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "weapons_technology": side.technology.weapons,
        "shielding_technology": side.technology.shielding,
        "armor_technology": side.technology.armour
    }))
}

/// One fleet of the battle, or the garrison, which is no fleet. It puts the
/// report into the inbox of a player who is not named in it.
async fn store_participant(
    transaction: &Transaction<'_>,
    report_id: i32,
    side: &str,
    slot: usize,
    user_id: i32,
    mission: Option<&ClaimedMission>,
    outcome: &CombatantReport,
) -> DbResult<()> {
    let slot = i32::try_from(slot).map_err(|_| "too many participants".to_string())?;
    let kept = mission.map_or(0, |mission| {
        cargo_that_fits(loaded(mission), outcome.cargo_capacity)
            .iter()
            .sum::<i64>()
    });
    transaction
        .execute(
            "INSERT INTO combat_report_participants
                (report_id, side, slot, user_id, fleet_id, technology, forces, losses, rebuilt,
                 cargo_capacity, cargo_kept, loot_metal, loot_crystal, loot_deuterium)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
            &[
                &report_id,
                &side,
                &slot,
                &user_id,
                &mission.map(|mission| mission.id),
                &technology(outcome),
                &counted(outcome, |unit| unit.start),
                &counted(outcome, |unit| unit.lost),
                &counted(outcome, |unit| unit.rebuilt),
                &outcome.cargo_capacity,
                &kept,
                &outcome.loot.metal,
                &outcome.loot.crystal,
                &outcome.loot.deuterium,
            ],
        )
        .await
        .map(|_| ())
        .map_err(db_error_text)
}
