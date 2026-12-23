//! Rules and appeals (ANT-004, ANT-010 to ANT-012).

use game_antiabuse::{Rule, RuleKey};
use serde_json::json;

use super::{bans, cases::lock_case, tell_player, Done, Work};
use crate::antiabuse::{ban_outlook, current_rules, store_rule, BanOutlook};
use crate::StaffError;

pub(super) async fn set_rule(work: &Work<'_>, rule: &Rule) -> Result<Done, StaffError> {
    // The version in the request is the one the change is based on.
    let (before, after) = store_rule(
        &**work.transaction,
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
        &**work.transaction,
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
///
/// If enough is confirmed for a ban, it follows only if this person may ban, has
/// just proved who they are and has said that they want it (`and_ban`), like
/// every other ban. Otherwise the confirmation is stored and the ban waits for
/// [`release_ban`].
pub(super) async fn judge_finding(
    work: &Work<'_>,
    finding_id: i64,
    confirmed: bool,
    and_ban: bool,
) -> Result<Done, StaffError> {
    let read = "SELECT case_id, user_id, universe_id, other_id, verdict, is_trial FROM antiabuse_findings WHERE id = $1";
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
             SET verdict = $2, verdict_reason = $3, judged_by = $4, judged_at = now(),
                 ban_released_by = NULL, ban_released_at = NULL
             WHERE id = $1",
            &[&finding_id, &verdict, &work.reason, &work.staff_id],
        )
        .await?;
    let mut ban = "none";
    if confirmed {
        let user_id = row.get("user_id");
        let outlook = outlook_of(work, user_id).await?;
        if !outlook.waiting.is_empty() {
            ban = "waits";
            if and_ban
                && !outlook.others.contains(&work.staff_id)
                && may_ban_now(work, row.get("universe_id")).await?
            {
                release(work, &outlook).await?;
                ban = "follows";
            }
        }
    }
    Ok(Done::new(
        json!({"verdict": before, "caseId": case_id}),
        json!({"verdict": verdict, "caseId": case_id, "ban": ban}),
    ))
}

/// Lets a ban happen that waits because those who confirmed the findings may not
/// ban. Its permission and proof are checked like those of every ban.
pub(super) async fn release_ban(work: &Work<'_>, case_id: i64) -> Result<Done, StaffError> {
    let case = lock_case(work, case_id).await?;
    if case.status != "open" {
        return Err(StaffError::Conflict("case_closed"));
    }
    if case.assigned_to.is_some_and(|other| other != work.staff_id) {
        return Err(StaffError::Conflict("assigned_to_another"));
    }
    let accused: Option<i32> = work
        .transaction
        .query_one(
            "SELECT accused_id FROM moderation_cases WHERE id = $1",
            &[&case_id],
        )
        .await?
        .get("accused_id");
    let outlook = outlook_of(work, accused.ok_or(StaffError::NotFound)?).await?;
    if outlook.waiting.is_empty() {
        return Err(StaffError::Conflict("no_ban_waiting"));
    }
    if outlook.others.contains(&work.staff_id) {
        return Err(StaffError::Conflict("involved"));
    }
    release(work, &outlook).await?;
    Ok(Done::new(
        json!({"caseId": case_id, "ban": "waits"}),
        json!({"caseId": case_id, "ban": "follows", "findingIds": outlook.waiting}),
    ))
}

async fn outlook_of(work: &Work<'_>, user_id: i32) -> Result<BanOutlook, StaffError> {
    let rules = current_rules(&**work.transaction).await?;
    Ok(ban_outlook(&**work.transaction, &rules, &[user_id])
        .await?
        .remove(&user_id)
        .unwrap_or(BanOutlook {
            waiting: Vec::new(),
            others: Vec::new(),
            confirming_bans: Vec::new(),
        }))
}

/// The next step of the scan bans.
async fn release(work: &Work<'_>, outlook: &BanOutlook) -> Result<(), StaffError> {
    work.transaction
        .execute(
            "UPDATE antiabuse_findings SET ban_released_by = $2, ban_released_at = now()
             WHERE id = ANY($1) AND verdict = 'confirmed'",
            &[&outlook.waiting, &work.staff_id],
        )
        .await?;
    Ok(())
}

/// The same as for an action that is a ban itself.
async fn may_ban_now(work: &Work<'_>, universe_id: i64) -> Result<bool, StaffError> {
    Ok(work
        .transaction
        .query_opt(
            "SELECT staff_can(session.user_id, $3, 'user:ban')
                    AND session.second_factor_at IS NOT NULL
                    AND LEAST(session.authenticated_at, session.second_factor_at)
                        >= now() - make_interval(secs => settings.step_up_seconds) AS allowed
             FROM auth_sessions AS session
             CROSS JOIN staff_security_settings AS settings
             WHERE session.session_id = $1 AND session.user_id = $2
               AND staff_session_is_open(session.session_id)",
            &[&work.actor.session_id(), &work.staff_id, &universe_id],
        )
        .await?
        .and_then(|row| row.get::<_, Option<bool>>("allowed"))
        .unwrap_or(false))
}

pub(super) async fn decide_appeal(
    work: &Work<'_>,
    appeal_id: i64,
    accept: bool,
) -> Result<Done, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "SELECT appeal.user_id, appeal.ban_id, appeal.status, ban.suspended_by,
                    ban.evidence->'findings' @> jsonb_build_array(
                        jsonb_build_object('banReleasedBy', $2::INTEGER)) AS released
             FROM ban_appeals AS appeal
             JOIN account_suspensions AS ban ON ban.id = appeal.ban_id
             WHERE appeal.id = $1 FOR UPDATE OF appeal",
            &[&appeal_id, &work.staff_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    if row.get::<_, &str>("status") != "open" {
        return Err(StaffError::Conflict("appeal_decided"));
    }
    // Whoever let a rule ban has issued the ban (ANT-011).
    if row.get::<_, Option<i32>>("suspended_by") == Some(work.staff_id)
        || row.get::<_, Option<bool>>("released") == Some(true)
    {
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
