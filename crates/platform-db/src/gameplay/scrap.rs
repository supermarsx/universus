//! Dismantle installed units only. No movement, refund to a different world,
//! production credit for recycled materials or partial overflow payouts.
use game_economy::{Unit, UnitClass};
use serde_json::{json, Value};

use super::commands::{keep_answer, take_key, OrderCommand};
use super::score::lower_score_for_units;
use super::settle::materialize_planet;
use super::types::{map_write_db_error, parse_id, GameplayWriteError as Error};
use crate::cached::Cached;
use crate::Database;

const POLICY: &str = "
    SELECT CASE WHEN COALESCE(u.game_settings->>enabled.parameter_key,enabled.current_value)='true'
                     AND NOT universe_is_held(u.id)
                THEN COALESCE(u.game_settings->>rate.parameter_key,rate.current_value)::INT
                ELSE 0 END AS percent
    FROM planets p JOIN universes u ON u.id=p.universe_id
    JOIN config_parameters enabled ON enabled.parameter_key='gameplay.scrap_enabled'
    JOIN config_parameters rate ON rate.parameter_key='gameplay.scrap_percent'
    WHERE p.id=$1 AND p.user_id=$2";

fn returned(cost: i64, quantity: i64, percent: i32) -> Result<i64, Error> {
    let amount = i128::from(cost) * i128::from(quantity) * i128::from(percent) / 100;
    i64::try_from(amount).map_err(|_| Error::Invalid("Invalid scrap quantity".into()))
}

impl Database {
    pub async fn scrap_percent(&self, user: &str, planet: &str) -> Result<i32, Error> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| Error::Database(e.to_string()))?;
        client
            .query_opt(POLICY, &[&parse_id(planet)?, &parse_id(user)?])
            .await
            .map_err(map_write_db_error)?
            .map(|row| row.get("percent"))
            .ok_or(Error::NotFound)
    }

    /// Without confirmation, simulate the transaction and roll it back.
    /// With confirmation, bind the command to the inventory and rate reviewed.
    pub async fn gameplay_scrap(
        &self,
        user: &str,
        planet: &str,
        unit: Unit,
        quantity: i64,
        confirmation: Option<(&str, i64, i32)>,
    ) -> Result<Value, Error> {
        if unit.class() == UnitClass::Missile || !(1..=1_000_000_000).contains(&quantity) {
            return Err(Error::Invalid("Invalid scrap order".into()));
        }
        let (owner, site) = (parse_id(user)?, parse_id(planet)?);
        let command = if let Some((id, owned, rate)) = confirmation {
            OrderCommand::new(
                user,
                Some(id),
                &[
                    "scrap",
                    planet,
                    unit.key(),
                    &quantity.to_string(),
                    &owned.to_string(),
                    &rate.to_string(),
                ],
            )?
        } else {
            None
        };
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| Error::Database(e.to_string()))?;
        let tx = if confirmation.is_some() {
            client.transaction().await
        } else {
            client
                .build_transaction()
                .read_only(true)
                .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
                .start()
                .await
        }
        .map_err(map_write_db_error)?;
        if let Err(error) = take_key(&tx, command.as_ref()).await {
            if error != Error::StaleState {
                return Err(error);
            }
            tx.rollback().await.map_err(map_write_db_error)?;
            drop(client);
            return self.order_answer(command.as_ref()).await?.ok_or(error);
        }
        super::production::active_owner(&tx, owner, confirmation.is_some()).await?;
        let policy = if confirmation.is_some() {
            format!("{POLICY} FOR SHARE OF u,enabled,rate")
        } else {
            POLICY.into()
        };
        let percent: i32 = tx
            .query_opt(&policy, &[&site, &owner])
            .await
            .map_err(map_write_db_error)?
            .ok_or(Error::NotFound)?
            .get("percent");
        if !(1..=100).contains(&percent) {
            return Err(Error::Conflict("scrap_disabled".into()));
        }
        // Settle at the old energy/production rate before removing satellites
        // or excavators. This locks the planet against fleet and queue changes.
        let (locked, stock) = if confirmation.is_some() {
            materialize_planet(&tx, owner, site, None).await?
        } else {
            let (planet, stock, _, _) =
                super::settle::planet_accrual(&tx, owner, site, None, false).await?;
            (planet, stock)
        };
        locked.refuse_vacation()?;
        let key = unit.key();
        let owned: i64 = tx
            .query_one(
                &format!(
                    "SELECT COALESCE({key},0)::BIGINT FROM planets WHERE id=$1 AND user_id=$2"
                ),
                &[&site, &owner],
            )
            .await
            .map_err(map_write_db_error)?
            .get(0);
        if quantity > owned
            || confirmation.is_some_and(|(_, count, rate)| count != owned || rate != percent)
        {
            return Err(Error::Conflict("scrap_changed".into()));
        }
        let cost = unit.spec().cost;
        let metal = returned(cost.metal, quantity, percent)?;
        let crystal = returned(cost.crystal, quantity, percent)?;
        let deuterium = returned(cost.deuterium, quantity, percent)?;
        let fits = [
            (metal, locked.metal, stock.metal_storage),
            (crystal, locked.crystal, stock.crystal_storage),
            (deuterium, locked.deuterium, stock.deuterium_storage),
        ]
        .into_iter()
        .all(|(gain, now, cap)| gain == 0 || gain <= cap.saturating_sub(now));
        let answer = json!({"unit":key,"quantity":quantity,"owned":owned,"percent":percent,"fits":fits,
            "refund":{"metal":metal,"crystal":crystal,"deuterium":deuterium}});
        let Some(command) = command else {
            tx.rollback().await.map_err(map_write_db_error)?;
            return Ok(answer);
        };
        if !fits {
            return Err(Error::Conflict("scrap_storage".into()));
        }
        let changed = tx
            .execute(
                &format!(
                    "UPDATE planets SET {key}={key}-$3::BIGINT,metal=COALESCE(metal,0)+$4::BIGINT,
             crystal=COALESCE(crystal,0)+$5::BIGINT,deuterium=COALESCE(deuterium,0)+$6::BIGINT
             WHERE id=$1 AND user_id=$2 AND {key} >= $3::BIGINT"
                ),
                &[&site, &owner, &quantity, &metal, &crystal, &deuterium],
            )
            .await
            .map_err(map_write_db_error)?;
        if changed != 1 {
            return Err(Error::StaleState);
        }
        lower_score_for_units(&tx, owner, &[(unit, quantity)]).await?;
        if matches!(unit, Unit::SolarSatellite | Unit::Excavator)
            || deuterium > 0 && locked.deuterium == 0
        {
            materialize_planet(&tx, owner, site, None).await?;
        }
        tx.execute(
            "INSERT INTO live_events (user_id,event_type,payload)
                    VALUES ($1,'production.changed',jsonb_build_object('planetId',$2::INTEGER))",
            &[&owner, &site],
        )
        .await
        .map_err(map_write_db_error)?;
        keep_answer(&tx, &command, answer.clone()).await?;
        tx.commit().await.map_err(map_write_db_error)?;
        Ok(answer)
    }
}
