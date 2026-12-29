//! Player relocation keeps the planet ID (and therefore the moon and queues).
use super::commands::{keep_answer, take_key, OrderCommand};
use super::types::GameplayWriteError;
use crate::cached::Transaction;
use crate::config::{load_balance_for, relocation_settings, RelocationSettings};
use crate::fleet::{launch::lock_account, types::FleetWriteError};
use crate::{Database, PremiumShopError as Error};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_postgres::error::SqlState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanetRelocation {
    pub command_id: String,
    pub from_galaxy: i32,
    pub from_system: i32,
    pub from_position: i32,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    pub cost: i32,
}

impl Database {
    pub async fn planet_relocation(
        &self,
        user: i32,
        planet: i32,
        request: Option<&PlanetRelocation>,
    ) -> Result<Value, Error> {
        let command = if let Some(r) = request {
            let order = format!(
                "{planet}:{}:{}:{}:{}:{}:{}:{}",
                r.from_galaxy,
                r.from_system,
                r.from_position,
                r.galaxy,
                r.system,
                r.position,
                r.cost
            );
            OrderCommand::new(
                &user.to_string(),
                Some(&r.command_id),
                &["relocate", &order],
            )
            .map_err(|_| Error::Invalid("commandId"))?
        } else {
            None
        };
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| Error::Database(e.to_string()))?;
        let tx = client.transaction().await?;
        if let Err(e) = take_key(&tx, command.as_ref()).await {
            tx.rollback().await?;
            drop(client);
            if e == GameplayWriteError::StaleState {
                return self
                    .order_answer(command.as_ref())
                    .await
                    .map_err(|_| Error::Conflict("relocation_changed"))?
                    .ok_or(Error::Conflict("relocation_changed"));
            }
            return Err(e.into());
        }
        let world: i64 = tx
            .query_opt(
                "SELECT universe_id FROM planets WHERE id=$1 AND user_id=$2",
                &[&planet, &user],
            )
            .await?
            .ok_or(Error::NotFound("planet"))?
            .get(0);
        if request.is_some() {
            tx.query_one("SELECT id FROM universes WHERE id=$1 FOR SHARE", &[&world])
                .await?;
            tx.query("SELECT parameter_key FROM config_parameters WHERE parameter_key LIKE 'planets.relocation_%' FOR SHARE",&[]).await?;
        }
        let rules = relocation_settings(&tx, world)
            .await
            .map_err(Error::Database)?;
        if !rules.enabled {
            return if request.is_some() {
                Err(Error::Conflict("relocation_disabled"))
            } else {
                Ok(json!({"enabled":false,"eligible":false,"reason":"relocation_disabled"}))
            };
        }
        if request.is_some() {
            // Same order as an arrival. Launchers also lock the owner and site.
            tx.query(
                "SELECT id FROM fleets WHERE status IN ('outbound','holding','returning')
                AND (origin_planet_id=$1 OR target_planet_id=$1) ORDER BY id FOR UPDATE",
                &[&planet],
            )
            .await?;
            tx.query(
                "SELECT id FROM missile_attacks WHERE status='in_flight'
                AND (origin_planet_id=$1 OR target_planet_id=$1) ORDER BY id FOR UPDATE",
                &[&planet],
            )
            .await?;
            lock_account(&tx, user, world).await.map_err(|e| match e {
                FleetWriteError::VacationMode => Error::Conflict("relocation_vacation"),
                FleetWriteError::Database(s) => Error::Database(s),
                _ => Error::Conflict("relocation_busy"),
            })?;
            tx.query_opt(
                "SELECT id FROM planets WHERE id=$1 AND user_id=$2 AND universe_id=$3 FOR UPDATE",
                &[&planet, &user, &world],
            )
            .await?
            .ok_or(Error::NotFound("planet"))?;
        }
        let bounds = load_balance_for(&*tx, Some(world))
            .await
            .map_err(|e| Error::Database(e.to_string()))?
            .fleet;
        let (mut state, from, reason) =
            relocation_status(&tx, user, planet, &rules, &bounds).await?;
        if let (Some(r), Some(command)) = (request, command.as_ref()) {
            if rules.cost != r.cost || from != (r.from_galaxy, r.from_system, r.from_position) {
                return Err(Error::Conflict("relocation_changed"));
            }
            if let Some(reason) = reason {
                return Err(Error::Conflict(reason));
            }
            if !(1..=bounds.max_galaxies).contains(&r.galaxy)
                || !(1..=bounds.max_systems).contains(&r.system)
                || !(1..=bounds.max_positions).contains(&r.position)
                || (r.galaxy, r.system, r.position)
                    == (r.from_galaxy, r.from_system, r.from_position)
            {
                return Err(Error::Conflict("relocation_position"));
            }
            tx.execute(
                "UPDATE planets SET galaxy=$2,system=$3,position=$4 WHERE id=$1",
                &[&planet, &r.galaxy, &r.system, &r.position],
            )
            .await
            .map_err(|e| match e.code() {
                Some(&SqlState::UNIQUE_VIOLATION) => Error::Conflict("relocation_taken"),
                Some(&SqlState::CHECK_VIOLATION) => Error::Conflict("relocation_position"),
                _ => e.into(),
            })?;
            let entry:i64=tx.query_one("INSERT INTO planet_relocations
              (user_id,planet_id,old_galaxy,old_system,old_position,galaxy,system,position,cost,moved_at)
              VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,clock_timestamp()) RETURNING id",
              &[&user,&planet,&r.from_galaxy,&r.from_system,&r.from_position,&r.galaxy,&r.system,&r.position,&rules.cost]).await?.get(0);
            if rules.cost > 0 {
                crate::spend_dark_matter(
                    &tx,
                    user,
                    rules.cost,
                    "planet_relocation",
                    &entry.to_string(),
                )
                .await?;
            }
            state = relocation_status(&tx, user, planet, &rules, &bounds)
                .await?
                .0;
            keep_answer(&tx, command, state.clone()).await?;
        }
        tx.commit().await?;
        Ok(state)
    }
}

