//! Reports from players, warnings, and the queue of moderators (ACT-010,
//! ACT-017, MSG-006).

use platform_auth::Permission;
use serde_json::json;
use tokio_postgres::Transaction;

use super::{tell_player, CaseDecision, Done, Work};
use crate::{
    older_than, open_reported_message, Database, MessagingError, ReportedConversation, StaffAction,
    StaffActionSpec, StaffActor, StaffError, StaffScope, StaffTarget,
};

const NOTE_MAX_CHARS: usize = 2_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaseFilter {
    /// `open` or `closed`.
    pub status: Option<String>,
    pub accused_id: Option<i32>,
    /// Only cases assigned to this staff member.
    pub assigned_to: Option<i32>,
    pub before_id: Option<i64>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseRow {
    pub id: i64,
    pub universe_id: i64,
    pub subject_kind: String,
    pub subject_id: i64,
    pub accused_id: Option<i32>,
    pub accused_name: Option<String>,
    pub status: String,
    pub reports: i64,
    pub opened_at_unix: i64,
    pub last_reported_at_unix: i64,
    pub assigned_to: Option<i32>,
    pub decision: Option<String>,
    pub decision_reason: Option<String>,
    pub decided_by: Option<i32>,
    pub decided_at_unix: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseReport {
    pub reporter_id: i32,
    pub reason: String,
    pub note: Option<String>,
    /// Public text only. A private message is opened with its own action.
    pub reported_text: Option<String>,
    pub reported_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseNote {
    pub author_id: Option<i32>,
    pub note: String,
    pub written_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseDetail {
    pub case: CaseRow,
    pub reports: Vec<CaseReport>,
    pub notes: Vec<CaseNote>,
}

/// A sanction may name the case it comes from, but only one about this player.
pub(super) async fn require_case_about(
    transaction: &Transaction<'_>,
    case_id: Option<i64>,
    user_id: i32,
) -> Result<(), StaffError> {
    let Some(case_id) = case_id else {
        return Ok(());
    };
    let matches: bool = transaction
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM moderation_cases
                            WHERE id = $1 AND accused_id = $2) AS matches",
            &[&case_id, &user_id],
        )
        .await?
        .get("matches");
    if matches {
        Ok(())
    } else {
        Err(StaffError::Invalid("case_id"))
    }
}

pub(super) async fn warn(
    work: &Work<'_>,
    user_id: i32,
    case_id: Option<i64>,
) -> Result<Done, StaffError> {
    require_case_about(work.transaction, case_id, user_id).await?;
    let row = work
        .transaction
        .query_one(
            "INSERT INTO user_blocks
                (user_id, block_type, reason, start_time, is_permanent, is_active, blocked_by,
                 case_id)
             VALUES ($1, 'warning', $2, now(), FALSE, FALSE, $3, $4)
             RETURNING id,
                (SELECT COUNT(*) FROM user_blocks
                 WHERE user_id = $1 AND block_type = 'warning') AS earlier",
            &[&user_id, &work.reason, &work.staff_id, &case_id],
        )
        .await?;
    work.transaction
        .execute(
            "INSERT INTO messages (to_user_id, subject, content, message_type)
             VALUES ($1, 'Warning', $2, 'system_notification')",
            &[&user_id, &work.reason],
        )
        .await?;
    tell_player(
        work.transaction,
        user_id,
        "warning",
        "You received a warning",
        work.reason,
        json!({"reason": work.reason}),
    )
    .await?;
    let earlier: i64 = row.get("earlier");
    Ok(Done::new(
        json!({"warnings": earlier}),
        json!({"warningId": row.get::<_, i32>("id"), "warnings": earlier + 1,
               "caseId": case_id}),
    ))
}

pub(super) struct OpenCase {
    pub(super) status: String,
    pub(super) assigned_to: Option<i32>,
}

/// Of two moderators who decide at the same moment, the second waits here and
/// then finds the case closed.
pub(super) async fn lock_case(work: &Work<'_>, case_id: i64) -> Result<OpenCase, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "SELECT status, assigned_to,
                    EXISTS (SELECT 1 FROM moderation_reports
                            WHERE case_id = $1 AND reporter_id = $2) AS own_report
             FROM moderation_cases WHERE id = $1 FOR UPDATE",
            &[&case_id, &work.staff_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    // Nobody judges their own complaint.
    if row.get("own_report") {
        return Err(StaffError::OwnAccount);
    }
    Ok(OpenCase {
        status: row.get("status"),
        assigned_to: row.get("assigned_to"),
    })
}

pub(super) async fn assign(
    work: &Work<'_>,
    case_id: i64,
    staff_id: Option<i32>,
) -> Result<Done, StaffError> {
    let case = lock_case(work, case_id).await?;
    if case.status != "open" {
        return Err(StaffError::Conflict("case_closed"));
    }
    if case.assigned_to == staff_id {
        return Err(StaffError::Conflict("no_change"));
    }
    if let Some(staff_id) = staff_id {
        let able: bool = work
            .transaction
            .query_one(
                "SELECT staff_can($1, universe_id, 'reports:write') AS able
                 FROM moderation_cases WHERE id = $2",
                &[&staff_id, &case_id],
            )
            .await?
            .get("able");
        if !able {
            return Err(StaffError::Invalid("staff_id"));
        }
    }
    work.transaction
        .execute(
            "UPDATE moderation_cases
             SET assigned_to = $2::INTEGER,
                 assigned_at = CASE WHEN $2::INTEGER IS NOT NULL THEN now() END
             WHERE id = $1",
            &[&case_id, &staff_id],
        )
        .await?;
    Ok(Done::new(
        json!({"assignedTo": case.assigned_to}),
        json!({"assignedTo": staff_id}),
    ))
}

pub(super) async fn note(work: &Work<'_>, case_id: i64, note: &str) -> Result<Done, StaffError> {
    lock_case(work, case_id).await?;
    let note = note.trim();
    if note.is_empty() || note.chars().count() > NOTE_MAX_CHARS {
        return Err(StaffError::Invalid("note"));
    }
    let id: i64 = work
        .transaction
        .query_one(
            "INSERT INTO moderation_case_notes (case_id, author_id, note)
             VALUES ($1, $2, $3) RETURNING id",
            &[&case_id, &work.staff_id, &note],
        )
        .await?
        .get("id");
    // The text stays with the case, where retention finds it.
    Ok(Done::new(json!({}), json!({"noteId": id})))
}

/// Closes the case and tells everybody who reported. The sanction itself is an
/// action of its own; the case only accepts a decision that was carried out.
pub(super) async fn decide(
    work: &Work<'_>,
    case_id: i64,
    decision: CaseDecision,
) -> Result<Done, StaffError> {
    let case = lock_case(work, case_id).await?;
    if case.status != "open" {
        return Err(StaffError::Conflict("case_closed"));
    }
    if case.assigned_to.is_some_and(|other| other != work.staff_id) {
        return Err(StaffError::Conflict("assigned_to_another"));
    }
    let row = work
        .transaction
        .query_one(
            "SELECT accused_id,
                    EXISTS (SELECT 1 FROM user_blocks
                            WHERE case_id = $1 AND block_type = 'warning') AS warned,
                    subject_kind = 'chat_line'
                    AND EXISTS (SELECT 1 FROM chat_messages
                                WHERE chat_messages.id = subject_id AND is_deleted) AS removed,
                    EXISTS (SELECT 1 FROM account_suspensions WHERE case_id = $1) AS banned
             FROM moderation_cases WHERE id = $1",
            &[&case_id],
        )
        .await?;
    let carried_out = match decision {
        CaseDecision::Warned => row.get("warned"),
        CaseDecision::Banned => row.get("banned"),
        CaseDecision::Muted => match row.get::<_, Option<i32>>("accused_id") {
            Some(accused) => is_muted(work.transaction, accused).await?,
            None => false,
        },
        CaseDecision::NoAction => true,
        // Of what players report, only lines of the chat can be taken away.
        CaseDecision::Removed => row.get("removed"),
    };
    if !carried_out {
        return Err(StaffError::Conflict("decision_not_carried_out"));
    }
    work.transaction
        .execute(
            "UPDATE moderation_cases
             SET status = 'closed', closed_at = now(), decided_at = now(), decided_by = $2,
                 decision = $3, decision_reason = $4, assigned_to = $2,
                 assigned_at = COALESCE(assigned_at, now())
             WHERE id = $1",
            &[&case_id, &work.staff_id, &decision.as_str(), &work.reason],
        )
        .await?;
    let reporters = work
        .transaction
        .query(
            "SELECT reporter_id FROM moderation_reports
             JOIN users ON users.id = reporter_id AND users.privacy_erased_at IS NULL
             WHERE case_id = $1 ORDER BY reporter_id",
            &[&case_id],
        )
        .await?;
    // What was done to the other player is theirs alone to know.
    let acted = decision != CaseDecision::NoAction;
    for reporter in &reporters {
        tell_player(
            work.transaction,
            reporter.get("reporter_id"),
            "report_decided",
            "Your report was reviewed",
            if acted {
                "Thank you. We took action."
            } else {
                "Thank you. We found no breach of the rules."
            },
            json!({"caseId": case_id, "actionTaken": acted}),
        )
        .await?;
    }
    Ok(Done::new(
        json!({"status": "open", "assignedTo": case.assigned_to}),
        json!({"status": "closed", "decision": decision.as_str(),
               "reportersTold": reporters.len()}),
    ))
}

async fn is_muted(transaction: &Transaction<'_>, user_id: i32) -> Result<bool, StaffError> {
    Ok(transaction
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM chat_restrictions
                            WHERE user_id = $1 AND restriction_type = 'mute'
                              AND (expires_at IS NULL OR expires_at > now())) AS muted",
            &[&user_id],
        )
        .await?
        .get("muted"))
}

fn cases_sql() -> String {
    format!(
        "SELECT moderation_case.id, moderation_case.universe_id, subject_kind,
        subject_id, accused_id, accused.username AS accused_name, status, assigned_to, decision,
        decision_reason, decided_by,
        (SELECT COUNT(*) FROM moderation_reports WHERE case_id = moderation_case.id) AS reports,
        EXTRACT(EPOCH FROM opened_at)::BIGINT AS opened_at,
        EXTRACT(EPOCH FROM last_reported_at)::BIGINT AS last_reported_at,
        EXTRACT(EPOCH FROM decided_at)::BIGINT AS decided_at
     FROM moderation_cases AS moderation_case
     LEFT JOIN users AS accused ON accused.id = accused_id
     WHERE ($1::BIGINT[] IS NULL OR moderation_case.universe_id = ANY($1))
       AND ($2::BIGINT IS NULL OR moderation_case.id = $2)
       AND ($3::TEXT IS NULL OR status = $3)
       AND ($4::INTEGER IS NULL OR accused_id = $4)
       AND ($5::INTEGER IS NULL OR assigned_to = $5)
       AND {}
     ORDER BY moderation_case.opened_at DESC, moderation_case.id DESC LIMIT $7",
        older_than(
            "moderation_cases",
            "moderation_case.",
            "opened_at",
            "$6::BIGINT"
        )
    )
}

fn case_row(row: &tokio_postgres::Row) -> CaseRow {
    CaseRow {
        id: row.get("id"),
        universe_id: row.get("universe_id"),
        subject_kind: row.get("subject_kind"),
        subject_id: row.get("subject_id"),
        accused_id: row.get("accused_id"),
        accused_name: row.get("accused_name"),
        status: row.get("status"),
        reports: row.get("reports"),
        opened_at_unix: row.get("opened_at"),
        last_reported_at_unix: row.get("last_reported_at"),
        assigned_to: row.get("assigned_to"),
        decision: row.get("decision"),
        decision_reason: row.get("decision_reason"),
        decided_by: row.get("decided_by"),
        decided_at_unix: row.get("decided_at"),
    }
}

/// `None` for every universe.
pub(super) fn universes_of(scope: &StaffScope) -> Option<Vec<i64>> {
    match scope {
        StaffScope::Everywhere => None,
        StaffScope::Universes(universes) => Some(universes.clone()),
    }
}

impl Database {
    /// The newest first.
    pub async fn moderation_queue(
        &self,
        scope: &StaffScope,
        filter: &CaseFilter,
    ) -> Result<Vec<CaseRow>, StaffError> {
        if let Some(status) = &filter.status {
            if !["open", "closed"].contains(&status.as_str()) {
                return Err(StaffError::Invalid("status"));
            }
        }
        let client = self.pool.get().await?;
        Ok(client
            .query(
                &cases_sql(),
                &[
                    &universes_of(scope),
                    &None::<i64>,
                    &filter.status,
                    &filter.accused_id,
                    &filter.assigned_to,
                    &filter.before_id,
                    &filter.limit.clamp(1, 200),
                ],
            )
            .await?
            .iter()
            .map(case_row)
            .collect())
    }

    /// The private messages of one case (MSG-006). Every opening is recorded,
    /// with who, which case and why, but never the text.
    pub async fn open_case_messages(
        &self,
        actor: &StaffActor,
        case_id: i64,
        reason: &str,
    ) -> Result<ReportedConversation, StaffError> {
        let staff_id = actor.user_id().ok_or(StaffError::SessionRequired)?;
        let mut client = self.pool.get().await?;
        let case = client
            .query_opt(
                "SELECT universe_id, accused_id FROM moderation_cases WHERE id = $1",
                &[&case_id],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "case.open_messages",
                permission: Permission::ContentModerate,
                destructive: false,
                target: StaffTarget::in_universe(
                    case.get("universe_id"),
                    "case",
                    case_id,
                    case.get("accused_id"),
                ),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        if reason.trim().is_empty() {
            return Err(action.refuse(StaffError::Invalid("reason_required")).await);
        }
        let opened = open_reported_message(action.transaction(), case_id, staff_id).await;
        match opened {
            Ok(conversation) => {
                let after = json!({"caseId": case_id, "messages": conversation.messages.len()});
                action.finish(None, Some(after)).await?;
                Ok(conversation)
            }
            Err(MessagingError::NotFound(_)) => Err(action
                .refuse(StaffError::Conflict("no_private_messages"))
                .await),
            Err(MessagingError::Retryable(cause)) => Err(StaffError::Busy(cause)),
            Err(other) => Err(StaffError::Database(other.to_string())),
        }
    }

    pub async fn moderation_case(
        &self,
        scope: &StaffScope,
        case_id: i64,
    ) -> Result<CaseDetail, StaffError> {
        let client = self.pool.get().await?;
        let none_int = None::<i32>;
        let case = client
            .query_opt(
                &cases_sql(),
                &[
                    &universes_of(scope),
                    &Some(case_id),
                    &None::<String>,
                    &none_int,
                    &none_int,
                    &None::<i64>,
                    &1_i64,
                ],
            )
            .await?
            .map(|row| case_row(&row))
            .ok_or(StaffError::NotFound)?;
        let reports = client
            .query(
                "SELECT reporter_id, reason, note, reported_text,
                        EXTRACT(EPOCH FROM reported_at)::BIGINT AS reported_at
                 FROM moderation_reports WHERE case_id = $1 ORDER BY reported_at, reporter_id",
                &[&case_id],
            )
            .await?;
        let notes = client
            .query(
                "SELECT author_id, note, EXTRACT(EPOCH FROM written_at)::BIGINT AS written_at
                 FROM moderation_case_notes WHERE case_id = $1
                 ORDER BY moderation_case_notes.written_at, id",
                &[&case_id],
            )
            .await?;
        Ok(CaseDetail {
            case,
            reports: reports
                .iter()
                .map(|row| CaseReport {
                    reporter_id: row.get("reporter_id"),
                    reason: row.get("reason"),
                    note: row.get("note"),
                    reported_text: row.get("reported_text"),
                    reported_at_unix: row.get("reported_at"),
                })
                .collect(),
            notes: notes
                .iter()
                .map(|row| CaseNote {
                    author_id: row.get("author_id"),
                    note: row.get("note"),
                    written_at_unix: row.get("written_at"),
                })
                .collect(),
        })
    }
}
