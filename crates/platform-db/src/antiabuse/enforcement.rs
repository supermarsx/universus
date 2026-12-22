//! From findings to bans (ANT-005, ANT-006, ANT-019).

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use game_antiabuse::{counts_towards_ban, violations_that_ban, Mode, Rule, RuleAction, RuleKey};
use serde_json::{json, Value};

use super::rules::RuleSet;
use super::scan::cited;
use super::AntiabusePass;
use crate::{Database, RuleBan, StaffError};

/// One worker at a time asks for bans on a shard.
const ENFORCE_LOCK: i64 = 7_614_882_176;

/// Findings in cases that are still open, without what a person dismissed. Those from before
/// the last ban of the player are settled by it, however it ended.
const UNRESOLVED: &str = "SELECT finding.id, finding.user_id, finding.universe_id,
        finding.other_id, finding.rule_key, finding.rule_version, finding.severity,
        finding.action, finding.evidence, finding.case_id, finding.is_strong, finding.verdict,
        EXTRACT(EPOCH FROM finding.found_at)::BIGINT AS found_at_unix,
        EXTRACT(EPOCH FROM now() - finding.found_at)::BIGINT AS age_seconds,
        EXISTS (SELECT 1 FROM staff_role_grants WHERE user_id = player.id) AS is_staff
     FROM antiabuse_findings AS finding
     JOIN moderation_cases AS moderation_case
       ON moderation_case.id = finding.case_id AND moderation_case.status = 'open'
     JOIN users AS player ON player.id = finding.user_id
     WHERE NOT finding.is_trial AND finding.verdict IS DISTINCT FROM 'dismissed' AND NOT player.is_banned
       AND NOT player.is_bot
       AND player.privacy_erased_at IS NULL AND NOT player.privacy_erasure_pending
       AND NOT player.privacy_restriction_active
       AND NOT EXISTS (SELECT 1 FROM account_suspensions AS ban
                       WHERE ban.user_id = player.id AND ban.suspended_at >= finding.found_at)
     ORDER BY finding.user_id, finding.id";

struct Crossing<'a> {
    rule: &'a Rule,
    findings: Vec<&'a tokio_postgres::Row>,
}

/// Whether the finding counts before a person has looked at it, or because one
/// confirmed it. Evidence is strong only if the rule said so when it found it
/// and still does: a stricter setting does not reach back.
fn counts(rules: &RuleSet, row: &tokio_postgres::Row) -> bool {
    let still_strong = RuleKey::parse(row.get("rule_key"))
        .is_some_and(|key| rules.get(key).strong_evidence && row.get("is_strong"));
    let verdict = row
        .get::<_, Option<&str>>("verdict")
        .map(|verdict| verdict == "confirmed");
    counts_towards_ban(still_strong, verdict)
}

/// Which rule asks for a ban of the player with these findings, if any.
fn crossing<'a>(rules: &'a RuleSet, found: &'a [tokio_postgres::Row]) -> Option<Crossing<'a>> {
    // A rule that bans by itself, the heavier one first. It has to ask for the
    // same still: staff may have changed it since.
    let direct = found
        .iter()
        .filter_map(|row| {
            let rule = rules.get(RuleKey::parse(row.get("rule_key"))?);
            let bans = rule.mode == Mode::Active
                && rule.action.bans()
                && rule.action.as_str() == row.get::<_, &str>("action");
            bans.then_some((rule, row))
        })
        .max_by_key(|(rule, _)| rule.action);
    if let Some((rule, row)) = direct {
        return Some(Crossing {
            rule,
            findings: vec![row],
        });
    }
    let rule = rules.get(RuleKey::RepeatedViolations);
    if rule.mode == Mode::Off {
        return None;
    }
    let window = i64::from(rule.window_hours) * 3_600;
    let recent: Vec<(i64, i32)> = found
        .iter()
        .filter(|row| row.get::<_, i64>("age_seconds") <= window && counts(rules, row))
        .map(|row| (row.get("id"), row.get("severity")))
        .collect();
    let counted = violations_that_ban(rule, &recent)?;
    Some(Crossing {
        rule,
        findings: found
            .iter()
            .filter(|row| counted.contains(&row.get::<_, i64>("id")))
            .collect(),
    })
}

