//! Expeditions: outcome table and resolution (EXP-003 to EXP-006).

use super::arrival::destroy_fleet_ships;
use super::notices::notify_fleet_owner;
use super::types::{
    cargo_that_fits, hold_of, short_phase_seed, ArrivalDisposition, ClaimedMission,
};
use crate::cached::{Cached, Transaction};
use crate::config::kept_balance_settings;
use crate::{post_dark_matter, DbResult};

// Salvage is part of the persisted result until landing. Keep it separate
// from launched ship counts, capacity, combat and fuel.
const SALVAGE: [&str; 5] = [
    "small_cargo",
    "large_cargo",
    "light_fighter",
    "heavy_fighter",
    "espionage_probe",
];

pub(super) async fn discoverer(tx: &Transaction<'_>, user: i32) -> DbResult<bool> {
    tx.query_one(
        "SELECT COALESCE(active_player_class($1) = 'discoverer', false)",
        &[&user],
    )
    .await
    .map(|row| row.get(0))
    .map_err(super::types::db_error_text)
}

#[derive(Clone, Copy)]
struct Finds {
    class: u64,
    time: u64,
    pathfinder: bool,
}

impl Finds {
    fn new(discoverer: bool, pathfinder: bool, seconds: i64, hourly: i64) -> Self {
        Self {
            class: if discoverer {
                if pathfinder {
                    75
                } else {
                    50
                }
            } else {
                0
            },
            time: ((seconds / 3600).clamp(0, 12) * hourly.clamp(0, 10)) as u64,
            pathfinder: pathfinder && !discoverer,
        }
    }

    fn amount(self, base: u64, resources: bool) -> u64 {
        base * (100 + self.class + if resources { self.time } else { 0 }) / 100
    }

    fn find(self, base: u64, limit: u64, resources: bool) -> u64 {
        let amount = self.amount(base, resources);
        if resources && self.pathfinder {
            metal_find(amount, self.amount(limit, true), 1)
        } else {
            amount
        }
    }

    // The integer yield is periodic up to a constant increment after 400
    // rolls (percent rounding followed by the quarter bonus). Sum each
    // progression up to the cargo cap, even for billion-unit universes.
    fn mean(self, limit: u64, capacity: u64, resources: bool) -> f64 {
        if self.class == 0 && (!resources || self.time == 0) {
            return mean_metal(limit, capacity, resources && self.pathfinder);
        }
        let cap = capacity.min(self.amount(limit, resources));
        let increment = self.amount(400, resources);
        let step = if resources && self.pathfinder {
            increment + increment / 4
        } else {
            increment
        };
        let mut total = 0u128;
        for first in 1..=limit.min(400) {
            let value = self.find(first, limit, resources);
            let n = 1 + (limit - first) / 400;
            let fit = n.min(cap.saturating_sub(value).div_ceil(step));
            total +=
                u128::from(fit * value + fit * fit.saturating_sub(1) / 2 * step + (n - fit) * cap);
        }
        total as f64 / limit.max(1) as f64
    }
}

/// Chance of each outcome in whole percent. They add up to 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpeditionWeights {
    nothing: u8,
    metal: u8,
    crystal: u8,
    deuterium: u8,
    pirates: u8,
    aliens: u8,
    dark_matter: u8,
    ship_loss: u8,
    ships: u8,
    pub(super) black_hole: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Nothing,
    Metal,
    Crystal,
    Deuterium,
    Pirates,
    Aliens,
    DarkMatter,
    ShipLoss,
    Ships,
    BlackHole,
}

