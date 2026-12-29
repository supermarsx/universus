//! Expeditions: outcome table and resolution (EXP-003 to EXP-006).

use super::arrival::destroy_fleet_ships;
use super::notices::notify_fleet_owner;
use super::types::{
    cargo_that_fits, hold_of, short_phase_seed, ArrivalDisposition, ClaimedMission,
};
use crate::cached::Transaction;
use crate::config::kept_balance_settings;
use crate::{post_dark_matter, DbResult};

const LARGEST_DARK_MATTER_FIND: u64 = 255;

/// Chance of each outcome in whole percent. They add up to 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpeditionWeights {
    nothing: u8,
    metal: u8,
    dark_matter: u8,
    ship_loss: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Nothing,
    Metal,
    DarkMatter,
    ShipLoss,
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
        let weights = Self {
            nothing: weight("nothing")?,
            metal: weight("metal")?,
            dark_matter: weight("darkMatter")?,
            ship_loss: weight("shipLoss")?,
        };
        if table.len() != 4 {
            return Err(
                "only nothing, metal, darkMatter and shipLoss are possible outcomes".to_string(),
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

    const fn table(self) -> [(Outcome, u8); 4] {
        [
            (Outcome::Nothing, self.nothing),
            (Outcome::Metal, self.metal),
            (Outcome::DarkMatter, self.dark_matter),
            (Outcome::ShipLoss, self.ship_loss),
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
) -> serde_json::Value {
    let weights = rules.expedition_weights;
    let limit = rules.expedition_max_metal.max(0) as u64;
    let capacity = capacity.max(0) as u64;
    let bonus = ships.get("surveyor").copied().unwrap_or(0) > 0;
    let losses = ships
        .iter()
        .map(|(kind, count)| serde_json::json!({"shipType":kind,"lost":lost_ships(*count)}))
        .collect::<Vec<_>>();
    serde_json::json!({
        "weights":{"nothing":weights.nothing,"metal":weights.metal,"darkMatter":weights.dark_matter,"shipLoss":weights.ship_loss},
        "metalLimit":limit,
        "maxMetal":limit.min(capacity),
        "maxDarkMatter":LARGEST_DARK_MATTER_FIND,
        "expectedMetal":mean_metal(limit,capacity,bonus)*f64::from(weights.metal)/100.0,
        "expectedDarkMatter":(LARGEST_DARK_MATTER_FIND+1) as f64 * f64::from(weights.dark_matter)/200.0,
        "surveyorBonus":bonus,
        "losses":losses
    })
}

pub(crate) async fn resolve_expedition(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    // Whatever keeps new fleets from leaving, this one has left.
    let rules = kept_balance_settings(transaction, mission.universe_id)
        .await
        .map_err(|error| error.to_string())?
        .fleet;
    let outcome = rules
        .expedition_weights
        .outcome(roll(mission, b"expedition", 100));
    let cargo = [
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    ];
    let (facts, fleet_lost) = match outcome {
        Outcome::Nothing => (serde_json::json!({"outcome": "empty"}), false),
        Outcome::Metal => {
            let largest = u64::try_from(rules.expedition_max_metal).unwrap_or(0);
            let base = roll(mission, b"expedition-size", largest) + 1;
            // One or more Surveyors improve the find once, within the universe limit.
            let size = metal_find(
                base,
                largest,
                mission.ships.get("surveyor").copied().unwrap_or(0),
            );
            let free = hold_of(mission, &mission.ships)?
                .saturating_sub(cargo.iter().sum())
                .max(0);
            let found = i64::try_from(size).unwrap_or(i64::MAX).min(free);
            mission.leaves_with([cargo[0] + found, cargo[1], cargo[2]])?;
            (
                serde_json::json!({"outcome": "resources", "metal": found}),
                false,
            )
        }
        Outcome::DarkMatter => {
            let amount = roll(mission, b"expedition-size", LARGEST_DARK_MATTER_FIND) as i32 + 1;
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

#[cfg(test)]
mod tests {
    use super::{metal_find, ExpeditionWeights, Outcome};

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
