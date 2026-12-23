//! Legal holds on accounts, with or without a request (PRV-014), the dates on
//! which staff look at them again, and the one decision for all waiting removals
//! of bots.

use serde_json::{json, Value};

use super::types::{database_error, PrivacyAdminDecision, PrivacyAdminDecisionInput, PrivacyError};
use super::PrivacyStaff;
use crate::{Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffTarget};
use platform_auth::Permission;

/// When staff look at a hold again if they name no day.
pub const LEGAL_HOLD_REVIEW_DAYS: i32 = 90;
/// A review cannot be put off further than this.
const LATEST_REVIEW_DAYS: i32 = 366;

/// Where a hold is written down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegalHoldSource {
    /// Placed on the account.
    Account,
    /// Placed on one privacy request with an administrative decision.
    Request,
}

fn hold_action(
    name: &'static str,
    universe_id: i64,
    id: impl ToString,
    reason: &str,
) -> StaffActionSpec {
    StaffActionSpec {
        name,
        permission: Permission::PrivacyManage,
        destructive: true,
        target: StaffTarget::in_universe(universe_id, "legal_hold", id, None),
        reason: Some(reason.to_string()),
    }
}

fn written_reason(reason: &str) -> Result<&str, StaffError> {
    let reason = reason.trim();
    if (10..=500).contains(&reason.chars().count()) {
        Ok(reason)
    } else {
        Err(StaffError::Invalid("reason"))
    }
}

/// A day of the calendar as `YYYY-MM-DD`.
fn is_day(text: &str) -> bool {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return false;
    }
    let number = |part: &str| part.parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(&text[..4]), number(&text[5..7]), number(&text[8..]));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };
    year >= 2000 && (1..=days).contains(&day)
}