impl ExpeditionWeights {
    /// Read the stored table. Every outcome must be named, and no other.
    pub fn parse(text: &str) -> Result<Self, String> {
        let table = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text)
            .map_err(|_| "must be a JSON object".to_string())?;
        let weight = |name: &str| {
            table
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .and_then(|weight| u8::try_from(weight).ok())
                .filter(|weight| *weight <= 100)
                .ok_or_else(|| format!("{name} must be a whole percentage from 0 to 100"))
        };
        // Preserve the deterministic roll intervals of legacy four-outcome universes.
        let extra = |name| {
            if table.len() == 4 {
                Ok(0)
            } else {
                weight(name)
            }
        };
        let weights = Self {
            crystal: extra("crystal")?,
            deuterium: extra("deuterium")?,
            pirates: extra("pirates")?,
            aliens: extra("aliens")?,
            nothing: weight("nothing")?,
            metal: weight("metal")?,
            dark_matter: weight("darkMatter")?,
            ship_loss: weight("shipLoss")?,
            ships: if table.len() == 10 {
                weight("ships")?
            } else {
                0
            },
            black_hole: if table.len() == 10 {
                weight("blackHole")?
            } else {
                0
            },
        };
        if !matches!(table.len(), 4 | 8 | 10) {
            return Err(
                "use nothing, metal, darkMatter, shipLoss, crystal, deuterium, pirates, aliens, ships and blackHole"
                    .to_string(),
            );
        }
        let total = weights
            .table()
            .iter()
            .map(|(_, weight)| u64::from(*weight))
            .sum::<u64>();
        if total != 100 {
            return Err(format!("the weights add up to {total}, not 100"));
        }
        Ok(weights)
    }

    const fn table(self) -> [(Outcome, u8); 10] {
        [
            (Outcome::Nothing, self.nothing),
            (Outcome::Metal, self.metal),
            (Outcome::DarkMatter, self.dark_matter),
            (Outcome::ShipLoss, self.ship_loss),
            (Outcome::Crystal, self.crystal),
            (Outcome::Deuterium, self.deuterium),
            (Outcome::Pirates, self.pirates),
            (Outcome::Aliens, self.aliens),
            (Outcome::Ships, self.ships),
            (Outcome::BlackHole, self.black_hole),
        ]
    }

    /// `roll` is 0 to 99.
    fn outcome(self, roll: u64) -> Outcome {
        let mut end = 0;
        for (outcome, weight) in self.table() {
            end += u64::from(weight);
            if roll < end {
                return outcome;
            }
        }
        Outcome::Nothing
    }
}

/// `0..below`, the same for every attempt at this expedition.
fn roll(mission: &ClaimedMission, domain: &[u8], below: u64) -> u64 {
    // The seed has 64 bits, so the bias of the remainder is negligible.
    short_phase_seed(mission, domain) % below.max(1)
}

fn metal_find(base: u64, largest: u64, surveyors: i64) -> u64 {
    let bonus = if surveyors > 0 { base / 4 } else { 0 };
    (base + bonus).min(largest)
}

fn lost_ships(count: i64) -> i64 {
    (count / 4).max(1)
}

// Sum over all possible size rolls in constant time, including the integer
// rounding in metal_find. With a Surveyor, each four rolls yield five units
// of extra range, skipping every value congruent to 4 modulo 5.
fn mean_metal(largest: u64, capacity: u64, bonus: bool) -> f64 {
    let cap = capacity.min(largest);
    let n = if bonus { cap - (cap + 1) / 5 } else { cap };
    let mut total = n * (n + 1) / 2 + (largest - n) * cap;
    if bonus {
        let q = n / 4;
        total += q * (2 * q + n % 4).saturating_sub(1);
    }
    total as f64 / largest.max(1) as f64
}

pub(super) fn estimates(
    rules: &crate::FleetSettings,
    ships: &std::collections::BTreeMap<String, i64>,
    capacity: i64,
    hold_seconds: i64,
    discoverer: bool,
) -> serde_json::Value {
    let weights = rules.expedition_weights;
    let limit = rules.expedition_max_metal.max(0) as u64;
    let crystal = rules.expedition_max_crystal.max(0) as u64;
    let deuterium = rules.expedition_max_deuterium.max(0) as u64;
    let capacity = capacity.max(0) as u64;
    let bonus = ships.get("surveyor").copied().unwrap_or(0) > 0;
    let finds = Finds::new(
        discoverer,
        bonus,
        hold_seconds,
        rules.expedition_hourly_bonus,
    );
    let dark = rules.expedition_max_dark_matter as u64;
    let hulls = rules.expedition_max_ships as u64;
    let losses = ships
        .iter()
        .map(|(kind, count)| serde_json::json!({"shipType":kind,"lost":lost_ships(*count)}))
        .collect::<Vec<_>>();
    let mut result = serde_json::json!({
        "weights":{"nothing":weights.nothing,"metal":weights.metal,"darkMatter":weights.dark_matter,"shipLoss":weights.ship_loss,
        "crystal":weights.crystal,"deuterium":weights.deuterium,"pirates":weights.pirates,"aliens":weights.aliens},
        "piratePercent":rules.expedition_pirate_percent,"alienPercent":rules.expedition_alien_percent,
        "crystalLimit":crystal,"deuteriumLimit":deuterium,
        "maxCrystal":finds.amount(crystal,true).min(capacity),"maxDeuterium":finds.amount(deuterium,true).min(capacity),
        "expectedCrystal":finds.mean(crystal,capacity,true)*f64::from(weights.crystal)/100.0,
        "expectedDeuterium":finds.mean(deuterium,capacity,true)*f64::from(weights.deuterium)/100.0,
        "metalLimit":limit,
        "maxMetal":finds.amount(limit,true).min(capacity),
        "maxDarkMatter":finds.amount(dark,false),
        "maxShips":finds.amount(hulls,false),"salvage":SALVAGE,
        "expectedShips":finds.mean(hulls,u64::MAX,false)*f64::from(weights.ships)/100.0,
        "classBonus":finds.class,"holdBonus":finds.time,"hourlyBonus":rules.expedition_hourly_bonus,
        "expectedMetal":finds.mean(limit,capacity,true)*f64::from(weights.metal)/100.0,
        "expectedDarkMatter":finds.mean(dark,u64::MAX,false)*f64::from(weights.dark_matter)/100.0,
        "surveyorBonus":bonus,
        "losses":losses
    });
    if weights.ships > 0 || weights.black_hole > 0 {
        result["weights"]["ships"] = weights.ships.into();
        result["weights"]["blackHole"] = weights.black_hole.into();
    }
    result
}

