//! What a language model is asked about a case and what it says (ANT-014 to
//! ANT-018). This writes `antiabuse_opinions` and nothing else: no rule, case or
//! account reads an opinion.

use std::collections::BTreeMap;

use game_antiabuse::{plain_evidence, pseudonym, scrub};
use platform_auth::Permission;
use serde_json::{json, Value};
use tokio_postgres::GenericClient;

use crate::{Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffTarget};

const APPEAL_SENT_CHARS: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpinionOrder {
    pub case_id: i64,
    /// The same for every retry of one request, 8 to 64 characters.
    pub command_id: String,
    pub reason: String,
    /// Also send what the player wrote in the last appeal.
    pub include_appeal: bool,
    pub provider: String,
    pub model: String,
    /// For the whole shard within 24 hours.
    pub daily_limit: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpinionTicket {
    pub id: i64,
    pub facts: Value,
    /// FALSE for a repeated request: it must not be sent twice.
    pub is_new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpinionOutcome {
    Said {
        score: i32,
        opinion: String,
        input_tokens: Option<i64>,
        output_tokens: Option<i64>,
    },
    /// A fixed word, never what the provider said.
    Failed(&'static str),
}

pub(super) async fn opinions_of(
    client: &impl GenericClient,
    case_id: i64,
) -> Result<Vec<Value>, StaffError> {
    Ok(client
        .query(
            &format!("{OPINIONS} WHERE case_id = $1 ORDER BY requested_at DESC, id DESC"),
            &[&case_id],
        )
        .await?
        .iter()
        .map(|row| row.get("item"))
        .collect())
}

/// An answer that is not here after five minutes never comes: the process ended.
const OPINIONS: &str = "SELECT jsonb_build_object(
        'id', id, 'caseId', case_id, 'requestedBy', requested_by, 'provider', provider,
        'model', model, 'score', score, 'opinion', opinion, 'factsSent', facts,
        'state', CASE WHEN lost THEN 'failed' ELSE state END,
        'error', CASE WHEN lost THEN 'lost' ELSE error END,
        'inputTokens', input_tokens, 'outputTokens', output_tokens,
        'requestedAtUnix', EXTRACT(EPOCH FROM requested_at)::BIGINT,
        'finishedAtUnix', EXTRACT(EPOCH FROM finished_at)::BIGINT) AS item
     FROM (SELECT *, state = 'pending'
                  AND requested_at < now() - INTERVAL '5 minutes' AS lost
           FROM antiabuse_opinions) AS opinions";

/// Figures under invented names. Times are only relative.
async fn facts_about(
    client: &impl GenericClient,
    case_id: i64,
    accused_id: i32,
    include_appeal: bool,
) -> Result<Value, StaffError> {
    let findings = client
        .query(
            "SELECT rule_key, severity, user_id, other_id, evidence,
                    (EXTRACT(EPOCH FROM now() - found_at) / 3600)::BIGINT AS hours_ago
             FROM antiabuse_findings WHERE case_id = $1
             ORDER BY found_at DESC, id DESC LIMIT 50",
            &[&case_id],
        )
        .await?;
    let mut names = BTreeMap::from([(accused_id, pseudonym(0))]);
    for finding in &findings {
        if let Some(other) = finding.get::<_, Option<i32>>("other_id") {
            let next = pseudonym(names.len());
            names.entry(other).or_insert(next);
        }
    }
    let row = client
        .query_one(
            "SELECT (EXTRACT(EPOCH FROM now() - player.created_at) / 86400)::BIGINT AS age_days,
                    (SELECT COUNT(*) FROM moderation_cases
                     WHERE accused_id = $1 AND id <> $2 AND decision IS NOT NULL
                       AND decision <> 'no_action') AS upheld,
                    (SELECT COUNT(*) FROM moderation_cases
                     WHERE accused_id = $1 AND id <> $2 AND decision = 'no_action') AS cleared,
                    (SELECT COUNT(*) FROM account_suspensions
                     WHERE user_id = $1 AND ended_by IS DISTINCT FROM 'staff') AS bans,
                    (SELECT COUNT(*) FROM account_suspensions
                     WHERE user_id = $1 AND ended_by = 'staff') AS lifted,
                    (SELECT appeal_text FROM ban_appeals
                     WHERE user_id = $1 AND appeal_text IS NOT NULL
                     ORDER BY filed_at DESC, id DESC LIMIT 1) AS appeal
             FROM users AS player WHERE player.id = $1",
            &[&accused_id, &case_id],
        )
        .await?;
    let mut facts = json!({
        "subject": pseudonym(0),
        "accountAgeDays": row.get::<_, Option<i64>>("age_days"),
        "earlierCasesUpheld": row.get::<_, i64>("upheld"),
        "earlierCasesCleared": row.get::<_, i64>("cleared"),
        "earlierBans": row.get::<_, i64>("bans"),
        "earlierBansLifted": row.get::<_, i64>("lifted"),
        "findings": findings.iter().map(|finding| json!({
            "rule": finding.get::<_, String>("rule_key"),
            "severity": finding.get::<_, i32>("severity"),
            "hoursAgo": finding.get::<_, i64>("hours_ago"),
            "otherPlayer": finding
                .get::<_, Option<i32>>("other_id")
                .and_then(|other| names.get(&other)),
            "figures": plain_evidence(&finding.get("evidence")),
        })).collect::<Vec<_>>(),
    });
    if let (true, Some(appeal)) = (include_appeal, row.get::<_, Option<String>>("appeal")) {
        let ids: Vec<i32> = names.keys().copied().collect();
        let known: Vec<String> = client
            .query(
                "SELECT unnest(ARRAY[username, email]) AS name FROM users
                 WHERE id = ANY ($1)",
                &[&ids],
            )
            .await?
            .iter()
            .filter_map(|row| row.get("name"))
            .collect();
        facts["untrustedPlayerText"] = json!(scrub(&appeal, &known, APPEAL_SENT_CHARS));
    }
    Ok(facts)
}

impl Database {
    /// Puts the request on record, and into the audit log, before anything is
    /// sent. Refused if the case is closed or the day's limit is reached.
    pub async fn order_opinion(
        &self,
        actor: &StaffActor,
        order: &OpinionOrder,
    ) -> Result<OpinionTicket, StaffError> {
        if !(8..=64).contains(&order.command_id.len())
            || !order.command_id.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(StaffError::Invalid("command_id"));
        }
        let staff_id = actor.user_id().ok_or(StaffError::SessionRequired)?;
        let mut client = self.pool.get().await?;
        let case = client
            .query_opt(
                "SELECT universe_id, accused_id FROM moderation_cases
                 WHERE id = $1 AND subject_kind = 'anticheat'",
                &[&order.case_id],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        let accused_id: Option<i32> = case.get("accused_id");
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "case.opinion",
                permission: Permission::ReportsWrite,
                destructive: false,
                target: StaffTarget::in_universe(
                    case.get("universe_id"),
                    "case",
                    order.case_id,
                    accused_id,
                ),
                reason: Some(order.reason.clone()),
            },
        )
        .await?;
        if order.reason.trim().is_empty() {
            return Err(action.refuse(StaffError::Invalid("reason_required")).await);
        }
        let ordered = async {
            let transaction = action.transaction();
            // The limit holds for all staff together.
            transaction
                .execute(
                    "SELECT pg_advisory_xact_lock(hashtext('antiabuse_opinions'))",
                    &[],
                )
                .await?;
            let earlier = transaction
                .query_opt(
                    "SELECT id, case_id, facts FROM antiabuse_opinions
                     WHERE requested_by = $1 AND command_id = $2",
                    &[&staff_id, &order.command_id],
                )
                .await?;
            if let Some(row) = earlier {
                if row.get::<_, i64>("case_id") != order.case_id {
                    return Err(StaffError::Conflict("command_id_reused"));
                }
                return Ok(OpinionTicket {
                    id: row.get("id"),
                    facts: row.get("facts"),
                    is_new: false,
                });
            }
            let row = transaction
                .query_one(
                    "SELECT (SELECT status FROM moderation_cases WHERE id = $1) AS status,
                            (SELECT COUNT(*) FROM antiabuse_opinions
                             WHERE requested_at > now() - INTERVAL '24 hours') AS today,
                            EXISTS (SELECT 1 FROM users WHERE id = $2
                                      AND (privacy_restriction_active OR privacy_erasure_pending
                                           OR privacy_erased_at IS NOT NULL)) AS restricted",
                    &[&order.case_id, &accused_id],
                )
                .await?;
            let Some(accused_id) = accused_id else {
                return Err(StaffError::Conflict("no_account"));
            };
            if row.get::<_, Option<&str>>("status") != Some("open") {
                return Err(StaffError::Conflict("case_closed"));
            }
            if row.get("restricted") {
                return Err(StaffError::Conflict("processing_restricted"));
            }
            if row.get::<_, i64>("today") >= order.daily_limit {
                return Err(StaffError::Conflict("daily_limit"));
            }
            let facts = facts_about(
                &**transaction,
                order.case_id,
                accused_id,
                order.include_appeal,
            )
            .await?;
            let id = transaction
                .query_one(
                    "INSERT INTO antiabuse_opinions
                        (case_id, requested_by, command_id, provider, model, facts)
                     VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                    &[
                        &order.case_id,
                        &staff_id,
                        &order.command_id,
                        &order.provider,
                        &order.model,
                        &facts,
                    ],
                )
                .await?
                .get("id");
            Ok(OpinionTicket {
                id,
                facts,
                is_new: true,
            })
        }
        .await;
        match ordered {
            Ok(ticket) if ticket.is_new => {
                let after = json!({
                    "opinionId": ticket.id, "provider": order.provider, "model": order.model,
                    "withAppeal": order.include_appeal,
                });
                action.finish(None, Some(after)).await?;
                Ok(ticket)
            }
            // Dropping the action changes nothing.
            Ok(ticket) => Ok(ticket),
            Err(error @ (StaffError::Busy(_) | StaffError::Database(_))) => Err(error),
            Err(refusal) => Err(action.refuse(refusal).await),
        }
    }

    pub async fn finish_opinion(
        &self,
        opinion_id: i64,
        outcome: &OpinionOutcome,
    ) -> Result<(), StaffError> {
        let (state, score, opinion, input, output, error) = match outcome {
            OpinionOutcome::Said {
                score,
                opinion,
                input_tokens,
                output_tokens,
            } => (
                "done",
                Some(*score),
                Some(opinion.as_str()),
                *input_tokens,
                *output_tokens,
                None,
            ),
            OpinionOutcome::Failed(error) => ("failed", None, None, None, None, Some(*error)),
        };
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE antiabuse_opinions
                 SET state = $2, score = $3, opinion = $4, input_tokens = $5, output_tokens = $6,
                     error = $7, finished_at = now()
                 WHERE id = $1 AND state = 'pending'",
                &[
                    &opinion_id,
                    &state,
                    &score,
                    &opinion,
                    &input,
                    &output,
                    &error,
                ],
            )
            .await?;
        Ok(())
    }

    pub async fn antiabuse_opinion(&self, opinion_id: i64) -> Result<Value, StaffError> {
        self.pool
            .get()
            .await?
            .query_opt(&format!("{OPINIONS} WHERE id = $1"), &[&opinion_id])
            .await?
            .map(|row| row.get("item"))
            .ok_or(StaffError::NotFound)
    }
}