async fn relocation_status(
    tx: &Transaction<'_>,
    user: i32,
    planet: i32,
    rules: &RelocationSettings,
    bounds: &crate::config::FleetSettings,
) -> Result<(Value, (i32, i32, i32), Option<&'static str>), Error> {
    let row=tx.query_opt("SELECT p.galaxy,p.system,p.position,u.dark_matter,u.vacation_mode,u.email_verified,
      FLOOR(EXTRACT(epoch FROM clock_timestamp()))::bigint AS now_at,
      FLOOR(EXTRACT(epoch FROM u.created_at))::bigint AS created,
      (SELECT count(*) FROM planet_relocations WHERE user_id=u.id) AS moves,
      (SELECT FLOOR(EXTRACT(epoch FROM max(moved_at)))::bigint FROM planet_relocations WHERE user_id=u.id) AS last_move,
      w.state <> 'online' OR w.merged_into IS NOT NULL OR (w.launch_at>clock_timestamp()) IS TRUE
      OR universe_next_open_at(w.play_hours,statement_timestamp()) IS NOT NULL
      OR EXISTS(SELECT 1 FROM fleets WHERE status IN ('outbound','holding','returning')
         AND (origin_planet_id=p.id OR target_planet_id=p.id))
      OR EXISTS(SELECT 1 FROM missile_attacks WHERE status='in_flight'
         AND (origin_planet_id=p.id OR target_planet_id=p.id)) AS busy
      FROM planets p JOIN users u ON p.user_id=u.id AND p.universe_id=u.universe_id
      JOIN universes w ON p.universe_id=w.id WHERE p.id=$1 AND u.id=$2",&[&planet,&user]).await?.ok_or(Error::NotFound("planet"))?;
    let now: i64 = row.get("now_at");
    let expires = (rules.hours > 0)
        .then(|| row.get::<_, Option<i64>>("created").unwrap_or(0) + 3600 * i64::from(rules.hours));
    let ready = row
        .get::<_, Option<i64>>("last_move")
        .map(|at| at + 3600 * i64::from(rules.cooldown_hours))
        .filter(|at| *at > now);
    let remaining =
        (rules.limit > 0).then(|| (i64::from(rules.limit) - row.get::<_, i64>("moves")).max(0));
    let balance: i32 = row.get("dark_matter");
    let reason = if expires.is_some_and(|end| now >= end) {
        Some("relocation_expired")
    } else if remaining == Some(0) {
        Some("relocation_limit")
    } else if ready.is_some() {
        Some("relocation_cooldown")
    } else if row.get("vacation_mode") {
        Some("relocation_vacation")
    } else if row.get("busy")
        || crate::planet_has_open_trade(&**tx, planet)
            .await
            .map_err(|e| Error::Database(e.to_string()))?
    {
        Some("relocation_busy")
    } else if rules.cost > 0
        && (!row.get::<_, bool>("email_verified")
            || match crate::premium::require_purchase_factor(tx, user).await {
                Ok(()) => false,
                Err(Error::Conflict(_)) => true,
                Err(e) => return Err(e),
            })
    {
        Some("relocation_verification")
    } else if balance < rules.cost {
        Some("relocation_funds")
    } else {
        None
    };
    let (galaxy, system, position): (i32, i32, i32) =
        (row.get("galaxy"), row.get("system"), row.get("position"));
    Ok((
        json!({"enabled":true,"eligible":reason.is_none(),"reason":reason,"cost":rules.cost,
        "remaining":remaining,"expiresAtUnix":expires,"readyAtUnix":ready,"balance":balance,
        "maxGalaxy":bounds.max_galaxies,"maxSystem":bounds.max_systems,"maxPosition":bounds.max_positions,
        "galaxy":galaxy,"system":system,"position":position,"hours":rules.hours,"limit":rules.limit,
        "cooldownHours":rules.cooldown_hours}),
        (galaxy, system, position),
        reason,
    ))
}
