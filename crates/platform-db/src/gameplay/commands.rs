//! Orders that can safely be sent twice (ARC-009).
//!
//! The key of an order is stored in the transaction of the order, together with
//! the answer. Ask [`Database::order_answer`] first: the price and level of an
//! order depend on what the first one changed. [`Database::order_once`] settles
//! what two requests at the same moment do.

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_postgres::types::Json;

use crate::cached::{Cached, Transaction};

use super::site::Site;
use super::types::{
    map_write_db_error, parse_id, GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
};
use crate::Database;

const MAX_KEY_LENGTH: usize = 64;

/// The key of one order, and what was ordered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderCommand {
    user_id: i32,
    id: String,
    fingerprint: [u8; 32],
}

impl OrderCommand {
    /// `None` if the request has no key. `order` says everything the player
    /// chose: the kind of order, the place, the item and the number.
    pub fn new(
        user_id: &str,
        key: Option<&str>,
        order: &[&str],
    ) -> Result<Option<Self>, GameplayWriteError> {
        let Some(id) = key.map(str::trim) else {
            return Ok(None);
        };
        let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
        if id.is_empty() || id.len() > MAX_KEY_LENGTH || !id.bytes().all(allowed) {
            return Err(GameplayWriteError::Invalid(
                "commandId must have 1 to 64 letters, digits, - or _".to_string(),
            ));
        }
        let mut hasher = Sha256::new();
        for part in order {
            hasher.update((part.len() as u64).to_be_bytes());
            hasher.update(part.as_bytes());
        }
        Ok(Some(Self {
            user_id: parse_id(user_id)?,
            id: id.to_string(),
            fingerprint: hasher.finalize().into(),
        }))
    }
}

/// An order for a building, research or units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderPlace<'a> {
    Building,
    Research,
    Units,
    /// With the id of the moon.
    MoonBuilding(&'a str),
    MoonUnits(&'a str),
}

/// Makes the answer to a new order.
pub type OrderAnswer<'a> = &'a (dyn Fn(GameplayQueueRow) -> Value + Send + Sync);

/// What an order has to remember, if it has a key.
pub(crate) type Remember<'a> = Option<(&'a OrderCommand, OrderAnswer<'a>)>;

impl Database {
    /// The answer to an earlier request with this key. The same key for another
    /// order is a conflict.
    pub async fn order_answer(
        &self,
        command: Option<&OrderCommand>,
    ) -> Result<Option<Value>, GameplayWriteError> {
        let Some(command) = command else {
            return Ok(None);
        };
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let Some(row) = client
            .query_opt(
                "SELECT fingerprint, answer FROM gameplay_commands
                 WHERE user_id = $1 AND command_id = $2",
                &[&command.user_id, &command.id],
            )
            .await
            .map_err(map_write_db_error)?
        else {
            return Ok(None);
        };
        if row.get::<_, Vec<u8>>("fingerprint") != command.fingerprint {
            return Err(GameplayWriteError::Conflict(
                "This commandId was used for another order".to_string(),
            ));
        }
        Ok(row.get("answer"))
    }

    /// A shipyard batch is one command. Never publish an answer for a prefix,
    /// even if a later order fails after earlier rows were inserted.
    pub async fn order_units_once(
        &self,
        planet_id: &str,
        items: &[(game_economy::Unit, i64)],
        command: &OrderCommand,
        answer: &(dyn Fn(Vec<GameplayQueueRow>) -> Value + Send + Sync),
    ) -> Result<Value, GameplayWriteError> {
        if !(1..=32).contains(&items.len())
            || items
                .iter()
                .any(|(u, _)| u.class() == game_economy::UnitClass::Missile)
        {
            return Err(GameplayWriteError::Invalid("Invalid shipyard batch".into()));
        }
        let planet = parse_id(planet_id)?;
        let ordered = async {
            let mut client = self
                .pool
                .get()
                .await
                .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
            let transaction = client.transaction().await.map_err(map_write_db_error)?;
            take_key(&transaction, Some(command)).await?;
            // Quote under the same planet lock as payment. A simultaneous
            // building change cannot invalidate a prerequisite between rows.
            let context =
                super::settings::read_order_context(&transaction, command.user_id, planet).await?;
            let owner = command.user_id.to_string();
            let inputs = items
                .iter()
                .map(|&(unit, quantity)| {
                    super::quotes::unit_quote(&owner, &context, unit, quantity).map_err(|error| {
                        match error {
                            super::quotes::CatalogError::NotNow(reason) => {
                                GameplayWriteError::Conflict(reason)
                            }
                            error => GameplayWriteError::Invalid(error.to_string()),
                        }
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let rows =
                super::shipyard::enqueue_unit_rows(&transaction, Site::Planet(planet), &inputs)
                    .await?;
            let value = answer(rows);
            keep_answer(&transaction, command, value.clone()).await?;
            transaction.commit().await.map_err(map_write_db_error)?;
            Ok(value)
        }
        .await;
        match ordered {
            Ok(value) => Ok(value),
            Err(error) => self.order_answer(Some(command)).await?.ok_or(error),
        }
    }

    /// Gives an order and returns its answer, which a second request with the
    /// same key gets again.
    pub async fn order_once(
        &self,
        place: OrderPlace<'_>,
        input: &GameplayQueueInput,
        command: Option<&OrderCommand>,
        answer: OrderAnswer<'_>,
    ) -> Result<Value, GameplayWriteError> {
        let remember = command.map(|command| (command, answer));
        let planet = || parse_id(&input.planet_id).map(Site::Planet);
        let moon = |id: &str| parse_id(id).map(Site::Moon);
        let ordered = match place {
            OrderPlace::Building => self.enqueue_building(input, planet()?, remember).await,
            OrderPlace::MoonBuilding(id) => self.enqueue_building(input, moon(id)?, remember).await,
            OrderPlace::Research => self.enqueue_research(input, remember).await,
            OrderPlace::Units => self.enqueue_units(input, planet()?, remember).await,
            OrderPlace::MoonUnits(id) => self.enqueue_units(input, moon(id)?, remember).await,
        };
        match ordered {
            Ok(order) => Ok(answer(order)),
            // The other request with this key was faster.
            Err(error) => self.order_answer(command).await?.ok_or(error),
        }
    }
}

/// Takes the key, before anything else is locked. A request at the same moment
/// waits here until the first one is over, and is then refused.
pub(crate) async fn take_key(
    transaction: &Transaction<'_>,
    command: Option<&OrderCommand>,
) -> Result<(), GameplayWriteError> {
    let Some(command) = command else {
        return Ok(());
    };
    let taken = transaction
        .execute(
            "INSERT INTO gameplay_commands (user_id, command_id, universe_id, fingerprint)
             SELECT id, $2, universe_id, $3 FROM users WHERE id = $1
             ON CONFLICT (user_id, command_id) DO NOTHING",
            &[
                &command.user_id,
                &command.id,
                &command.fingerprint.as_slice(),
            ],
        )
        .await
        .map_err(map_write_db_error)?;
    if taken == 0 {
        return Err(GameplayWriteError::StaleState);
    }
    Ok(())
}

pub(crate) async fn keep_answer(
    transaction: &Transaction<'_>,
    command: &OrderCommand,
    answer: Value,
) -> Result<(), GameplayWriteError> {
    transaction
        .execute(
            "UPDATE gameplay_commands SET answer = $3 WHERE user_id = $1 AND command_id = $2",
            &[&command.user_id, &command.id, &Json(answer)],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}
