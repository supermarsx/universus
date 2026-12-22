//! Bans (ACT-002 to ACT-005, ANT-006, ANT-009).
//!
//! `users.is_banned` is what every service asks; changing it ends all sessions.
//! `account_suspensions` holds why and until when. While a ban lasts, the
//! planets are at rest as in vacation: protected, and without production.

use std::time::SystemTime;

use serde_json::{json, Value};
use tokio_postgres::Transaction;

use super::{tell_player, Done, Work};
use crate::gameplay::vacation::{pause_play, resume_play};
use crate::rbac::write_rule_entry;
use crate::{release_departed_member, AllianceError, Database, StaffError};

/// What a banned player may know about the ban.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BanNotice {
    pub ban_id: i32,
    pub reason: String,
    pub started_at_unix: i64,
    /// `None` for good.
    pub ends_at_unix: Option<i64>,
}

/// A ban that an anti-cheat rule asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleBan<'a> {
    pub user_id: i32,
    pub rule_key: &'a str,
    pub rule_version: i32,
    /// What the player and the audit log get to read.
    pub reason: &'a str,
    /// What the rule saw. For staff only.
    pub evidence: Value,
    pub ends_at_unix: Option<i64>,
}

struct NewBan<'a> {
    user_id: i32,
    reason: &'a str,
    staff_id: Option<i32>,
    ends_at_unix: Option<i64>,
    case_id: Option<i64>,
    rule: Option<&'a RuleBan<'a>>,
}

struct Running {
    id: i32,
    reason: String,
    started_at_unix: i64,
    ends_at_unix: Option<i64>,
    paused_play: bool,
    is_over: bool,
}

/// Every end of a ban must be in here, or access would not return.
/// `$2` is the moment at which the ban was already seen to be over, if any. The
/// clock of the server can step back a little after that.
const RUNNING: &str = "SELECT id, reason, paused_play, now() AS seen_at,
        EXTRACT(EPOCH FROM suspended_at)::BIGINT AS started_at,
        EXTRACT(EPOCH FROM expires_at)::BIGINT AS ends_at,
        COALESCE(expires_at <= GREATEST(now(), $2::TIMESTAMPTZ), FALSE) AS is_over
     FROM account_suspensions
     WHERE user_id = $1 AND is_active AND lifted_at IS NULL
     ORDER BY expires_at DESC NULLS FIRST, id DESC";

fn running(row: &tokio_postgres::Row) -> Running {
    Running {
        id: row.get("id"),
        reason: row.get("reason"),
        started_at_unix: row.get("started_at"),
        ends_at_unix: row.get("ends_at"),
        paused_play: row.get("paused_play"),
        is_over: row.get("is_over"),
    }
}

fn describe(ban: Option<&Running>, is_banned: bool) -> Value {
    json!({
        "banned": is_banned,
        "banId": ban.map(|ban| ban.id),
        "reason": ban.map(|ban| ban.reason.as_str()),
        "endsAtUnix": ban.and_then(|ban| ban.ends_at_unix),
    })
}