impl Database {
    pub(super) async fn enforce_rules(
        &self,
        rules: &RuleSet,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        let lock = client.transaction().await?;
        let alone: bool = lock
            .query_one(
                "SELECT pg_try_advisory_xact_lock($1) AS alone",
                &[&ENFORCE_LOCK],
            )
            .await?
            .get("alone");
        if !alone {
            return Ok(());
        }
        let mut players: BTreeMap<i32, Vec<tokio_postgres::Row>> = BTreeMap::new();
        for row in lock.query(UNRESOLVED, &[]).await? {
            players.entry(row.get("user_id")).or_default().push(row);
        }
        let mut failed = None;
        for (user_id, found) in &players {
            let Some(crossing) = crossing(rules, found) else {
                continue;
            };
            // One player must not keep the others waiting.
            if let Err(error) = self.apply_crossing(rules, *user_id, &crossing, pass).await {
                tracing::error!(user_id, %error, "an anti-cheat rule could not be applied");
                failed = Some(error);
            }
        }
        // A ban and its link to the case are two steps. This finds what a pass
        // that stopped in between has left.
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE account_suspensions AS ban SET case_id = moderation_case.id
                 FROM moderation_cases AS moderation_case
                 WHERE ban.case_id IS NULL AND ban.rule_key IS NOT NULL
                   AND ban.evidence ? 'caseId'
                   AND moderation_case.id = (ban.evidence->>'caseId')::BIGINT
                   AND moderation_case.accused_id = ban.user_id",
                &[],
            )
            .await?;
        failed.map_or(Ok(()), Err)
    }

    async fn apply_crossing(
        &self,
        rules: &RuleSet,
        user_id: i32,
        crossing: &Crossing<'_>,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let first = crossing.findings[0];
        let evidence = |rule: &Rule, earlier_bans: i64| {
            json!({
                "rule": rule,
                "caseId": first.get::<_, i64>("case_id"),
                "earlierRuleBans": earlier_bans,
                "findings": crossing.findings.iter().map(|row| cited(row)).collect::<Vec<_>>(),
            })
        };
        // A person decides about staff, always.
        if first.get("is_staff") {
            return self
                .note_trial(crossing.rule, crossing, json!("staff_account"), 0, pass)
                .await;
        }
        if crossing.rule.mode != Mode::Active {
            return self
                .note_trial(crossing.rule, crossing, Value::Null, 0, pass)
                .await;
        }
        let mut rule = crossing.rule;
        let again = rules.get(RuleKey::RepeatedBans);
        let mut earlier_bans = 0;
        if rule.action == RuleAction::TemporaryBan && again.mode != Mode::Off {
            // Bans that staff lifted, after an appeal or without one, were wrong.
            earlier_bans = self
                .pool
                .get()
                .await?
                .query_one(
                    "SELECT COUNT(*) AS bans FROM account_suspensions
                     WHERE user_id = $1 AND rule_key IS NOT NULL
                       AND ended_by IS DISTINCT FROM 'staff'
                       AND suspended_at > now() - make_interval(hours => $2)",
                    &[&user_id, &again.window_hours],
                )
                .await?
                .get("bans");
            if earlier_bans >= again.param("earlier_bans") {
                if again.mode == Mode::Active {
                    rule = again;
                } else {
                    self.note_trial(again, crossing, Value::Null, earlier_bans, pass)
                        .await?;
                }
            }
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| StaffError::Database(error.to_string()))?
            .as_secs() as i64;
        let ban = RuleBan {
            user_id,
            rule_key: rule.key.as_str(),
            rule_version: rule.version,
            reason: rule.key.ban_reason(),
            evidence: evidence(rule, earlier_bans),
            ends_at_unix: rule.ban_hours.map(|hours| now + i64::from(hours) * 3_600),
        };
        match self.ban_for_rule(&ban).await {
            Ok(_) => pass.bans += 1,
            // Somebody was faster, the account is gone, or it became staff.
            Err(StaffError::Conflict(_) | StaffError::NotFound | StaffError::Outranked) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// What a rule would have done. Written once for the same findings.
    async fn note_trial(
        &self,
        rule: &Rule,
        crossing: &Crossing<'_>,
        held_back: Value,
        earlier_bans: i64,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let first = crossing.findings[0];
        let ids: Vec<i64> = crossing.findings.iter().map(|row| row.get("id")).collect();
        let evidence = json!({
            "heldBack": held_back,
            "banHours": rule.ban_hours,
            "earlierRuleBans": earlier_bans,
            "findingIds": ids,
        });
        pass.trials += self
            .pool
            .get()
            .await?
            .execute(
                "INSERT INTO antiabuse_findings
                    (universe_id, user_id, rule_key, rule_version, severity, action, is_trial,
                     evidence, covers_until)
                 SELECT $1, $2, $3::TEXT, $4, $5, $6, TRUE, $7, now()
                 WHERE NOT EXISTS (
                     SELECT 1 FROM antiabuse_findings
                     WHERE user_id = $2 AND rule_key = $3::TEXT AND is_trial
                       AND evidence->'findingIds' @> $8
                 )
                 ON CONFLICT DO NOTHING",
                &[
                    &first.get::<_, i64>("universe_id"),
                    &first.get::<_, i32>("user_id"),
                    &rule.key.as_str(),
                    &rule.version,
                    &rule.severity,
                    &rule.action.as_str(),
                    &evidence,
                    &json!(ids),
                ],
            )
            .await?;
        Ok(())
    }
}