pub(crate) async fn resolve_expedition(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    // Whatever keeps new fleets from leaving, this one has left.
    let settings = kept_balance_settings(transaction, mission.universe_id)
        .await
        .map_err(|error| error.to_string())?;
    let rules = &settings.fleet;
    let outcome = rules
        .expedition_weights
        .outcome(roll(mission, b"expedition", 100));
    let finds = Finds::new(
        discoverer(transaction, mission.user_id).await?,
        mission.ships.get("surveyor").copied().unwrap_or(0) > 0,
        mission.hold_seconds,
        rules.expedition_hourly_bonus,
    );
    let cargo = [
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    ];
    let (facts, fleet_lost) = match outcome {
        Outcome::BlackHole => {
            let mut lost = 0;
            for (kind, count) in &mission.ships {
                if *count > 0 {
                    destroy_fleet_ships(transaction, mission, kind, *count).await?;
                    lost += count;
                }
            }
            (
                serde_json::json!({"outcome":"black_hole","lost":lost,"losses":mission.ships}),
                true,
            )
        }
        Outcome::Ships => {
            let ship = SALVAGE[roll(mission, b"salvage-hull", SALVAGE.len() as u64) as usize];
            let limit = rules.expedition_max_ships as u64;
            let amount = finds.find(roll(mission, b"expedition-size", limit) + 1, limit, false);
            (
                serde_json::json!({"outcome":"ships","shipType":ship,"amount":amount}),
                false,
            )
        }
        Outcome::Nothing => (serde_json::json!({"outcome": "empty"}), false),
        Outcome::Pirates | Outcome::Aliens => {
            let (name, percent, delta) = if outcome == Outcome::Pirates {
                ("pirates", rules.expedition_pirate_percent, -3)
            } else {
                ("aliens", rules.expedition_alien_percent, 3)
            };
            let strength = match roll(mission, b"expedition-difficulty", 100) {
                99 => percent * 2,
                89..=98 => percent * 3 / 2,
                _ => percent,
            };
            encounter(
                transaction,
                mission,
                &settings.combat,
                cargo,
                name,
                strength,
                delta,
            )
            .await?
        }
        Outcome::Metal | Outcome::Crystal | Outcome::Deuterium => {
            let (slot, resource, limit) = match outcome {
                Outcome::Crystal => (1, "crystal", rules.expedition_max_crystal),
                Outcome::Deuterium => (2, "deuterium", rules.expedition_max_deuterium),
                _ => (0, "metal", rules.expedition_max_metal),
            };
            let largest = u64::try_from(limit).unwrap_or(0);
            let base = roll(mission, b"expedition-size", largest) + 1;
            let size = finds.find(base, largest, true);
            let free = hold_of(mission, &mission.ships)?
                .saturating_sub(cargo.iter().sum())
                .max(0);
            let found = i64::try_from(size).unwrap_or(i64::MAX).min(free);
            let mut loaded = cargo;
            loaded[slot] += found;
            mission.leaves_with(loaded)?;
            (
                serde_json::json!({"outcome": "resources", (resource): found}),
                false,
            )
        }
        Outcome::DarkMatter => {
            let limit = rules.expedition_max_dark_matter as u64;
            let amount =
                finds.find(roll(mission, b"expedition-size", limit) + 1, limit, false) as i32;
            let found = post_dark_matter(
                transaction,
                mission.universe_id,
                mission.user_id,
                i64::from(amount),
                "expedition",
                &mission.id.to_string(),
            )
            .await?;
            if !found {
                return Err("the expedition found Dark Matter before".to_string());
            }
            (
                serde_json::json!({"outcome": "dark_matter", "amount": amount}),
                false,
            )
        }
        Outcome::ShipLoss => {
            let present = mission
                .ships
                .iter()
                .filter(|(_, count)| **count > 0)
                .collect::<Vec<_>>();
            let index = roll(mission, b"expedition-size", present.len() as u64) as usize;
            let (ship_type, count) = present
                .get(index)
                .ok_or_else(|| "expedition has no persisted ships".to_string())?;
            let lost = lost_ships(**count);
            destroy_fleet_ships(transaction, mission, ship_type, lost).await?;
            let mut left = mission.ships.clone();
            left.insert(ship_type.to_string(), **count - lost);
            mission.leaves_with(cargo_that_fits(cargo, hold_of(mission, &left)?))?;
            (
                serde_json::json!({
                    "outcome": "damage", "shipType": ship_type, "lost": lost
                }),
                left.values().all(|count| *count == 0),
            )
        }
    };
    notify_fleet_owner(transaction, mission, "expedition_result", facts.clone()).await?;
    let mut result = facts;
    result["mission"] = serde_json::json!("expedition");
    Ok(if fleet_lost {
        ArrivalDisposition::Destroyed(result)
    } else {
        ArrivalDisposition::Returning(result)
    })
}

