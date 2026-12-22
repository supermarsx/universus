//! The alliance treasury (ALL-014).
//!
//! Resources move between one of the player's planets and the treasury in one
//! transaction, together with the entry in the ledger. They do not travel by
//! fleet: an alliance has no place a fleet could fly to. Daily limits keep the
//! treasury from being a way to hide or push large amounts.

use game_alliance::AllianceRight;
use tokio_postgres::Transaction;

use super::{
    alliance_setting, lock_actor,
    members::{check_command_id, found, invalid},
    tell, AllianceError, AllianceResult, Notice,
};
use crate::gameplay::lock_planet;
use crate::Database;

const ENTRIES_MAX: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreasuryMove {
    Deposit,
    Withdrawal,
}

impl TreasuryMove {
    fn key(self) -> &'static str {
        match self {
            Self::Deposit => "deposit",
            Self::Withdrawal => "withdrawal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryMoveInput {
    /// Chosen by the caller, so that a repeated request moves nothing twice.
    pub command_id: String,
    pub planet_id: i32,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryEntryRow {
    pub id: i64,
    /// `deposit`, `withdrawal` or `payout`.
    pub kind: String,
    pub user_id: Option<i32>,
    /// `None` once the account is erased.
    pub username: Option<String>,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub metal_after: i64,
    pub crystal_after: i64,
    pub deuterium_after: i64,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreasuryView {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub may_withdraw: bool,
    /// What the caller can still move within 24 hours, all resources together.
    pub deposit_remaining: i64,
    pub withdrawal_remaining: i64,
    /// Newest first.
    pub entries: Vec<TreasuryEntryRow>,
}

impl Database {
    /// Every member may pay in; taking out needs the right to withdraw.
    pub async fn move_alliance_treasury(
        &self,
        user_id: i32,
        direction: TreasuryMove,
        input: &TreasuryMoveInput,
    ) -> AllianceResult<TreasuryEntryRow> {
        let command_id = check_command_id(&input.command_id)?;
        let amounts = [input.metal, input.crystal, input.deuterium];
        if amounts.iter().any(|amount| *amount < 0) {
            return Err(invalid("Amounts must not be negative"));
        }
        let total = amounts
            .iter()
            .try_fold(0_i64, |sum, amount| sum.checked_add(*amount))
            .ok_or_else(|| invalid("The amount is too large"))?;
        if total == 0 {
            return Err(invalid("Choose an amount"));
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // The lock of the alliance makes all moves of its treasury wait for each
        // other, so the checks below hold until the commit.
        let actor = lock_actor(&transaction, user_id, None).await?;
        if direction == TreasuryMove::Withdrawal {
            actor.require(AllianceRight::WithdrawResources)?;
        }
        if let Some(entry) = entry_by_command(&transaction, user_id, &command_id).await? {
            let same = entry.kind == direction.key()
                && [entry.metal, entry.crystal, entry.deuterium] == amounts;
            return if same {
                Ok(entry)
            } else {
                Err(AllianceError::Conflict(
                    "This commandId was used for another transfer",
                ))
            };
        }
        let vacation = transaction
            .query_one("SELECT vacation_mode FROM users WHERE id = $1", &[&user_id])
            .await?
            .get::<_, bool>("vacation_mode");
        if vacation {
            return Err(AllianceError::Conflict(
                "The treasury is closed to you while you are on vacation",
            ));
        }
        let remaining = remaining_today(&transaction, user_id, direction).await?;
        if total > remaining {
            return Err(AllianceError::LimitReached { remaining });
        }

        let planet = lock_planet(&transaction, user_id, input.planet_id, None).await?;
        let treasury = read_stock(&transaction, actor.alliance_id).await?;
        let (source, sign) = match direction {
            TreasuryMove::Deposit => ([planet.metal, planet.crystal, planet.deuterium], 1),
            TreasuryMove::Withdrawal => (treasury, -1),
        };
        if source
            .iter()
            .zip(amounts)
            .any(|(stock, amount)| *stock < amount)
        {
            return Err(AllianceError::InsufficientResources);
        }
        let changes = amounts.map(|amount| amount * sign);
        change_planet(&transaction, input.planet_id, changes.map(|change| -change)).await?;
        let after = change_stock(&transaction, actor.alliance_id, changes).await?;
        if direction == TreasuryMove::Deposit {
            transaction
                .execute(
                    "UPDATE alliance_members
                     SET metal_contributed = COALESCE(metal_contributed, 0) + $3,
                         crystal_contributed = COALESCE(crystal_contributed, 0) + $4,
                         deuterium_contributed = COALESCE(deuterium_contributed, 0) + $5,
                         last_contribution_at = CURRENT_TIMESTAMP
                     WHERE alliance_id = $1 AND user_id = $2",
                    &[
                        &actor.alliance_id,
                        &user_id,
                        &input.metal,
                        &input.crystal,
                        &input.deuterium,
                    ],
                )
                .await?;
        }
        store_entry(
            &transaction,
            actor.alliance_id,
            user_id,
            direction.key(),
            amounts,
            after,
            input.planet_id,
            Some(&command_id),
        )
        .await?;
        let entry = entry_by_command(&transaction, user_id, &command_id)
            .await?
            .ok_or_else(|| AllianceError::Database("treasury entry was not stored".to_string()))?;
        transaction.commit().await?;
        Ok(entry)
    }

    /// Stock and ledger, for members with the right to view them. `before`
    /// continues after the last entry of the previous page.
    pub async fn alliance_treasury(
        &self,
        user_id: i32,
        before: Option<i64>,
        limit: i64,
    ) -> AllianceResult<TreasuryView> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::ViewTreasury)?;
        let [metal, crystal, deuterium] = read_stock(&transaction, actor.alliance_id).await?;
        let entries = transaction
            .query(
                "SELECT entry.id, entry.kind, entry.user_id,
                        CASE WHEN account.privacy_erased_at IS NULL THEN account.username END
                            AS username,
                        entry.metal, entry.crystal, entry.deuterium,
                        entry.metal_after, entry.crystal_after, entry.deuterium_after,
                        EXTRACT(EPOCH FROM entry.created_at)::BIGINT AS created_at_unix
                 FROM alliance_treasury_entries AS entry
                 LEFT JOIN users AS account ON account.id = entry.user_id
                 WHERE entry.alliance_id = $1 AND ($2::BIGINT IS NULL OR entry.id < $2)
                 ORDER BY entry.id DESC LIMIT $3",
                &[&actor.alliance_id, &before, &limit.clamp(1, ENTRIES_MAX)],
            )
            .await?
            .iter()
            .map(map_entry)
            .collect();
        let view = TreasuryView {
            metal,
            crystal,
            deuterium,
            may_withdraw: actor.rights.contains(&AllianceRight::WithdrawResources),
            deposit_remaining: remaining_today(&transaction, user_id, TreasuryMove::Deposit)
                .await?,
            withdrawal_remaining: remaining_today(&transaction, user_id, TreasuryMove::Withdrawal)
                .await?,
            entries,
        };
        transaction.commit().await?;
        Ok(view)
    }
}

/// Divides what is left among the members of an alliance that ends, in equal
/// shares to their first planets. The first in the list also gets the rest of
/// the division. Nothing is lost while one of them has a planet.
pub(super) async fn pay_out(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    members: &[i32],
) -> AllianceResult<()> {
    let mut stock = read_stock(transaction, alliance_id).await?;
    if stock == [0, 0, 0] {
        return Ok(());
    }
    // In the order of the planets, which is the order everyone locks them in.
    let planets = transaction
        .query(
            "SELECT MIN(id) AS planet_id, user_id FROM planets
             WHERE user_id = ANY($1) GROUP BY user_id ORDER BY MIN(id)",
            &[&members],
        )
        .await?;
    let Ok(count) = i64::try_from(planets.len()) else {
        return Ok(());
    };
    if count == 0 {
        return Ok(());
    }
    let share = stock.map(|amount| amount / count);
    let rest = stock.map(|amount| amount % count);
    for (index, row) in planets.iter().enumerate() {
        let (planet_id, user_id) = (row.get::<_, i32>("planet_id"), row.get::<_, i32>("user_id"));
        let mut amounts = share;
        if index == 0 {
            for (amount, rest) in amounts.iter_mut().zip(rest) {
                *amount += rest;
            }
        }
        if amounts == [0, 0, 0] {
            continue;
        }
        lock_planet(transaction, user_id, planet_id, None).await?;
        change_planet(transaction, planet_id, amounts).await?;
        stock = change_stock(transaction, alliance_id, amounts.map(|amount| -amount)).await?;
        store_entry(
            transaction,
            alliance_id,
            user_id,
            "payout",
            amounts,
            stock,
            planet_id,
            None,
        )
        .await?;
        tell(
            transaction,
            &[user_id],
            &Notice {
                kind: "alliance_membership",
                event: "treasury_paid_out",
                title: "Your share of the treasury",
                message: &format!(
                    "You received {} metal, {} crystal and {} deuterium.",
                    amounts[0], amounts[1], amounts[2]
                ),
                alliance_id,
            },
        )
        .await?;
    }
    Ok(())
}

/// Adds to the stock of a planet that is locked and brought up to date.
pub(super) async fn change_planet(
    transaction: &Transaction<'_>,
    planet_id: i32,
    [metal, crystal, deuterium]: [i64; 3],
) -> AllianceResult<()> {
    let changed = transaction
        .execute(
            "UPDATE planets
             SET metal = COALESCE(metal, 0) + $2,
                 crystal = COALESCE(crystal, 0) + $3,
                 deuterium = COALESCE(deuterium, 0) + $4
             WHERE id = $1",
            &[&planet_id, &metal, &crystal, &deuterium],
        )
        .await?;
    found(changed, "Planet")
}

async fn read_stock(transaction: &Transaction<'_>, alliance_id: i32) -> AllianceResult<[i64; 3]> {
    let row = transaction
        .query_one(
            "SELECT metal_treasury, crystal_treasury, deuterium_treasury
             FROM alliances WHERE id = $1",
            &[&alliance_id],
        )
        .await?;
    Ok([0, 1, 2].map(|column: usize| row.get(column)))
}

/// Returns the new stock. The schema refuses one below zero.
async fn change_stock(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    [metal, crystal, deuterium]: [i64; 3],
) -> AllianceResult<[i64; 3]> {
    let row = transaction
        .query_one(
            "UPDATE alliances
             SET metal_treasury = metal_treasury + $2,
                 crystal_treasury = crystal_treasury + $3,
                 deuterium_treasury = deuterium_treasury + $4
             WHERE id = $1
             RETURNING metal_treasury, crystal_treasury, deuterium_treasury",
            &[&alliance_id, &metal, &crystal, &deuterium],
        )
        .await?;
    Ok([0, 1, 2].map(|column: usize| row.get(column)))
}

#[allow(clippy::too_many_arguments)]
async fn store_entry(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
    kind: &str,
    [metal, crystal, deuterium]: [i64; 3],
    [metal_after, crystal_after, deuterium_after]: [i64; 3],
    planet_id: i32,
    command_id: Option<&str>,
) -> AllianceResult<()> {
    transaction
        .execute(
            "INSERT INTO alliance_treasury_entries
                (alliance_id, user_id, kind, metal, crystal, deuterium,
                 metal_after, crystal_after, deuterium_after, planet_id, command_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            &[
                &alliance_id,
                &user_id,
                &kind,
                &metal,
                &crystal,
                &deuterium,
                &metal_after,
                &crystal_after,
                &deuterium_after,
                &planet_id,
                &command_id,
            ],
        )
        .await?;
    Ok(())
}

/// The limit follows the player, not the alliance: changing alliance does not
/// start it again.
async fn remaining_today(
    transaction: &Transaction<'_>,
    user_id: i32,
    direction: TreasuryMove,
) -> AllianceResult<i64> {
    let limit = alliance_setting(
        transaction,
        match direction {
            TreasuryMove::Deposit => "alliance.treasury_daily_deposit",
            TreasuryMove::Withdrawal => "alliance.treasury_daily_withdrawal",
        },
    )
    .await?;
    let moved = transaction
        .query_one(
            "SELECT LEAST(COALESCE(SUM(metal::NUMERIC + crystal + deuterium), 0),
                          9223372036854775807)::BIGINT AS moved
             FROM alliance_treasury_entries
             WHERE user_id = $1 AND kind = $2 AND created_at > now() - INTERVAL '24 hours'",
            &[&user_id, &direction.key()],
        )
        .await?
        .get::<_, i64>("moved");
    Ok(limit.saturating_sub(moved).max(0))
}

async fn entry_by_command(
    transaction: &Transaction<'_>,
    user_id: i32,
    command_id: &str,
) -> AllianceResult<Option<TreasuryEntryRow>> {
    Ok(transaction
        .query_opt(
            "SELECT entry.id, entry.kind, entry.user_id, account.username,
                    entry.metal, entry.crystal, entry.deuterium,
                    entry.metal_after, entry.crystal_after, entry.deuterium_after,
                    EXTRACT(EPOCH FROM entry.created_at)::BIGINT AS created_at_unix
             FROM alliance_treasury_entries AS entry
             JOIN users AS account ON account.id = entry.user_id
             WHERE entry.user_id = $1 AND entry.command_id = $2",
            &[&user_id, &command_id],
        )
        .await?
        .as_ref()
        .map(map_entry))
}

fn map_entry(row: &tokio_postgres::Row) -> TreasuryEntryRow {
    TreasuryEntryRow {
        id: row.get("id"),
        kind: row.get("kind"),
        user_id: row.get("user_id"),
        username: row.get("username"),
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        metal_after: row.get("metal_after"),
        crystal_after: row.get("crystal_after"),
        deuterium_after: row.get("deuterium_after"),
        created_at_unix: row.get("created_at_unix"),
    }
}
