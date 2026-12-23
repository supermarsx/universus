//! What staff see of cases, trials and appeals (ANT-013, ANT-019).

use serde_json::{json, Value};

use super::enforcement::ban_outlook;
use super::rules::current_rules;
use crate::{older_than, Database, StaffError, StaffScope};

/// `None` for every universe.
pub(super) fn universes_of(scope: &StaffScope) -> Option<Vec<i64>> {
    match scope {
        StaffScope::Everywhere => None,
        StaffScope::Universes(universes) => Some(universes.clone()),
    }
}

/// As every list of the admin API: the newest first, and `before_id` for more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewPage {
    pub status: Option<String>,
    pub before_id: Option<i64>,
    pub limit: i64,
}

impl ReviewPage {
    fn check(&self, known: &[&str]) -> Result<(), StaffError> {
        match &self.status {
            Some(status) if !known.contains(&status.as_str()) => Err(StaffError::Invalid("status")),
            _ => Ok(()),
        }
    }

    fn limit(&self) -> i64 {
        self.limit.clamp(1, 200)
    }
}

/// `$name` as JSON. `finding` is the row.
const FINDING: &str = "jsonb_build_object(
    'id', finding.id, 'ruleKey', finding.rule_key, 'ruleVersion', finding.rule_version,
    'severity', finding.severity, 'action', finding.action, 'isTrial', finding.is_trial,
    'userId', finding.user_id, 'otherId', finding.other_id,
    'otherName', (SELECT username FROM users WHERE id = finding.other_id),
    'isStrong', finding.is_strong, 'verdict', finding.verdict,
    'verdictReason', finding.verdict_reason, 'judgedBy', finding.judged_by,
    'banReleasedBy', finding.ban_released_by,
    'judgedAtUnix', EXTRACT(EPOCH FROM finding.judged_at)::BIGINT,
    'evidence', finding.evidence, 'caseId', finding.case_id,
    'coversUntilUnix', EXTRACT(EPOCH FROM finding.covers_until)::BIGINT,
    'foundAtUnix', EXTRACT(EPOCH FROM finding.found_at)::BIGINT)";

const APPEAL: &str = "jsonb_build_object(
    'id', appeal.id, 'banId', appeal.ban_id, 'userId', appeal.user_id,
    'username', (SELECT username FROM users WHERE id = appeal.user_id),
    'universeId', appeal.universe_id, 'text', appeal.appeal_text, 'status', appeal.status,
    'filedAtUnix', EXTRACT(EPOCH FROM appeal.filed_at)::BIGINT,
    'decidedBy', appeal.decided_by, 'decisionReason', appeal.decision_reason,
    'decidedAtUnix', EXTRACT(EPOCH FROM appeal.decided_at)::BIGINT,
    'ban', (SELECT jsonb_build_object(
        'reason', ban.reason, 'rule', ban.rule_key, 'ruleVersion', ban.rule_version,
        'evidence', ban.evidence, 'issuedBy', ban.suspended_by, 'caseId', ban.case_id,
        'startedAtUnix', EXTRACT(EPOCH FROM ban.suspended_at)::BIGINT,
        'endsAtUnix', EXTRACT(EPOCH FROM ban.expires_at)::BIGINT,
        'endedBy', ban.ended_by, 'isActive', ban.is_active AND ban.lifted_at IS NULL)
        FROM account_suspensions AS ban WHERE ban.id = appeal.ban_id))";

