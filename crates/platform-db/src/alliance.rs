//! Alliances (ALL-001 to ALL-014).
//!
//! Every action locks the alliance, reads the caller's rank and rights under
//! that lock, and makes its change in the same transaction. So a right that was
//! taken away a moment ago is gone, and two actions never act on the same old
//! state.
//!
//! Lock order: alliances by id, then accounts, then planets by id. Only
//! founding an alliance starts with the account, as there is no alliance yet.
//!
//! `users.alliance_id` repeats `alliance_members` for the many readers that
//! need it. Only [`members::add_member`] and [`members::remove_member`] change
//! either of them.

mod diplomacy;
mod members;
mod operations;
mod pages;
mod treasury;

pub use diplomacy::*;
pub use members::*;
pub use pages::*;
pub use treasury::*;

use std::collections::BTreeSet;
use std::fmt;

use game_alliance::{AllianceRank, AllianceRight};
use tokio_postgres::error::SqlState;
use tokio_postgres::GenericClient;

use crate::cached::Transaction;
use crate::fleet::types::{UNIVERSE_MERGING, UNIVERSE_NOT_ONLINE};
use crate::{MergeAnnouncement, UniversePlayAccess};

use crate::{notify, GameplayWriteError, NotificationInput, NotifyError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllianceError {
    /// No such alliance, application, member or proposal for this caller.
    NotFound(&'static str),
    /// The caller is in no alliance.
    NotMember,
    /// The caller's rank does not allow it.
    Forbidden(&'static str),
    /// The present state does not allow it.
    Conflict(&'static str),
    /// A merge of the universe is announced: no new transports.
    UniverseMerging(Box<MergeAnnouncement>),
    /// The universe left play after the request was let in.
    UniverseNotOnline(Box<UniversePlayAccess>),
    Invalid(String),
    InsufficientResources,
    /// More than the daily limit. Holds what is still possible today.
    LimitReached {
        remaining: i64,
    },
    /// Rolled back because of a concurrent change. The same call may succeed.
    Retryable(String),
    Database(String),
}

impl fmt::Display for AllianceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(what) => write!(formatter, "{what} not found"),
            Self::NotMember => formatter.write_str("You are not in an alliance"),
            Self::Forbidden(message) | Self::Conflict(message) => formatter.write_str(message),
            Self::UniverseMerging(_) => formatter.write_str(UNIVERSE_MERGING),
            Self::UniverseNotOnline(_) => formatter.write_str(UNIVERSE_NOT_ONLINE),
            Self::Invalid(message) => formatter.write_str(message),
            Self::InsufficientResources => formatter.write_str("Not enough resources"),
            Self::LimitReached { remaining } => write!(
                formatter,
                "Daily treasury limit reached; {remaining} more resources are possible now"
            ),
            Self::Retryable(error) => write!(formatter, "concurrent change: {error}"),
            Self::Database(error) => write!(formatter, "alliance database error: {error}"),
        }
    }
}

impl std::error::Error for AllianceError {}

impl From<tokio_postgres::Error> for AllianceError {
    fn from(error: tokio_postgres::Error) -> Self {
        let text = error
            .as_db_error()
            .map_or_else(|| error.to_string(), |error| error.message().to_string());
        match error.code() {
            Some(
                &SqlState::T_R_DEADLOCK_DETECTED
                | &SqlState::T_R_SERIALIZATION_FAILURE
                | &SqlState::LOCK_NOT_AVAILABLE,
            ) => Self::Retryable(text),
            _ => Self::Database(text),
        }
    }
}

impl From<deadpool_postgres::PoolError> for AllianceError {
    fn from(error: deadpool_postgres::PoolError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<NotifyError> for AllianceError {
    fn from(error: NotifyError) -> Self {
        match error {
            NotifyError::Database(error) => error.into(),
            other => Self::Database(other.to_string()),
        }
    }
}

impl From<GameplayWriteError> for AllianceError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::NotFound => Self::NotFound("Planet"),
            GameplayWriteError::InsufficientResources => Self::InsufficientResources,
            GameplayWriteError::Retryable(error) => Self::Retryable(error),
            other => Self::Database(format!("{other:?}")),
        }
    }
}

type AllianceResult<T> = Result<T, AllianceError>;

// ---------------------------------------------------------------------------
// What other parts of the game ask
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackRule {
    Allowed,
    /// Both are in one alliance.
    SameAlliance,
    /// Their alliances have a pact.
    Pact,
}