// Called inside the exact-once return transaction. A recall before the
// expedition resolves has no ships outcome and can never award a find.
pub(super) async fn recover_ships(
    tx: &Transaction<'_>,
    mission: &ClaimedMission,
    table: &str,
    location: i32,
) -> DbResult<()> {
    let Some(row) = tx
        .query_opt(
            "SELECT result->>'shipType', (result->>'amount')::bigint
             FROM fleets WHERE id=$1 AND status='returning' AND result->>'outcome'='ships'",
            &[&mission.id],
        )
        .await
        .map_err(super::types::db_error_text)?
    else {
        return Ok(());
    };
    let ship: String = row.get(0);
    let amount: i64 = row.get(1);
    if !SALVAGE.contains(&ship.as_str()) || !(1..=175).contains(&amount) {
        return Err("invalid expedition salvage".into());
    }
    let cost = game_economy::Unit::parse(&ship)
        .map_err(|e| e.to_string())?
        .spec()
        .cost;
    super::arrival::add_ships(
        tx,
        table,
        location,
        &std::collections::BTreeMap::from([(ship, amount)]),
    )
    .await?;
    crate::change_score(
        tx,
        mission.user_id,
        crate::GameplayCompletionKind::Shipyard,
        i128::from(cost.metal + cost.crystal + cost.deuterium) * i128::from(amount),
    )
    .await
    .map_err(|e| format!("expedition salvage score: {e:?}"))?;
    Ok(())
}

async fn encounter(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    settings: &crate::CombatSettings,
    cargo: [i64; 3],
    name: &str,
    strength: i64,
    delta: i32,
) -> DbResult<(serde_json::Value, bool)> {
    use game_combat::{resolve_battle, Battle, CombatTechnology, Combatant};
    use game_economy::Unit;
    let player = super::combat::fleet_in_battle(transaction, mission).await?;
    let level = |n: i32| n.saturating_add(delta).max(0);
    let mut enemy = Combatant {
        technology: CombatTechnology {
            weapons: level(player.technology.weapons),
            armour: level(player.technology.armour),
            shielding: level(player.technology.shielding),
        },
        ..Default::default()
    };
    for (&unit, &count) in &player.units {
        let n = i64::try_from((i128::from(count) * i128::from(strength) + 99) / 100)
            .map_err(|e| e.to_string())?;
        enemy.units.insert(unit, n);
    }
    *enemy.units.entry(Unit::LightFighter).or_default() += 1;
    let battle = Battle {
        attackers: vec![player],
        defenders: vec![enemy],
        stock: Default::default(),
    };
    let rules = super::combat::battle_rules(settings, 0.0).map_err(|e| e.to_string())?;
    let report = resolve_battle(
        &battle,
        &rules,
        &super::types::derive_phase_seed(mission, b"expedition-battle"),
    )
    .map_err(|e| e.to_string())?;
    let mut left = mission.ships.clone();
    let mut losses = std::collections::BTreeMap::new();
    for (unit, result) in &report.attackers[0].units {
        if result.lost > 0 {
            destroy_fleet_ships(transaction, mission, unit.key(), result.lost).await?;
            left.insert(unit.key().to_string(), result.survived);
            losses.insert(unit.key(), result.lost);
        }
    }
    let destroyed = left.values().all(|count| *count == 0);
    if !destroyed {
        mission.leaves_with(cargo_that_fits(cargo, hold_of(mission, &left)?))?;
    }
    let enemy_lost = report.defenders[0]
        .units
        .values()
        .map(|u| u.lost)
        .sum::<i64>();
    Ok((
        serde_json::json!({"outcome":name,"strengthPercent":strength,"rounds":report.rounds.len(),
        "lost":losses.values().sum::<i64>(),"losses":losses,"enemyLost":enemy_lost,"battle":report.outcome}),
        destroyed,
    ))
}

