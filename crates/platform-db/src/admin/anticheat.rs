//! Rules and appeals (ANT-004, ANT-010 to ANT-012).

use game_antiabuse::{Rule, RuleKey};
use serde_json::json;

use super::{bans, cases::lock_case, tell_player, Done, Work};
use crate::antiabuse::store_rule;
use crate::StaffError;

pub(super) async fn set_rule(work: &Work<'_>, rule: &Rule) -> Result<Done, StaffError> {
    // The version in the request is the one the change is based on.
    let (before, after) = store_rule(
        work.transaction,
        rule.clone(),
        rule.version,
        false,
        work.staff_id,
        work.reason,
    )
    .await?;
    Ok(Done::new(json!(before), json!(after)))
}

pub(super) async fn reset_rule(
    work: &Work<'_>,
    key: RuleKey,
    expected_version: i32,
) -> Result<Done, StaffError> {
    let (before, after) = store_rule(
        work.transaction,
        Rule::default_for(key),
        expected_version,
        true,
        work.staff_id,
        work.reason,
    )
    .await?;
    Ok(Done::new(json!(before), json!(after)))
}

/// Says whether one finding was a breach. Only then does weak evidence count
/// towards a ban, and dismissed evidence never does (ANT-005). While the case is
/// open the judgement can change.
pub(super) async fn judge_finding(
    work: &Work<'_>,
    finding_id: i64,
    confirmed: bool,
) -> Result<Done, StaffError> {
    let read = "SELECT case_id, other_id, verdict, is_trial FROM antiabuse_findings WHERE id = $1";
    let case_id = work
        .transaction
        .query_opt(read, &[&finding_id])
        .await?
        .ok_or(StaffError::NotFound)?
        .get::<_, Option<i64>>("case_id")
        .ok_or(StaffError::Conflict("no_case"))?;
    // The case first, as everybody who decides about it does.
    let case = lock_case(work, case_id).await?;
    if case.status != "open" {
        return Err(StaffError::Conflict("case_closed"));
    }
    if case.assigned_to.is_some_and(|other| other != work.staff_id) {
        return Err(StaffError::Conflict("assigned_to_another"));
    }
    let row = work
        .transaction
        .query_opt(read, &[&finding_id])
        .await?
        .ok_or(StaffError::NotFound)?;
    if row.get::<_, Option<i32>>("other_id") == Some(work.staff_id) {
        return Err(StaffError::Conflict("involved"));
    }
    let before: Option<String> = row.get("verdict");
    let verdict = if confirmed { "confirmed" } else { "dismissed" };
    if before.as_deref() == Some(verdict) {
        return Err(StaffError::Conflict("no_change"));
    }
    work.transaction
        .execute(
            "UPDATE antiabuse_findings
             SET verdict = $2, verdict_reason = $3, judged_by = $4, judged_at = now()
             WHERE id = $1",
            &[&finding_id, &verdict, &work.reason, &work.staff_id],
        )
        .await?;
    Ok(Done::new(
        json!({"verdict": before, "caseId": case_id}),
        json!({"verdict": verdict, "caseId": case_id}),
    ))
}

pub(super) async fn decide_appeal(
    work: &Work<'_>,
    appeal_id: i64,
    accept: bool,
) -> Result<Done, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "SELECT appeal.user_id, appeal.ban_id, appeal.status, ban.suspended_by
             FROM ban_appeals AS appeal
             JOIN account_suspensions AS ban ON ban.id = appeal.ban_id
             WHERE appeal.id = $1 FOR UPDATE OF appeal",
            &[&appeal_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    if row.get::<_, &str>("status") != "open" {
        return Err(StaffError::Conflict("appeal_decided"));
    }
    if row.get::<_, Option<i32>>("suspended_by") == Some(work.staff_id) {
        return Err(StaffError::Conflict("own_ban"));
    }
    let (user_id, ban_id): (i32, i32) = (row.get("user_id"), row.get("ban_id"));
    let access_restored = accept && bans::lift_wrong_ban(work, user_id, ban_id).await?;
    let status = if accept { "accepted" } else { "rejected" };
    work.transaction
        .execute(
            "UPDATE ban_appeals
             SET status = $2, decided_by = $3, decision_reason = $4, decided_at = now()
             WHERE id = $1",
            &[&appeal_id, &status, &work.staff_id, &work.reason],
        )
        .await?;
    let (event, title) = if accept {
        ("appeal_accepted", "Your appeal was accepted")
    } else {
        ("appeal_rejected", "Your appeal was rejected")
    };
    tell_player(
        work.transaction,
        user_id,
        event,
        title,
        &format!("Reason: {}", work.reason),
        json!({"banId": ban_id, "reason": work.reason}),
    )
    .await?;
    Ok(Done::new(
        json!({"status": "open", "banId": ban_id}),
        json!({"status": status, "banId": ban_id, "accessRestored": access_restored}),
    ))
}
