//! Which shard has the row that a number names. Every shard gives numbers of
//! its own. One that was a game by itself before may have the same as another,
//! and then nobody can tell which row is meant.

use std::sync::Arc;

use crate::{Database, Shard, ShardMovePhase, ShardRouter};

use super::MoveError;

/// Tables whose numbers are in addresses of staff routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Numbered {
    Account,
    BanAppeal,
    Case,
    ChatLine,
    ConstructionOrder,
    Finding,
    Fleet,
    Grant,
    Message,
    PaymentDifference,
    PaymentOrder,
    Planet,
    PrivacyRequest,
    Purchase,
    ResearchOrder,
    ShipyardOrder,
    StaffView,
}

impl Numbered {
    pub fn table(self) -> &'static str {
        match self {
            Self::Account => "users",
            Self::BanAppeal => "ban_appeals",
            Self::Case => "moderation_cases",
            Self::ChatLine => "chat_messages",
            Self::ConstructionOrder => "construction_queue",
            Self::Finding => "antiabuse_findings",
            Self::Fleet => "fleets",
            Self::Grant => "staff_grants",
            Self::Message => "communication_outbox",
            Self::PaymentDifference => "payment_differences",
            Self::PaymentOrder => "payment_orders",
            Self::Planet => "planets",
            Self::PrivacyRequest => "gdpr_requests",
            Self::Purchase => "premium_purchases",
            Self::ResearchOrder => "research_queue",
            Self::ShipyardOrder => "shipyard_queue",
            Self::StaffView => "staff_views",
        }
    }
}

#[derive(Debug)]
pub enum NumberError {
    /// Several shards have it.
    Ambiguous,
    Unavailable(String),
}

impl From<MoveError> for NumberError {
    fn from(error: MoveError) -> Self {
        Self::Unavailable(error.to_string())
    }
}

impl Database {
    /// Whether the row is here. An entry that stands for somebody of another
    /// shard is none.
    pub async fn has_number(&self, what: Numbered, number: i64) -> Result<bool, MoveError> {
        let own = match what {
            Numbered::Account => "AND universe_id <> 0",
            _ => "",
        };
        Ok(self
            .pool
            .get()
            .await?
            .query_one(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM {} WHERE id = $1::BIGINT {own})",
                    what.table()
                ),
                &[&number],
            )
            .await?
            .get(0))
    }

    /// The universe of an account or a privacy request that is here.
    pub async fn universe_of_number(
        &self,
        what: Numbered,
        number: i64,
    ) -> Result<Option<i64>, MoveError> {
        if !matches!(what, Numbered::Account | Numbered::PrivacyRequest) {
            return Ok(None);
        }
        Ok(self
            .pool
            .get()
            .await?
            .query_opt(
                &format!(
                    "SELECT universe_id FROM {} WHERE id = $1::BIGINT AND universe_id <> 0",
                    what.table()
                ),
                &[&number],
            )
            .await?
            .map(|row| row.get(0)))
    }
}

impl ShardRouter {
    /// The shard with this row. All have to answer: if one does not, it could
    /// be the one, or have the same number.
    pub async fn shard_with(
        &self,
        what: Numbered,
        number: i64,
    ) -> Result<Option<Arc<Shard>>, NumberError> {
        if let Some(only) = self.only_shard() {
            return Ok(Some(only.clone()));
        }
        let mut found = Vec::new();
        let mut silent = None;
        for shard in self.shards() {
            let known = match self.usable(shard).await {
                Ok(()) => shard
                    .database()
                    .has_number(what, number)
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            match known {
                Ok(true) => found.push(shard.clone()),
                Ok(false) => {}
                Err(cause) => silent = Some(cause),
            }
        }
        if found.len() < 2 {
            return match silent {
                Some(cause) => Err(NumberError::Unavailable(cause)),
                None => Ok(found.pop()),
            };
        }
        // While a universe moves, its rows are in two places. Players and staff
        // use those where the directory says it is.
        let moving = self.universe_moves().await?.into_iter().find(|one| {
            !matches!(one.phase, ShardMovePhase::Done | ShardMovePhase::Cancelled)
                && found.iter().all(|shard| {
                    [&one.source_shard_id, &one.target_shard_id]
                        .iter()
                        .any(|id| id.as_str() == shard.shard_id())
                })
        });
        let Some(moving) = moving else {
            return Err(NumberError::Ambiguous);
        };
        self.shard_of_universe_now(moving.universe_id)
            .await
            .map_err(|error| NumberError::Unavailable(error.to_string()))
    }
}