/// Whether one player may attack the other, as far as alliances decide it.
/// Ask in the transaction that launches the fleet.
pub async fn alliance_attack_rule<C>(
    client: &C,
    attacker_id: i32,
    defender_id: i32,
) -> AllianceResult<AttackRule>
where
    C: GenericClient + Sync,
{
    let row = client
        .query_opt(
            "SELECT attacker.alliance_id = defender.alliance_id AS same_alliance,
                    EXISTS (
                        SELECT 1 FROM diplomatic_relations AS relation
                        WHERE relation.alliance_id
                                  = LEAST(attacker.alliance_id, defender.alliance_id)
                          AND relation.target_alliance_id
                                  = GREATEST(attacker.alliance_id, defender.alliance_id)
                          AND attacker.alliance_id IS NOT NULL
                          AND defender.alliance_id IS NOT NULL
                          AND relation.status = 'alliance'
                          AND relation.terminated_at IS NULL
                    ) AS pact
             FROM users AS attacker, users AS defender
             WHERE attacker.id = $1 AND defender.id = $2",
            &[&attacker_id, &defender_id],
        )
        .await?
        .ok_or(AllianceError::NotFound("Player"))?;
    Ok(
        if row.get::<_, Option<bool>>("same_alliance") == Some(true) {
            AttackRule::SameAlliance
        } else if row.get("pact") {
            AttackRule::Pact
        } else {
            AttackRule::Allowed
        },
    )
}

/// Whether two players may join in one battle on the same side (ACS-001).
pub async fn alliance_may_fight_together<C>(
    client: &C,
    player_a: i32,
    player_b: i32,
) -> AllianceResult<bool>
where
    C: GenericClient + Sync,
{
    alliance_attack_rule(client, player_a, player_b)
        .await
        .map(|rule| rule != AttackRule::Allowed)
}

/// The alliance whose chat this player may read and write, if any (CHT-004).
/// It changes the moment a player joins or leaves, so ask for every line.
pub async fn alliance_chat_membership<C>(client: &C, user_id: i32) -> AllianceResult<Option<i32>>
where
    C: GenericClient + Sync,
{
    Ok(client
        .query_opt(
            "SELECT alliance_id FROM alliance_members WHERE user_id = $1",
            &[&user_id],
        )
        .await?
        .map(|row| row.get("alliance_id")))
}

// ---------------------------------------------------------------------------
// Locking and rights
// ---------------------------------------------------------------------------

/// The caller of an action, read under the lock of the alliance.
struct Actor {
    alliance_id: i32,
    rank: AllianceRank,
    rights: BTreeSet<AllianceRight>,
    tag: String,
}

impl Actor {
    fn require(&self, right: AllianceRight) -> AllianceResult<()> {
        if self.rights.contains(&right) {
            Ok(())
        } else {
            Err(AllianceError::Forbidden(
                "Your rank in the alliance does not allow this",
            ))
        }
    }

    fn require_rank(&self, rank: AllianceRank) -> AllianceResult<()> {
        if self.rank >= rank {
            Ok(())
        } else {
            Err(AllianceError::Forbidden(
                "Your rank in the alliance does not allow this",
            ))
        }
    }
}

/// Locks the caller's alliance, and `other` for actions between two.
async fn lock_actor(
    transaction: &Transaction<'_>,
    user_id: i32,
    other: Option<i32>,
) -> AllianceResult<Actor> {
    let alliance_id = alliance_chat_membership(&**transaction, user_id)
        .await?
        .ok_or(AllianceError::NotMember)?;
    if other == Some(alliance_id) {
        return Err(AllianceError::Invalid(
            "This is your own alliance".to_string(),
        ));
    }
    let mut ids = vec![alliance_id];
    ids.extend(other);
    ids.sort_unstable();
    for id in ids {
        lock_alliance(transaction, id).await?;
    }
    // The first read was not protected; what counts is the row under the lock.
    let row = transaction
        .query_opt(
            "SELECT member.rank::TEXT AS rank, alliance.tag
             FROM alliance_members AS member
             JOIN alliances AS alliance ON alliance.id = member.alliance_id
             WHERE member.user_id = $1 AND member.alliance_id = $2",
            &[&user_id, &alliance_id],
        )
        .await?
        .ok_or(AllianceError::NotMember)?;
    let rank = rank_of(&row)?;
    Ok(Actor {
        alliance_id,
        rank,
        rights: rights_of_rank(&**transaction, alliance_id, rank).await?,
        tag: row.get("tag"),
    })
}

/// Locks an alliance that exists, then brings it up to date: wars that are over
/// end, and accounts that are gone make room.
///
/// Not `FOR UPDATE`: a battle that holds a planet refers to the alliance, and this
/// transaction may be waiting for that planet.
async fn lock_alliance(transaction: &Transaction<'_>, alliance_id: i32) -> AllianceResult<()> {
    let found = transaction
        .query_opt(
            "SELECT id FROM alliances WHERE id = $1 AND disbanded_at IS NULL FOR NO KEY UPDATE",
            &[&alliance_id],
        )
        .await?;
    if found.is_none() {
        return Err(AllianceError::NotFound("Alliance"));
    }
    diplomacy::end_due_wars(transaction, alliance_id).await?;
    if !members::replace_departed(transaction, alliance_id).await? {
        return Err(AllianceError::NotFound("Alliance"));
    }
    Ok(())
}