#[cfg(test)]
mod tests {
    use super::{metal_find, ExpeditionWeights, Outcome};

    #[test]
    fn expedition_bonus_means_match_every_roll() {
        for class in [false, true] {
            for pathfinder in [false, true] {
                for seconds in [0, 3599, 3600, 172800] {
                    let finds = super::Finds::new(class, pathfinder, seconds, 2);
                    assert_eq!(finds.time, (seconds / 3600).min(12) as u64 * 2);
                    for resources in [true, false] {
                        for cap in [0, 1, 700, 4000] {
                            let total: u64 = (1..=987)
                                .map(|base| finds.find(base, 987, resources).min(cap))
                                .sum();
                            assert_eq!(finds.mean(987, cap, resources), total as f64 / 987.0);
                        }
                    }
                }
            }
        }
        let combined = super::Finds::new(true, true, 3600, 2);
        assert_eq!(combined.find(100, 100, true), 177);
        assert_eq!(combined.find(100, 100, false), 175);
    }

    #[test]
    fn expedition_mean_matches_every_roll_with_partial_holds_and_surveyors() {
        for limit in 1..64 {
            for capacity in 0..=limit + 1 {
                for bonus in [false, true] {
                    let sum: u64 = (1..=limit)
                        .map(|base| metal_find(base, limit, i64::from(bonus)).min(capacity))
                        .sum();
                    assert_eq!(
                        super::mean_metal(limit, capacity, bonus),
                        sum as f64 / limit as f64
                    );
                }
            }
        }
        assert_eq!(
            super::mean_metal(1_000_000_000, 1_000_000_000, false),
            500_000_000.5
        );
    }

    #[test]
    fn specialist_surveyor_bonus_applies_once_and_respects_the_configured_limit() {
        assert_eq!(metal_find(400, 1000, 0), 400);
        assert_eq!(metal_find(400, 1000, 1), 500);
        assert_eq!(metal_find(400, 1000, 12), 500);
        assert_eq!(metal_find(900, 1000, 3), 1000);
    }

    #[test]
    fn the_shipped_table_gives_the_documented_shares() {
        let weights = ExpeditionWeights::parse(r#"{"nothing":25,"metal":30,"crystal":15,"deuterium":10,"darkMatter":5,"shipLoss":5,"pirates":6,"aliens":4}"#).unwrap();
        for (outcome, expected) in weights.table() {
            assert_eq!(
                (0..100).filter(|n| weights.outcome(*n) == outcome).count(),
                usize::from(expected)
            );
        }
    }

    #[test]
    fn legacy_tables_keep_the_same_roll_intervals() {
        let weights = ExpeditionWeights::parse(
            r#"{"nothing": 45, "metal": 30, "darkMatter": 15, "shipLoss": 10}"#,
        )
        .unwrap();
        let count = |wanted| {
            (0..100)
                .filter(|roll| weights.outcome(*roll) == wanted)
                .count()
        };
        assert_eq!(count(Outcome::Nothing), 45);
        assert_eq!(count(Outcome::Metal), 30);
        assert_eq!(count(Outcome::DarkMatter), 15);
        assert_eq!(count(Outcome::ShipLoss), 10);
    }

    #[test]
    fn a_table_that_is_not_a_whole_is_refused() {
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"nothing": 45, "metal": 30, "darkMatter": 15, "shipLoss": 11}"#,
            r#"{"nothing": 45, "metal": 30, "darkMatter": 25}"#,
            r#"{"nothing": 100, "metal": 0, "darkMatter": 0, "shipLoss": 0, "aliens": 0}"#,
            r#"{"nothing": 101, "metal": -1, "darkMatter": 0, "shipLoss": 0}"#,
            r#"{"nothing": 44.5, "metal": 30.5, "darkMatter": 15, "shipLoss": 10}"#,
        ] {
            assert!(ExpeditionWeights::parse(bad).is_err(), "{bad}");
        }
        let certain = ExpeditionWeights::parse(
            r#"{"nothing": 0, "metal": 100, "darkMatter": 0, "shipLoss": 0}"#,
        )
        .unwrap();
        assert!((0..100).all(|roll| certain.outcome(roll) == Outcome::Metal));
    }
}
