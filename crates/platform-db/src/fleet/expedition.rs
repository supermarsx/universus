//! Expeditions: outcome table and resolution (EXP-003 to EXP-006).

use tokio_postgres::Transaction;

use super::arrival::{destroy_fleet_ships, set_fleet_cargo};
use super::notices::notify_fleet_owner;
use super::types::{
    cargo_that_fits, db_error_text, hold_of, short_phase_seed, ArrivalDisposition, ClaimedMission,
};
use crate::{load_balance_settings, DbResult};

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

pub(crate) async fn resolve_expedition(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    // Whatever keeps new fleets from leaving, this one has left.
    let rules = load_balance_settings(transaction)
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
    let (message, facts, fleet_lost) = match outcome {
        Outcome::Nothing => (
            "The expedition found nothing.",
            serde_json::json!({"outcome": "empty"}),
            false,
        ),
        Outcome::Metal => {
            let largest = u64::try_from(rules.expedition_max_metal).unwrap_or(0);
            let size = roll(mission, b"expedition-size", largest) + 1;
            let free = hold_of(mission, &mission.ships)?
                .saturating_sub(cargo.iter().sum())
                .max(0);
            let found = i64::try_from(size).unwrap_or(i64::MAX).min(free);
            set_fleet_cargo(
                transaction,
                mission.id,
                [cargo[0] + found, cargo[1], cargo[2]],
            )
            .await?;
            (
                "The expedition found metal.",
                serde_json::json!({"outcome": "resources", "metal": found}),
                false,
            )
        }
        Outcome::DarkMatter => {
            let amount = roll(mission, b"expedition-size", LARGEST_DARK_MATTER_FIND) as i32 + 1;
            let updated = transaction
                .execute(
                    "UPDATE users SET dark_matter = dark_matter + $2
                     WHERE universe_id = $1 AND id = $3",
                    &[&mission.universe_id, &amount, &mission.user_id],
                )
                .await
                .map_err(db_error_text)?;
            if updated != 1 {
                return Err("expedition owner is missing".to_string());
            }
            (
                "The expedition found Dark Matter.",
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
            let lost = (**count / 4).max(1);
            destroy_fleet_ships(transaction, mission, ship_type, lost).await?;
            let mut left = mission.ships.clone();
            left.insert(ship_type.to_string(), **count - lost);
            set_fleet_cargo(
                transaction,
                mission.id,
                cargo_that_fits(cargo, hold_of(mission, &left)?),
            )
            .await?;
            (
                "The expedition lost ships.",
                serde_json::json!({
                    "outcome": "damage", "shipType": ship_type, "lost": lost
                }),
                left.values().all(|count| *count == 0),
            )
        }
    };
    notify_fleet_owner(
        transaction,
        mission,
        "Expedition result",
        message,
        "expedition_result",
        facts.clone(),
    )
    .await?;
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
    use super::{ExpeditionWeights, Outcome};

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