fn rank_of(row: &tokio_postgres::Row) -> AllianceResult<AllianceRank> {
    let rank = row.get::<_, String>("rank");
    AllianceRank::parse(&rank)
        .ok_or_else(|| AllianceError::Database(format!("unknown alliance rank {rank}")))
}

async fn rights_of_rank<C>(
    client: &C,
    alliance_id: i32,
    rank: AllianceRank,
) -> AllianceResult<BTreeSet<AllianceRight>>
where
    C: GenericClient + Sync,
{
    if rank.has_every_right() {
        return Ok(rank.default_rights());
    }
    client
        .query(
            "SELECT permission::TEXT AS permission FROM alliance_rank_permissions
             WHERE alliance_id = $1 AND rank = ($2::TEXT)::alliance_rank AND granted",
            &[&alliance_id, &rank.key()],
        )
        .await?
        .iter()
        .map(|row| {
            let right = row.get::<_, String>("permission");
            AllianceRight::parse(&right)
                .ok_or_else(|| AllianceError::Database(format!("unknown alliance right {right}")))
        })
        .collect()
}

/// A whole number from the balance settings. Missing or malformed is an error,
/// never a silent default.
async fn alliance_setting<C>(client: &C, user_id: i32, key: &str) -> AllianceResult<i64>
where
    C: GenericClient + Sync,
{
    let value = client
        .query_opt(
            "SELECT COALESCE(active_event_rules(u.id) ->> p.parameter_key,u.game_settings ->> p.parameter_key,p.current_value) AS current_value
             FROM config_parameters p JOIN users a ON a.id=$2 JOIN universes u ON u.id=a.universe_id
             WHERE p.parameter_key=$1 AND p.retired_at IS NULL",
            &[&key, &user_id],
        )
        .await?
        .and_then(|row| row.get::<_, Option<String>>("current_value"));
    value
        .as_deref()
        .and_then(|value| value.trim().parse().ok())
        .filter(|value| *value >= 0)
        .ok_or_else(|| AllianceError::Database(format!("setting {key} is missing or malformed")))
}

// ---------------------------------------------------------------------------
// Notices
// ---------------------------------------------------------------------------

struct Notice {
    kind: &'static str,
    event: &'static str,
    alliance_id: i32,
}

async fn tell(
    transaction: &Transaction<'_>,
    recipients: &[i32],
    notice: &Notice,
) -> AllianceResult<()> {
    tell_with(transaction, recipients, notice, serde_json::json!({})).await
}

/// Like [`tell`], with more facts for the translated text. Never the name of a
/// player: it would outlive the erasure of the account.
async fn tell_with(
    transaction: &Transaction<'_>,
    recipients: &[i32],
    notice: &Notice,
    facts: serde_json::Value,
) -> AllianceResult<()> {
    if recipients.is_empty() {
        return Ok(());
    }
    let tag: Option<String> = transaction
        .query_opt(
            "SELECT tag FROM alliances WHERE id = $1",
            &[&notice.alliance_id],
        )
        .await?
        .map(|row| row.get("tag"));
    for user_id in recipients {
        // A player who switched the type off is not an error.
        notify(
            transaction,
            &NotificationInput {
                reference: Some(("alliance", notice.alliance_id)),
                metadata: Some(serde_json::json!({
                    "event": notice.event,
                    "allianceId": notice.alliance_id,
                    "tag": tag,
                    "facts": facts
                })),
                ..NotificationInput::of(*user_id, notice.kind)
            },
        )
        .await?;
    }
    Ok(())
}

async fn member_ids(transaction: &Transaction<'_>, alliance_id: i32) -> AllianceResult<Vec<i32>> {
    Ok(transaction
        .query(
            "SELECT user_id FROM alliance_members WHERE alliance_id = $1 ORDER BY user_id",
            &[&alliance_id],
        )
        .await?
        .iter()
        .map(|row| row.get("user_id"))
        .collect())
}

/// Members whose rank has `right`.
async fn members_with_right(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    right: AllianceRight,
) -> AllianceResult<Vec<i32>> {
    Ok(transaction
        .query(
            "SELECT member.user_id FROM alliance_members AS member
             WHERE member.alliance_id = $1
               AND (member.rank IN ('founder', 'leader') OR EXISTS (
                    SELECT 1 FROM alliance_rank_permissions AS permission
                    WHERE permission.alliance_id = member.alliance_id
                      AND permission.rank = member.rank
                      AND permission.permission = ($2::TEXT)::alliance_permission
                      AND permission.granted))
             ORDER BY member.user_id",
            &[&alliance_id, &right.key()],
        )
        .await?
        .iter()
        .map(|row| row.get("user_id"))
        .collect())
}