/// Locks the player first, as every module does that asks for the ban.
async fn lock_player(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(bool, bool), StaffError> {
    let row = transaction
        .query_opt(
            "SELECT is_banned, vacation_mode FROM users
             WHERE id = $1 AND privacy_erased_at IS NULL FOR UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    Ok((row.get("is_banned"), row.get("vacation_mode")))
}

/// Closes the bans in force and wakes the planets, as of `ended_at` if the time
/// of the ban was over before now.
async fn end_bans(
    transaction: &Transaction<'_>,
    user_id: i32,
    bans: &[Running],
    ended_by: &str,
    lifted_by: Option<i32>,
    reason: Option<&str>,
    ended_at: Option<i64>,
) -> Result<(), StaffError> {
    transaction
        .execute(
            "UPDATE account_suspensions
             SET is_active = FALSE, ended_by = $2, lifted_by = $3, lift_reason = $4,
                 lifted_at = COALESCE(to_timestamp($5::BIGINT), now()), updated_at = now()
             WHERE user_id = $1 AND is_active AND lifted_at IS NULL",
            &[&user_id, &ended_by, &lifted_by, &reason, &ended_at],
        )
        .await?;
    if bans.iter().any(|ban| ban.paused_play) {
        resume_play(transaction, user_id, ended_at).await?;
    }
    transaction
        .execute(
            "UPDATE users SET is_banned = FALSE, ban_reason = NULL, banned_at = NULL
             WHERE id = $1",
            &[&user_id],
        )
        .await?;
    Ok(())
}

/// Ends the ban of a locked player if its time is over. Returns those in force.
async fn end_if_over(
    transaction: &Transaction<'_>,
    user_id: i32,
    seen_over_at: Option<SystemTime>,
) -> Result<Vec<Running>, StaffError> {
    let bans: Vec<Running> = transaction
        .query(RUNNING, &[&user_id, &seen_over_at])
        .await?
        .iter()
        .map(running)
        .collect();
    // The longest comes first.
    if bans.first().is_some_and(|longest| longest.is_over) {
        let ended_at = bans[0].ends_at_unix;
        end_bans(transaction, user_id, &bans, "time", None, None, ended_at).await?;
        return Ok(Vec::new());
    }
    Ok(bans)
}

async fn store_ban(
    transaction: &Transaction<'_>,
    ban: NewBan<'_>,
) -> Result<(Value, BanNotice), StaffError> {
    let user_id = ban.user_id;
    lock_player(transaction, user_id).await?;
    let old = end_if_over(transaction, user_id, None).await?;
    let (was_banned, resting) = lock_player(transaction, user_id).await?;
    let before = describe(old.first(), was_banned);
    if ban.rule.is_some() && was_banned {
        return Err(StaffError::Conflict("already_banned"));
    }
    if let Some(ends_at) = ban.ends_at_unix {
        let acceptable: bool = transaction
            .query_one(
                "SELECT $1::BIGINT > EXTRACT(EPOCH FROM now())
                    AND $1::BIGINT < EXTRACT(EPOCH FROM now() + INTERVAL '10 years') AS yes",
                &[&ends_at],
            )
            .await?
            .get("yes");
        if !acceptable {
            return Err(StaffError::Invalid("ends_at"));
        }
    }
    transaction
        .execute(
            "UPDATE account_suspensions
             SET is_active = FALSE, ended_by = 'replaced', lifted_by = $2, lifted_at = now(),
                 updated_at = now()
             WHERE user_id = $1 AND is_active AND lifted_at IS NULL",
            &[&user_id, &ban.staff_id],
        )
        .await?;
    let already_paused = old.iter().any(|ban| ban.paused_play);
    if !resting {
        pause_play(transaction, user_id).await?;
    }
    let row = transaction
        .query_one(
            "INSERT INTO account_suspensions
                (user_id, reason, suspended_by, suspended_at, expires_at, is_active, case_id,
                 paused_play, rule_key, rule_version, evidence)
             VALUES ($1, $2, $3, now(), to_timestamp($4::BIGINT), TRUE, $5, $6, $7, $8, $9)
             RETURNING id, reason, EXTRACT(EPOCH FROM suspended_at)::BIGINT AS started_at,
                       EXTRACT(EPOCH FROM expires_at)::BIGINT AS ends_at",
            &[
                &user_id,
                &ban.reason,
                &ban.staff_id,
                &ban.ends_at_unix,
                &ban.case_id,
                &(already_paused || !resting),
                &ban.rule.map(|rule| rule.rule_key),
                &ban.rule.map(|rule| rule.rule_version),
                &ban.rule.map(|rule| &rule.evidence),
            ],
        )
        .await?;
    transaction
        .execute(
            "UPDATE users SET is_banned = TRUE, ban_reason = $2, banned_at = now() WHERE id = $1",
            &[&user_id, &ban.reason],
        )
        .await?;
    if ban.ends_at_unix.is_none() {
        release_departed_member(transaction, user_id)
            .await
            .map_err(|error| match error {
                AllianceError::Retryable(cause) => StaffError::Busy(cause),
                other => StaffError::Database(other.to_string()),
            })?;
    }
    let notice = BanNotice {
        ban_id: row.get("id"),
        reason: row.get("reason"),
        started_at_unix: row.get("started_at"),
        ends_at_unix: row.get("ends_at"),
    };
    tell_player(
        transaction,
        user_id,
        "account_banned",
        "Your account is banned",
        &format!("Reason: {}", notice.reason),
        json!({"reason": notice.reason, "endsAtUnix": notice.ends_at_unix}),
    )
    .await?;
    Ok((before, notice))
}

pub(super) async fn ban(
    work: &Work<'_>,
    user_id: i32,
    ends_at_unix: Option<i64>,
    case_id: Option<i64>,
) -> Result<Done, StaffError> {
    super::cases::require_case_about(work.transaction, case_id, user_id).await?;
    let (before, notice) = store_ban(
        work.transaction,
        NewBan {
            user_id,
            reason: work.reason,
            staff_id: Some(work.staff_id),
            ends_at_unix,
            case_id,
            rule: None,
        },
    )
    .await?;
    Ok(Done::new(
        before,
        json!({
            "banned": true,
            "banId": notice.ban_id,
            "reason": notice.reason,
            "endsAtUnix": notice.ends_at_unix,
        }),
    ))
}

pub(super) async fn unban(work: &Work<'_>, user_id: i32) -> Result<Done, StaffError> {
    lock_player(work.transaction, user_id).await?;
    let bans = end_if_over(work.transaction, user_id, None).await?;
    let (is_banned, _) = lock_player(work.transaction, user_id).await?;
    if !is_banned && bans.is_empty() {
        return Err(StaffError::Conflict("not_banned"));
    }
    let before = describe(bans.first(), is_banned);
    end_bans(
        work.transaction,
        user_id,
        &bans,
        "staff",
        Some(work.staff_id),
        Some(work.reason),
        None,
    )
    .await?;
    tell_player(
        work.transaction,
        user_id,
        "account_unbanned",
        "Your ban was lifted",
        "You can play again.",
        json!({}),
    )
    .await?;
    Ok(Done::new(before, json!({"banned": false})))
}

/// After an accepted appeal (ANT-012). The ban counts as lifted from then on,
/// also if its time was over already. True if the player can play again now;
/// another ban that has replaced this one stays.
pub(super) async fn lift_wrong_ban(
    work: &Work<'_>,
    user_id: i32,
    ban_id: i32,
) -> Result<bool, StaffError> {
    lock_player(work.transaction, user_id).await?;
    let bans = end_if_over(work.transaction, user_id, None).await?;
    if bans.len() == 1 && bans[0].id == ban_id {
        end_bans(
            work.transaction,
            user_id,
            &bans,
            "staff",
            Some(work.staff_id),
            Some(work.reason),
            None,
        )
        .await?;
        return Ok(true);
    }
    work.transaction
        .execute(
            "UPDATE account_suspensions
             SET is_active = FALSE, ended_by = 'staff', lifted_by = $2, lift_reason = $3,
                 lifted_at = COALESCE(lifted_at, now()), updated_at = now()
             WHERE id = $1",
            &[&ban_id, &work.staff_id, &work.reason],
        )
        .await?;
    Ok(false)
}

impl Database {
    /// Bans for an anti-cheat rule. The rule, its version and the evidence stay
    /// with the ban, and staff can undo it like any other. Refused with
    /// `already_banned`, so that a rule that fires twice acts once, and for
    /// accounts with a staff role, where a person has to decide.
    pub async fn ban_for_rule(&self, ban: &RuleBan<'_>) -> Result<BanNotice, StaffError> {
        let length = ban.reason.trim().chars().count();
        if !(1..=500).contains(&length) || ban.rule_key.is_empty() || ban.rule_key.len() > 100 {
            return Err(StaffError::Invalid("rule"));
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let row = transaction
            .query_opt(
                "SELECT universe_id, EXISTS (
                    SELECT 1 FROM staff_role_grants AS held WHERE held.user_id = users.id
                 ) AS is_staff, is_bot
                 FROM users WHERE id = $1",
                &[&ban.user_id],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        if row.get("is_staff") {
            return Err(StaffError::Outranked);
        }
        // What a bot does is the server's doing (BOT-009).
        if row.get("is_bot") {
            return Err(StaffError::Conflict("account_is_a_bot"));
        }
        let (before, notice) = store_ban(
            &transaction,
            NewBan {
                user_id: ban.user_id,
                reason: ban.reason.trim(),
                staff_id: None,
                ends_at_unix: ban.ends_at_unix,
                case_id: None,
                rule: Some(ban),
            },
        )
        .await?;
        write_rule_entry(
            &*transaction,
            "player.ban",
            row.get("universe_id"),
            ban.user_id,
            ban.reason.trim(),
            before,
            json!({
                "banned": true,
                "banId": notice.ban_id,
                "endsAtUnix": notice.ends_at_unix,
                "rule": ban.rule_key,
                "ruleVersion": ban.rule_version,
            }),
        )
        .await?;
        transaction.commit().await?;
        Ok(notice)
    }

    /// The ban in force, for the answer to somebody who has proved who they are.
    /// `None` also for an account banned before reasons were kept.
    pub async fn active_ban(&self, account_id: &str) -> Result<Option<BanNotice>, StaffError> {
        let Ok(user_id) = account_id.parse::<i32>() else {
            return Ok(None);
        };
        let client = self.pool.get().await?;
        let rows = client
            .query(RUNNING, &[&user_id, &None::<SystemTime>])
            .await?;
        Ok(rows
            .first()
            .map(running)
            .filter(|ban| !ban.is_over)
            .map(|ban| BanNotice {
                ban_id: ban.id,
                reason: ban.reason,
                started_at_unix: ban.started_at_unix,
                ends_at_unix: ban.ends_at_unix,
            }))
    }

    /// Gives access back if the ban's time is over (ACT-003). Every way to sign
    /// in calls it, so nobody waits for the scheduler. True if a ban ended.
    pub async fn end_expired_ban(&self, user_id: i32) -> Result<bool, StaffError> {
        self.end_ban_seen_over(user_id, None).await
    }

    async fn end_ban_seen_over(
        &self,
        user_id: i32,
        seen_over_at: Option<SystemTime>,
    ) -> Result<bool, StaffError> {
        let mut client = self.pool.get().await?;
        // Nearly always there is nothing to do, and nobody has to wait.
        let over = |rows: &[tokio_postgres::Row]| {
            rows.first().is_some_and(|longest| longest.get("is_over"))
        };
        let bans = client.query(RUNNING, &[&user_id, &seen_over_at]).await?;
        if !over(&bans) {
            return Ok(false);
        }
        let seen_over_at = seen_over_at.or_else(|| Some(bans[0].get("seen_at")));
        let transaction = client.transaction().await?;
        match lock_player(&transaction, user_id).await {
            Err(StaffError::NotFound) => return Ok(false),
            other => other?,
        };
        let bans = transaction
            .query(RUNNING, &[&user_id, &seen_over_at])
            .await?;
        if !over(&bans) {
            return Ok(false);
        }
        end_if_over(&transaction, user_id, seen_over_at).await?;
        transaction.commit().await?;
        Ok(true)
    }

    /// The same for everybody else, so that planets wake and lists are right.
    pub async fn end_expired_bans(&self, limit: i64) -> Result<u64, StaffError> {
        let due = self
            .pool
            .get()
            .await?
            .query(
                "SELECT DISTINCT user_id, now() AS seen_at FROM account_suspensions
                 WHERE is_active AND lifted_at IS NULL AND expires_at <= now()
                 ORDER BY user_id LIMIT $1",
                &[&limit],
            )
            .await?;
        let mut ended = 0;
        for row in due {
            let user_id = row.get("user_id");
            match self
                .end_ban_seen_over(user_id, Some(row.get("seen_at")))
                .await
            {
                Ok(over) => ended += u64::from(over),
                // The next run, or the player's login, tries again.
                Err(error) => tracing::error!(user_id, %error, "a ban could not be ended"),
            }
        }
        Ok(ended)
    }
}
