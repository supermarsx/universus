//! A planet changes its operating rates only after settling the old interval.
use std::collections::BTreeMap;

use super::commands::{keep_answer, take_key, OrderCommand};
use super::settle::{
    calculate_resource_materialization, materialize_planet, preview_snapshot,
    resource_projection_row, ResourceAccrualSnapshot, ResourceMaterialization,
};
use super::types::{
    map_write_db_error, parse_id, GameplayResourceProjectionRow, GameplayWriteError as Error,
};
use crate::Database;

// Persisted array order. Append new sources only with a migration.
const SOURCES: [&str; 6] = [
    "metal_mine",
    "crystal_mine",
    "deuterium_synthesizer",
    "solar_plant",
    "fusion_reactor",
    "solar_satellite",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Percentages([i32; 6]);

impl Percentages {
    fn checked(values: &BTreeMap<String, i32>) -> Result<Self, Error> {
        let rates = SOURCES.map(|key| values.get(key).copied().unwrap_or(-1));
        if values.len() != SOURCES.len()
            || rates.iter().any(|n| !(0..=100).contains(n) || n % 10 != 0)
        {
            return Err(Error::Invalid("Invalid production percentages".into()));
        }
        Ok(Self(rates))
    }

    pub(super) fn read(row: &tokio_postgres::Row) -> Result<Self, Error> {
        row.try_get::<_, Vec<i32>>("production_percentages")
            .map_err(map_write_db_error)?
            .try_into()
            .map(Self)
            .map_err(|_| Error::Database("Invalid stored production percentages".into()))
    }

    pub(super) fn named(self) -> BTreeMap<String, i32> {
        SOURCES.map(String::from).into_iter().zip(self.0).collect()
    }

    pub(super) fn factors(self) -> [f64; 6] {
        self.0.map(|n| f64::from(n) / 100.0)
    }

    #[cfg(test)]
    pub(super) const FULL: Self = Self([100; 6]);
}

/// Max-min fairness for built mines: maximize the lowest operating percentage
/// first, then the second lowest, then the highest. For equally fair splits
/// prefer greater total net hourly income. Never move a power slider.
fn balanced(mut snapshot: ResourceAccrualSnapshot) -> Result<ResourceMaterialization, String> {
    let levels = [
        snapshot.metal_mine,
        snapshot.crystal_mine,
        snapshot.deuterium_synthesizer,
    ];
    let steps = |index: usize| {
        let min = if levels[index] > 0 {
            0
        } else {
            snapshot.percentages.0[index]
        };
        let max = if levels[index] > 0 { 100 } else { min };
        (min..=max).rev().step_by(10)
    };
    let ranges = [steps(0), steps(1), steps(2)];
    let mut best = None;
    let mut best_split = [0; 3];
    let mut best_income = f64::NEG_INFINITY;
    // At most 11³ combinations. Use the actual reactor duty cycle for each:
    // throttling the synthesizer can also reduce supply with an empty tank.
    for metal in ranges[0].clone() {
        for crystal in ranges[1].clone() {
            for deuterium in ranges[2].clone() {
                let mines = [metal, crystal, deuterium];
                let mut split = mines;
                split.sort_unstable();
                if split < best_split {
                    continue;
                }
                snapshot.percentages.0[..3].copy_from_slice(&mines);
                let candidate = calculate_resource_materialization(snapshot)?;
                if candidate.energy_supply < candidate.energy_demand
                    || candidate.production_factor < 1.0
                {
                    continue;
                }
                let income = candidate.metal_per_hour
                    + candidate.crystal_per_hour
                    + candidate.deuterium_per_hour;
                if split > best_split || income > best_income {
                    best = Some(candidate);
                    best_split = split;
                    best_income = income;
                }
            }
        }
    }
    best.ok_or_else(|| "No feasible production percentages".to_string())
}

async fn active_owner(
    transaction: &crate::cached::Transaction<'_>,
    owner: i32,
    lock: bool,
) -> Result<(), Error> {
    let clause = if lock { "FOR SHARE" } else { "" };
    transaction
        .query_opt(
            &format!(
                "SELECT id FROM users WHERE id = $1 AND NOT is_banned
               AND NOT privacy_restriction_active AND NOT privacy_erasure_pending
               AND privacy_erased_at IS NULL AND NOT COALESCE(is_locked, FALSE)
               AND COALESCE(account_status, 'active') = 'active' {clause}"
            ),
            &[&owner],
        )
        .await
        .map_err(map_write_db_error)?
        .ok_or(Error::NotFound)?;
    Ok(())
}

impl Database {
    pub async fn gameplay_preview_production_percentages(
        &self,
        user_id: &str,
        planet_id: &str,
        percentages: &BTreeMap<String, i32>,
        auto_balance: bool,
    ) -> Result<GameplayResourceProjectionRow, Error> {
        let rates = Percentages::checked(percentages)?;
        let planet = parse_id(planet_id)?;
        let owner = parse_id(user_id)?;
        let (mut snapshot, loot_fraction) = {
            let mut client = self
                .pool
                .get()
                .await
                .map_err(|e| Error::Database(e.to_string()))?;
            let transaction = client
                .build_transaction()
                .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
                .read_only(true)
                .start()
                .await
                .map_err(map_write_db_error)?;
            active_owner(&transaction, owner, false).await?;
            let current = preview_snapshot(&transaction, owner, planet).await?;
            transaction.commit().await.map_err(map_write_db_error)?;
            current
        };
        snapshot.percentages = rates;
        let production = if auto_balance {
            balanced(snapshot)
        } else {
            calculate_resource_materialization(snapshot)
        }
        .map_err(Error::Database)?;
        Ok(GameplayResourceProjectionRow {
            loot_fraction,
            ..resource_projection_row(production, false).map_err(Error::Database)?
        })
    }

    pub async fn gameplay_set_production_percentages(
        &self,
        user_id: &str,
        planet_id: &str,
        percentages: &BTreeMap<String, i32>,
        command_id: &str,
    ) -> Result<(), Error> {
        let rates = Percentages::checked(percentages)?;
        let planet = parse_id(planet_id)?;
        let owner = parse_id(user_id)?;
        let command = OrderCommand::new(
            user_id,
            Some(command_id),
            &[
                "production",
                planet_id,
                &rates.0.map(|n| n.to_string()).join(","),
            ],
        )?
        .ok_or_else(|| Error::Invalid("commandId is required".into()))?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| Error::Database(e.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        if let Err(error) = take_key(&transaction, Some(&command)).await {
            if error != Error::StaleState {
                return Err(error);
            }
            transaction.rollback().await.map_err(map_write_db_error)?;
            drop(client);
            return self
                .order_answer(Some(&command))
                .await?
                .map(|_| ())
                .ok_or(error);
        }
        // Vacation takes the owner lock before the planets in the same order.
        active_owner(&transaction, owner, true).await?;
        let (stock, now) = materialize_planet(&transaction, owner, planet, None).await?;
        stock.refuse_vacation()?;
        let mut settled = now.settled;
        if settled.percentages != rates {
            settled.percentages = rates;
            let energy = calculate_resource_materialization(settled)
                .map_err(Error::Database)?
                .energy;
            transaction
                .execute(
                    "UPDATE planets SET production_percentages = $2, energy = $3 WHERE id = $1",
                    &[&planet, &&rates.0[..], &energy],
                )
                .await
                .map_err(map_write_db_error)?;
            transaction
                .execute(
                    "INSERT INTO live_events (user_id, event_type, payload)
                     VALUES ($1, 'production.changed', jsonb_build_object('planetId', $2::INTEGER))",
                    &[&owner, &planet],
                )
                .await
                .map_err(map_write_db_error)?;
        }
        keep_answer(&transaction, &command, serde_json::Value::Bool(true)).await?;
        transaction.commit().await.map_err(map_write_db_error)
    }
}