impl Database {
    /// All active holds of these universes, the most urgent review first. `None`
    /// is every universe of this database.
    pub async fn legal_holds(&self, universes: Option<&[i64]>) -> Result<Value, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let rows = client
            .query(
                "SELECT holds.*, users.username, holds.review_on::TEXT AS review_day,
                        COALESCE(holds.review_on <= CURRENT_DATE, TRUE) AS review_due,
                        EXTRACT(EPOCH FROM holds.placed_at)::BIGINT AS placed_unix
                 FROM (
                    SELECT 'account' AS source, id, universe_id, user_id, reason, review_on,
                           placed_by, placed_at
                    FROM privacy_legal_holds WHERE released_at IS NULL
                    UNION ALL
                    SELECT 'request', id, universe_id, user_id, legal_hold_reason_code,
                           legal_hold_review_on, legal_hold_by_admin_id, legal_hold_at
                    FROM gdpr_requests WHERE legal_hold_active
                 ) AS holds JOIN users ON users.id = holds.user_id
                 WHERE $1::BIGINT[] IS NULL OR holds.universe_id = ANY ($1)
                 ORDER BY holds.review_on NULLS FIRST, holds.source, holds.id LIMIT 500",
                &[&universes],
            )
            .await
            .map_err(database_error)?;
        Ok(rows
            .iter()
            .map(|row| {
                json!({
                    "source": row.get::<_, String>("source"),
                    "id": row.get::<_, i64>("id"),
                    "universeId": row.get::<_, i64>("universe_id"),
                    "userId": row.get::<_, i32>("user_id"),
                    "username": row.get::<_, String>("username"),
                    "reason": row.get::<_, Option<String>>("reason"),
                    "reviewOn": row.get::<_, Option<String>>("review_day"),
                    "reviewDue": row.get::<_, bool>("review_due"),
                    "placedBy": row.get::<_, Option<i32>>("placed_by"),
                    "placedAtUnix": row.get::<_, Option<i64>>("placed_unix"),
                })
            })
            .collect::<Vec<_>>()
            .into())
    }

    /// Stops the erasure and every deletion of old records of an account.
    pub async fn place_legal_hold(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        user_id: i32,
        reason: &str,
        review_on: Option<&str>,
    ) -> Result<i64, StaffError> {
        let reason = written_reason(reason)?;
        if review_on.is_some_and(|day| !is_day(day)) {
            return Err(StaffError::Invalid("reviewOn"));
        }
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            hold_action("privacy.hold", universe_id, user_id, reason),
        )
        .await?;
        if actor.user_id() == Some(user_id) {
            return Err(action.refuse(StaffError::OwnAccount).await);
        }
        let transaction = action.transaction();
        // The lock that an erasure takes: either it sees the hold, or it is over.
        let erased = transaction
            .query_opt(
                "SELECT privacy_erased_at IS NOT NULL FROM users
                 WHERE universe_id = $1 AND id = $2 FOR NO KEY UPDATE",
                &[&universe_id, &user_id],
            )
            .await?
            .map(|row| row.get::<_, bool>(0));
        match erased {
            None => return Err(action.refuse(StaffError::NotFound).await),
            Some(true) => return Err(action.refuse(StaffError::Conflict("erased")).await),
            Some(false) => {}
        }
        let row = transaction
            .query_opt(
                "INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on, placed_by)
                 SELECT $1, $2, $3, day, $5
                 FROM (SELECT COALESCE($4::TEXT::DATE, CURRENT_DATE + $6::INTEGER) AS day) AS review
                 WHERE day > CURRENT_DATE AND day <= CURRENT_DATE + $7::INTEGER
                 ON CONFLICT (user_id) WHERE released_at IS NULL DO NOTHING
                 RETURNING id, review_on::TEXT",
                &[
                    &universe_id,
                    &user_id,
                    &reason,
                    &review_on,
                    &actor.user_id(),
                    &LEGAL_HOLD_REVIEW_DAYS,
                    &LATEST_REVIEW_DAYS,
                ],
            )
            .await?;
        let Some(row) = row else {
            let held: bool = transaction
                .query_one(
                    "SELECT EXISTS (SELECT 1 FROM privacy_legal_holds
                                    WHERE user_id = $1 AND released_at IS NULL)",
                    &[&user_id],
                )
                .await?
                .get(0);
            let cause = if held {
                StaffError::Conflict("already_held")
            } else {
                StaffError::Invalid("reviewOn")
            };
            return Err(action.refuse(cause).await);
        };
        let id: i64 = row.get(0);
        action
            .finish(
                None,
                Some(json!({"holdId": id, "reviewOn": row.get::<_, String>(1)})),
            )
            .await?;
        Ok(id)
    }

    pub async fn release_legal_hold(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        hold_id: i64,
        reason: &str,
    ) -> Result<(), StaffError> {
        let reason = written_reason(reason)?;
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            hold_action("privacy.hold_release", universe_id, hold_id, reason),
        )
        .await?;
        let released = action
            .transaction()
            .query_opt(
                "UPDATE privacy_legal_holds
                 SET released_at = now(), released_by = $3, release_reason = $4
                 WHERE id = $1 AND universe_id = $2 AND released_at IS NULL
                   AND user_id IS DISTINCT FROM $3 RETURNING user_id",
                &[&hold_id, &universe_id, &actor.user_id(), &reason],
            )
            .await?;
        let Some(released) = released else {
            return Err(action.refuse(StaffError::NotFound).await);
        };
        let account: i32 = released.get(0);
        action.finish(Some(json!({"userId": account})), None).await
    }

    /// Notes that a hold is still needed, and when to look at it again.
    pub async fn review_legal_hold(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        source: LegalHoldSource,
        hold_id: i64,
        reason: &str,
        review_on: &str,
    ) -> Result<(), StaffError> {
        let reason = written_reason(reason)?;
        if !is_day(review_on) {
            return Err(StaffError::Invalid("reviewOn"));
        }
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            hold_action("privacy.hold_review", universe_id, hold_id, reason),
        )
        .await?;
        let (find, change) = match source {
            LegalHoldSource::Account => (
                "SELECT review_on::TEXT, $3::TEXT::DATE > CURRENT_DATE
                            AND $3::TEXT::DATE <= CURRENT_DATE + $4::INTEGER
                 FROM privacy_legal_holds
                 WHERE id = $1 AND universe_id = $2 AND released_at IS NULL FOR UPDATE",
                "UPDATE privacy_legal_holds SET review_on = $2::TEXT::DATE WHERE id = $1",
            ),
            LegalHoldSource::Request => (
                "SELECT legal_hold_review_on::TEXT, $3::TEXT::DATE > CURRENT_DATE
                            AND $3::TEXT::DATE <= CURRENT_DATE + $4::INTEGER
                 FROM gdpr_requests
                 WHERE id::BIGINT = $1 AND universe_id = $2 AND legal_hold_active FOR UPDATE",
                "UPDATE gdpr_requests SET legal_hold_review_on = $2::TEXT::DATE
                 WHERE id::BIGINT = $1",
            ),
        };
        let transaction = action.transaction();
        let before = transaction
            .query_opt(
                find,
                &[&hold_id, &universe_id, &review_on, &LATEST_REVIEW_DAYS],
            )
            .await?;
        let Some(before) = before else {
            return Err(action.refuse(StaffError::NotFound).await);
        };
        if !before.get::<_, bool>(1) {
            return Err(action.refuse(StaffError::Invalid("reviewOn")).await);
        }
        transaction.execute(change, &[&hold_id, &review_on]).await?;
        action
            .finish(
                Some(json!({"reviewOn": before.get::<_, Option<String>>(0)})),
                Some(json!({"reviewOn": review_on})),
            )
            .await
    }

    /// Approves every waiting removal of a bot in the universe at once. No person
    /// is behind a bot, so one admin is enough; the database checks both.
    pub async fn approve_bot_removals(
        &self,
        universe_id: i64,
        admin: impl Into<PrivacyStaff>,
        reason_code: &str,
    ) -> Result<u64, PrivacyError> {
        let admin = admin.into();
        let waiting = {
            let client = self.pool.get().await.map_err(database_error)?;
            client
                .query(
                    "SELECT requests.id FROM gdpr_requests AS requests
                     JOIN users ON users.id = requests.user_id AND users.is_bot
                     WHERE requests.universe_id = $1 AND requests.request_type = 'erasure'
                       AND requests.request_source = 'bot_removal'
                       AND requests.status IN ('cooling_off', 'in_review')
                       AND requests.cooling_off_until <= now() AND NOT requests.legal_hold_active
                     ORDER BY requests.id",
                    &[&universe_id],
                )
                .await
                .map_err(database_error)?
        };
        let mut approved = 0;
        for request in &waiting {
            let decided = self
                .record_privacy_decision_of(
                    &admin,
                    PrivacyAdminDecisionInput {
                        universe_id,
                        request_id: request.get(0),
                        admin_user_id: admin.user_id(),
                        decision: PrivacyAdminDecision::Approve,
                        reason_code: reason_code.to_string(),
                    },
                    None,
                )
                .await;
            match decided {
                Ok(_) => approved += 1,
                // Decided or held by someone else since the list was read.
                Err(PrivacyError::Conflict(_) | PrivacyError::LegalHold) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(approved)
    }
}

#[cfg(test)]
mod tests {
    use super::is_day;

    #[test]
    fn only_days_of_the_calendar_are_days() {
        for day in ["2026-12-31", "2028-02-29"] {
            assert!(is_day(day), "{day}");
        }
        for text in [
            "2027-02-29",
            "2026-13-01",
            "2026-04-31",
            "2026-1-01",
            "tomorrow",
            "",
            "2026-04-3\u{e9}",
        ] {
            assert!(!is_day(text), "{text}");
        }
    }
}