impl Database {
    /// Cases that rules opened. They are also in the queue of all cases, where
    /// staff assign, comment and decide them.
    pub async fn antiabuse_cases(
        &self,
        scope: &StaffScope,
        page: &ReviewPage,
    ) -> Result<Vec<Value>, StaffError> {
        page.check(&["open", "closed"])?;
        let mut cases = self
            .review_rows(
                &format!(
                    "SELECT jsonb_build_object(
                'id', item.id, 'universeId', item.universe_id, 'accusedId', item.accused_id,
                'accusedName', accused.username, 'status', item.status,
                'assignedTo', item.assigned_to, 'decision', item.decision,
                'openedAtUnix', EXTRACT(EPOCH FROM item.opened_at)::BIGINT,
                'lastFoundAtUnix', EXTRACT(EPOCH FROM item.last_reported_at)::BIGINT,
                'reviewsBan', EXISTS (SELECT 1 FROM account_suspensions AS ban
                    WHERE ban.case_id = item.id AND ban.review_asked_at IS NOT NULL
                      AND ban.ended_by IS DISTINCT FROM 'staff'),
                'findings', found.findings, 'highestSeverity', found.severity,
                'rules', COALESCE(found.rules, ARRAY[]::TEXT[]),
                'isBanned', COALESCE(accused.is_banned, FALSE)) AS item
             FROM moderation_cases AS item
             LEFT JOIN users AS accused ON accused.id = item.accused_id
             CROSS JOIN LATERAL (
                SELECT COUNT(*) AS findings, MAX(severity) AS severity,
                       array_agg(DISTINCT rule_key::TEXT) AS rules
                FROM antiabuse_findings WHERE case_id = item.id
             ) AS found
             WHERE item.subject_kind = 'anticheat'
               AND ($1::BIGINT[] IS NULL OR item.universe_id = ANY ($1))
               AND ($2::TEXT IS NULL OR item.status = $2)
               AND {}
             ORDER BY item.opened_at DESC, item.id DESC LIMIT $4",
                    older_than("moderation_cases", "item.", "opened_at", "$3::BIGINT")
                ),
                scope,
                page,
            )
            .await?;
        // Whether a ban waits for somebody who may release it.
        let accused: Vec<i32> = cases
            .iter()
            .filter(|case| case["status"] == "open")
            .filter_map(|case| case["accusedId"].as_i64())
            .filter_map(|id| i32::try_from(id).ok())
            .collect();
        let client = self.pool.get().await?;
        let rules = current_rules(&**client).await?;
        let outlooks = ban_outlook(&**client, &rules, &accused).await?;
        for case in &mut cases {
            let waits = case["status"] == "open"
                && outlooks.iter().any(|(user_id, outlook)| {
                    case["accusedId"] == *user_id && !outlook.waiting.is_empty()
                });
            case["banWaiting"] = waits.into();
        }
        Ok(cases)
    }

    /// Notes about players that led to no case, of one player or of all.
    pub async fn antiabuse_notes(
        &self,
        scope: &StaffScope,
        user_id: Option<i32>,
        page: &ReviewPage,
    ) -> Result<Vec<Value>, StaffError> {
        page.check(&[])?;
        Ok(self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT {FINDING} || jsonb_build_object('universeId', finding.universe_id,
                                'username', player.username) AS item
                     FROM antiabuse_findings AS finding
                     JOIN users AS player ON player.id = finding.user_id
                     WHERE finding.case_id IS NULL AND NOT finding.is_trial
                       AND ($1::BIGINT[] IS NULL OR finding.universe_id = ANY ($1))
                       AND ($2::INTEGER IS NULL OR finding.user_id = $2)
                       AND {}
                     ORDER BY finding.found_at DESC, finding.id DESC LIMIT $4",
                    older_than("antiabuse_findings", "finding.", "found_at", "$3::BIGINT")
                ),
                &[
                    &universes_of(scope),
                    &user_id,
                    &page.before_id,
                    &page.limit(),
                ],
            )
            .await?
            .iter()
            .map(|row| row.get("item"))
            .collect())
    }

    /// What rules on trial would have done.
    pub async fn antiabuse_trials(
        &self,
        scope: &StaffScope,
        page: &ReviewPage,
    ) -> Result<Vec<Value>, StaffError> {
        page.check(&[])?;
        self.review_rows(
            &format!(
                "SELECT {FINDING} || jsonb_build_object('universeId', finding.universe_id,
                            'username', player.username) AS item
                 FROM antiabuse_findings AS finding
                 JOIN users AS player ON player.id = finding.user_id
                 WHERE finding.is_trial AND $2::TEXT IS NULL
                   AND ($1::BIGINT[] IS NULL OR finding.universe_id = ANY ($1))
                   AND {}
                 ORDER BY finding.found_at DESC, finding.id DESC LIMIT $4",
                older_than("antiabuse_findings", "finding.", "found_at", "$3::BIGINT")
            ),
            scope,
            page,
        )
        .await
    }

    pub async fn ban_appeals(
        &self,
        scope: &StaffScope,
        page: &ReviewPage,
    ) -> Result<Vec<Value>, StaffError> {
        page.check(&["open", "accepted", "rejected"])?;
        self.review_rows(
            &format!(
                "SELECT {APPEAL} AS item FROM ban_appeals AS appeal
                 WHERE ($1::BIGINT[] IS NULL OR appeal.universe_id = ANY ($1))
                   AND ($2::TEXT IS NULL OR appeal.status = $2)
                   AND {}
                 ORDER BY appeal.filed_at DESC, appeal.id DESC LIMIT $4",
                older_than("ban_appeals", "appeal.", "filed_at", "$3::BIGINT")
            ),
            scope,
            page,
        )
        .await
    }

    async fn review_rows(
        &self,
        sql: &str,
        scope: &StaffScope,
        page: &ReviewPage,
    ) -> Result<Vec<Value>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query(
                sql,
                &[
                    &universes_of(scope),
                    &page.status,
                    &page.before_id,
                    &page.limit(),
                ],
            )
            .await?
            .iter()
            .map(|row| row.get("item"))
            .collect())
    }

    /// Everything about one case: signals, linked accounts, timeline, earlier
    /// cases, bans, appeals, comments and opinions.
    pub async fn antiabuse_case(
        &self,
        scope: &StaffScope,
        case_id: i64,
    ) -> Result<Value, StaffError> {
        // Also refuses what is outside the scope.
        let detail = self.moderation_case(scope, case_id).await?;
        let case = &detail.case;
        if case.subject_kind != "anticheat" {
            return Err(StaffError::NotFound);
        }
        let client = self.pool.get().await?;
        let row = client
            .query_one(
                &format!(
                    "SELECT
                        (SELECT COALESCE(jsonb_agg({FINDING}
                                ORDER BY finding.found_at, finding.id), '[]')
                         FROM antiabuse_findings AS finding WHERE finding.case_id = $1) AS findings,
                        (SELECT COALESCE(jsonb_agg({FINDING}
                                ORDER BY finding.found_at DESC, finding.id DESC), '[]')
                         FROM antiabuse_findings AS finding
                         WHERE finding.user_id = $2 AND finding.case_id IS NULL
                           AND NOT finding.is_trial) AS player_notes,
                        (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                                'userId', linked.id, 'username', linked.username,
                                'isBanned', linked.is_banned,
                                'createdAtUnix', EXTRACT(EPOCH FROM linked.created_at)::BIGINT,
                                'rules', link.rules) ORDER BY linked.id), '[]')
                         FROM (SELECT CASE WHEN user_id = $2 THEN other_id ELSE user_id END AS id,
                                      jsonb_agg(DISTINCT rule_key) AS rules
                               FROM antiabuse_findings
                               WHERE (user_id = $2 OR other_id = $2) AND other_id IS NOT NULL
                                 AND NOT is_trial
                               GROUP BY 1) AS link
                         JOIN users AS linked ON linked.id = link.id) AS linked,
                        (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                                'id', id, 'subjectKind', subject_kind, 'status', status,
                                'decision', decision, 'decisionReason', decision_reason,
                                'openedAtUnix', EXTRACT(EPOCH FROM opened_at)::BIGINT)
                                ORDER BY opened_at DESC, id DESC), '[]')
                         FROM moderation_cases WHERE accused_id = $2 AND id <> $1) AS earlier,
                        (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                                'id', id, 'reason', reason, 'rule', rule_key,
                                'ruleVersion', rule_version, 'issuedBy', suspended_by,
                                'caseId', case_id, 'endedBy', ended_by, 'liftReason', lift_reason,
                                'reviewAskedAtUnix', EXTRACT(EPOCH FROM review_asked_at)::BIGINT,
                                'startedAtUnix', EXTRACT(EPOCH FROM suspended_at)::BIGINT,
                                'endsAtUnix', EXTRACT(EPOCH FROM expires_at)::BIGINT,
                                'liftedAtUnix', EXTRACT(EPOCH FROM lifted_at)::BIGINT)
                                ORDER BY suspended_at DESC, id DESC), '[]')
                         FROM account_suspensions WHERE user_id = $2) AS bans,
                        (SELECT COALESCE(jsonb_agg({APPEAL}
                                ORDER BY appeal.filed_at DESC, appeal.id DESC), '[]')
                         FROM ban_appeals AS appeal WHERE appeal.user_id = $2) AS appeals"
                ),
                &[&case_id, &case.accused_id],
            )
            .await?;
        let bans: Value = row.get("bans");
        let mut findings: Value = row.get("findings");
        let mut ban_waiting = false;
        if let (Some(accused), "open") = (case.accused_id, case.status.as_str()) {
            let rules = current_rules(&**client).await?;
            let outlook = ban_outlook(&**client, &rules, &[accused]).await?;
            let outlook = outlook.get(&accused);
            ban_waiting = outlook.is_some_and(|outlook| !outlook.waiting.is_empty());
            for finding in findings.as_array_mut().into_iter().flatten() {
                finding["confirmingBans"] = outlook
                    .zip(finding["id"].as_i64())
                    .is_some_and(|(outlook, id)| outlook.confirming_bans.contains(&id))
                    .into();
            }
        }
        let appeals: Value = row.get("appeals");
        let mut timeline = vec![json!({"atUnix": case.opened_at_unix, "event": "case_opened"})];
        let mut add = |list: &Value, at: &str, event: &str| {
            for item in list.as_array().into_iter().flatten() {
                if item[at].is_i64() {
                    timeline.push(json!({"atUnix": item[at], "event": event, "id": item["id"]}));
                }
            }
        };
        add(&findings, "foundAtUnix", "finding");
        add(&findings, "judgedAtUnix", "finding_judged");
        add(&bans, "startedAtUnix", "banned");
        add(&bans, "liftedAtUnix", "ban_ended");
        add(&appeals, "filedAtUnix", "appealed");
        add(&appeals, "decidedAtUnix", "appeal_decided");
        if let Some(at) = case.decided_at_unix {
            timeline.push(json!({"atUnix": at, "event": "case_decided"}));
        }
        timeline.sort_by_key(|entry| entry["atUnix"].as_i64());
        Ok(json!({
            "id": case.id,
            "universeId": case.universe_id,
            "accusedId": case.accused_id,
            "accusedName": case.accused_name,
            "status": case.status,
            "assignedTo": case.assigned_to,
            "decision": case.decision,
            "decisionReason": case.decision_reason,
            "decidedBy": case.decided_by,
            "decidedAtUnix": case.decided_at_unix,
            "findings": findings,
            // Enough is confirmed; somebody who may ban has to release it.
            "banWaiting": ban_waiting,
            "playerNotes": row.get::<_, Value>("player_notes"),
            "linkedAccounts": row.get::<_, Value>("linked"),
            "earlierCases": row.get::<_, Value>("earlier"),
            "bans": bans,
            "appeals": appeals,
            "timeline": timeline,
            "notes": detail.notes.iter().map(|note| json!({
                "authorId": note.author_id,
                "note": note.note,
                "writtenAtUnix": note.written_at_unix,
            })).collect::<Vec<_>>(),
            "opinions": super::opinions::opinions_of(&**client, case_id).await?,
        }))
    }
}
