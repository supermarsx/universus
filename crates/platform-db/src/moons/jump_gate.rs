//! Jumps between two moons of a player (section 4.3 of the moon mechanics).

use std::collections::BTreeMap;

use game_economy::Unit;
use game_moon::mechanics::{check_jump, Gate, JumpError};

use super::{db_error, last_use, MoonActionError};
use crate::config::load_balance_for_user;
use crate::{lock_players, Database};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateJump {
    pub ships: BTreeMap<String, i64>,
    /// Both gates need this long.
    pub cooldown_seconds: i64,
}

impl Database {
    /// Move ships from one gate to the other at once. Resources stay where they
    /// are, and no fuel is used.
    pub async fn jump_ships(
        &self,
        user_id: &str,
        from_moon_id: i32,
        to_moon_id: i32,
        ships: &BTreeMap<String, i64>,
    ) -> Result<GateJump, MoonActionError> {
        let user_id = user_id
            .parse::<i32>()
            .map_err(|_| MoonActionError::NotFound)?;
        let mut chosen = BTreeMap::new();
        for (name, count) in ships {
            let unit =
                Unit::parse(name).map_err(|_| refused(&JumpError::CannotJump(name.clone())))?;
            if chosen.insert(unit.key().to_string(), *count).is_some() {
                return Err(MoonActionError::Invalid(format!("{unit} is listed twice")));
            }
        }
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| MoonActionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(db_error)?;
        // First the player, as fleets do: they can lock two moons in any order.
        lock_players(&transaction, &[user_id]).await?;
        let on_vacation = transaction
            .query_opt("SELECT vacation_mode FROM users WHERE id = $1", &[&user_id])
            .await
            .map_err(db_error)?
            .ok_or(MoonActionError::NotFound)?
            .get::<_, bool>("vacation_mode");
        let moons = transaction
            .query(
                "SELECT id FROM moons
                 WHERE id = ANY($1) AND user_id = $2 AND destroyed_at IS NULL
                 ORDER BY id FOR UPDATE",
                &[&vec![from_moon_id, to_moon_id], &user_id],
            )
            .await
            .map_err(db_error)?;
        let found = |id: i32| moons.iter().any(|row| row.get::<_, i32>("id") == id);
        if !found(from_moon_id) || !found(to_moon_id) {
            return Err(MoonActionError::NotFound);
        }
        if on_vacation {
            return Err(MoonActionError::Conflict(
                "A jump is not possible in vacation mode".to_string(),
            ));
        }
        let rules = load_balance_for_user(&*transaction, user_id)
            .await
            .map_err(|error| MoonActionError::Database(error.to_string()))?
            .moon;
        // A statement after the locks, so it sees the last jump of either gate.
        let gates = transaction
            .query(
                "SELECT id, COALESCE(jump_gate, 0) AS level,
                        FLOOR(EXTRACT(EPOCH FROM
                            clock_timestamp() AT TIME ZONE 'UTC' - last_jump_time))::BIGINT
                          AS jump_age
                 FROM moons WHERE id = ANY($1)",
                &[&vec![from_moon_id, to_moon_id]],
            )
            .await
            .map_err(db_error)?;
        let gate = |id: i32| {
            gates
                .iter()
                .find(|row| row.get::<_, i32>("id") == id)
                .map(|row| Gate {
                    moon_id: i64::from(id),
                    owner_id: i64::from(user_id),
                    level: row.get("level"),
                    last_used_at: last_use(row.get("jump_age")),
                })
                .ok_or(MoonActionError::NotFound)
        };
        check_jump(
            &gate(from_moon_id)?,
            &gate(to_moon_id)?,
            chosen.iter().map(|(name, count)| (name.as_str(), *count)),
            0,
            &rules,
        )
        .map_err(|error| refused(&error))?;

        // The names are keys of the rules, which are also the columns.
        let assignments = |sign: char| {
            chosen
                .iter()
                .map(|(ship, count)| format!("{ship} = {ship} {sign} {count}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let present = chosen
            .iter()
            .map(|(ship, count)| format!("{ship} >= {count}"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let departed = assignments('-');
        let arrived = assignments('+');
        let left = transaction
            .execute(
                &format!(
                    "UPDATE moons SET last_jump_time = clock_timestamp() AT TIME ZONE 'UTC',
                            {departed}
                     WHERE id = $1 AND {present}"
                ),
                &[&from_moon_id],
            )
            .await
            .map_err(db_error)?;
        if left != 1 {
            return Err(MoonActionError::Invalid(
                "There are not that many ships on the moon".to_string(),
            ));
        }
        transaction
            .execute(
                &format!(
                    "UPDATE moons SET last_jump_time = clock_timestamp() AT TIME ZONE 'UTC',
                            {arrived}
                     WHERE id = $1"
                ),
                &[&to_moon_id],
            )
            .await
            .map_err(db_error)?;
        transaction.commit().await.map_err(db_error)?;
        Ok(GateJump {
            ships: chosen,
            cooldown_seconds: rules.jump_gate_cooldown_seconds,
        })
    }
}

fn refused(error: &JumpError) -> MoonActionError {
    match error {
        JumpError::CoolingDown { moon_id, seconds } => MoonActionError::Waiting {
            reason: format!("The jump gate of moon {moon_id} is recharging"),
            seconds: *seconds,
        },
        JumpError::NoGate { .. } => MoonActionError::Conflict(error.to_string()),
        JumpError::NotOwned => MoonActionError::NotFound,
        JumpError::SameMoon | JumpError::NoShips | JumpError::CannotJump(_) => {
            MoonActionError::Invalid(error.to_string())
        }
    }
}
