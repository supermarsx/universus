//! Administrator review and decisions.

use tokio_postgres::Transaction;

use super::jobs::{cancel_active_jobs, set_actor};
use super::requests::{map_request_event, map_request_row};
use super::types::{
    database_error, validate_reason_code, PrivacyAdminDecision, PrivacyAdminDecisionInput,
    PrivacyAdminDecisionRow, PrivacyAdminRequestDetail, PrivacyAdminRequestFilter, PrivacyDueDate,
    PrivacyError, PrivacyExecutionEventRow, PrivacyRequestRow, PrivacyRequestStatus,
    PrivacyRequestType, PrivacyRetentionSettings, PRIVACY_EVIDENCE_RETENTION_DEFAULT_MONTHS,
};
use super::PrivacyStaff;
use crate::rbac::refuse_last_superadmin;
use crate::Database;

impl Database {
    /// Validate a human administrator against the durable session and current
    /// role in one database statement, on the shard of the account. JWT role
    /// claims alone are never sufficient for GDPR administration. For which
    /// universes the right is, the caller has to look at.
    pub async fn validate_privacy_admin_session(
        &self,
        account_id: &str,
        session_id: &str,
        auth_epoch: i64,
        universe_id: i64,
    ) -> Result<bool, PrivacyError> {
        let user_id = account_id
            .parse::<i32>()
            .map_err(|_| PrivacyError::Forbidden)?;
        if user_id <= 0
            || universe_id <= 0
            || auth_epoch < 0
            || !(32..=128).contains(&session_id.len())
            || session_id.trim() != session_id
        {
            return Ok(false);
        }
        let client = self.pool.get().await.map_err(database_error)?;
        let updated = client
            .execute(
                "UPDATE auth_sessions AS session
                 SET last_used_at = CASE
                    WHEN session.last_used_at <= now() - interval '60 seconds'
                    THEN now() ELSE session.last_used_at END
                 FROM users
                 WHERE session.session_id = $1
                   AND session.user_id = $2
                   AND session.universe_id = $3
                   AND session.auth_epoch_at_issue = $4
                   AND users.id = session.user_id
                   AND users.universe_id = session.universe_id
                   AND users.auth_epoch = $4
                   AND EXISTS (
                       SELECT 1 FROM staff_role_grants AS held
                       WHERE held.user_id = users.id
                         AND staff_permissions(users.id, held.universe_id)
                             && ARRAY['*', 'privacy:read', 'privacy:manage', 'privacy:retention'])
                   AND users.is_banned = FALSE
                   AND users.privacy_restriction_active = FALSE
                   AND users.privacy_erasure_pending = FALSE
                   AND users.privacy_erased_at IS NULL
                   AND session.revoked_at IS NULL
                   AND session.expires_at > now()",
                &[&session_id, &user_id, &universe_id, &auth_epoch],
            )
            .await
            .map_err(database_error)?;
        Ok(updated == 1)
    }

    pub async fn list_privacy_requests_for_admin(
        &self,
        filter: PrivacyAdminRequestFilter,
    ) -> Result<Vec<(PrivacyRequestRow, PrivacyDueDate)>, PrivacyError> {
        validate_admin_filter(&filter)?;
        let request_type = filter.request_type.map(PrivacyRequestType::as_str);
        let status = filter.status.map(PrivacyRequestStatus::as_str);
        let client = self.pool.get().await.map_err(database_error)?;
        let rows = client
            .query(
                "SELECT id, universe_id, user_id, request_type, status,
                    idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                    legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                    version, unix_seconds(due_at) AS due_at_unix,
                    privacy_request_is_overdue(due_at, status, legal_hold_active) AS overdue
                 FROM gdpr_requests
                 WHERE ($1::BIGINT[] IS NULL OR universe_id = ANY ($1))
                   AND ($2::TEXT IS NULL OR request_type = $2)
                   AND ($3::TEXT IS NULL OR status = $3)
                   AND ($4::INTEGER IS NULL OR user_id = $4)
                   AND ($5::INTEGER IS NULL OR (requested_at, id) <
                        (SELECT last.requested_at, last.id FROM gdpr_requests AS last
                         WHERE last.id = $5))
                 ORDER BY requested_at DESC, id DESC
                 LIMIT $6",
                &[
                    &filter.universes,
                    &request_type,
                    &status,
                    &filter.user_id,
                    &filter.before_request_id,
                    &filter.limit,
                ],
            )
            .await
            .map_err(database_error)?;
        rows.iter()
            .map(|row| Ok((map_request_row(row)?, map_due_date(row))))
            .collect()
    }

    pub async fn privacy_request_detail_for_admin(
        &self,
        universe_id: i64,
        request_id: i32,
    ) -> Result<PrivacyAdminRequestDetail, PrivacyError> {
        if universe_id <= 0 || request_id <= 0 {
            return Err(PrivacyError::InvalidInput(
                "tenant and request ids must be positive",
            ));
        }
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_opt(
                "SELECT id, universe_id, user_id, request_type, status,
                    idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                    legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                    version, unix_seconds(due_at) AS due_at_unix,
                    privacy_request_is_overdue(due_at, status, legal_hold_active) AS overdue
                 FROM gdpr_requests
                 WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &request_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        let request = map_request_row(&row)?;
        let due = map_due_date(&row);
        let timeline_rows = client
            .query(
                "SELECT id, event_type, from_status, to_status, actor_type,
                    reason_code, request_version,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix
                 FROM privacy_request_events
                 WHERE universe_id = $1 AND request_id = $2
                 ORDER BY created_at, id",
                &[&universe_id, &request_id],
            )
            .await
            .map_err(database_error)?;
        let decision_rows = client
            .query(
                "SELECT id, admin_user_id, decision, reason_code,
                    EXTRACT(EPOCH FROM decided_at)::BIGINT AS decided_at_unix
                 FROM privacy_admin_decisions
                 WHERE universe_id = $1 AND request_id = $2
                 ORDER BY decided_at, id",
                &[&universe_id, &request_id],
            )
            .await
            .map_err(database_error)?;
        let execution_rows = client
            .query(
                "SELECT id, action, actor_type, actor_user_id, reason_code,
                    field_names, EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix
                 FROM privacy_execution_events
                 WHERE universe_id = $1 AND request_id = $2
                 ORDER BY created_at, id",
                &[&universe_id, &request_id],
            )
            .await
            .map_err(database_error)?;
        Ok(PrivacyAdminRequestDetail {
            request,
            due,
            timeline: timeline_rows
                .iter()
                .map(map_request_event)
                .collect::<Result<_, _>>()?,
            decisions: decision_rows
                .iter()
                .map(|row| PrivacyAdminDecisionRow {
                    id: row.get("id"),
                    admin_user_id: row.get("admin_user_id"),
                    decision: row.get("decision"),
                    reason_code: row.get("reason_code"),
                    decided_at_unix: row.get("decided_at_unix"),
                })
                .collect(),
            executions: execution_rows
                .iter()
                .map(|row| PrivacyExecutionEventRow {
                    id: row.get("id"),
                    action: row.get("action"),
                    actor_type: row.get("actor_type"),
                    actor_user_id: row.get("actor_user_id"),
                    reason_code: row.get("reason_code"),
                    field_names: row.get("field_names"),
                    created_at_unix: row.get("created_at_unix"),
                })
                .collect(),
        })
    }

    /// How long evidence of new privacy requests is kept in this universe.
    pub async fn privacy_retention_settings(
        &self,
        universe_id: i64,
    ) -> Result<PrivacyRetentionSettings, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_one(
                "SELECT privacy_evidence_retention_months($1) AS months,
                    privacy_request_due_months($1) AS due_months,
                    latest.changed_by_admin_id,
                    EXTRACT(EPOCH FROM latest.created_at)::BIGINT AS changed_at_unix
                 FROM (SELECT 1) AS always
                 LEFT JOIN LATERAL (
                    SELECT changed_by_admin_id, created_at
                    FROM privacy_retention_settings
                    WHERE universe_id = $1 ORDER BY created_at DESC, id DESC LIMIT 1
                 ) AS latest ON TRUE",
                &[&universe_id],
            )
            .await
            .map_err(database_error)?;
        Ok(PrivacyRetentionSettings {
            evidence_retention_months: row.get("months"),
            request_due_months: row.get("due_months"),
            changed_by_admin_id: row.get("changed_by_admin_id"),
            changed_at_unix: row.get("changed_at_unix"),
        })
    }

    /// Changes the period for requests created from now on. More than six
    /// months needs the privacy right and step-up (RET-009), which do not exist
    /// yet, so it is refused here.
    ///
    /// `due_months` is the time in which a request must be answered: one month by
    /// law, and at most the two more that it allows (PRV-018). `None` leaves it.
    pub async fn set_privacy_evidence_retention(
        &self,
        universe_id: i64,
        admin: impl Into<PrivacyStaff>,
        months: i32,
        due_months: Option<i32>,
        reason_code: &str,
    ) -> Result<PrivacyRetentionSettings, PrivacyError> {
        let admin = admin.into();
        validate_reason_code(reason_code)?;
        if !(1..=PRIVACY_EVIDENCE_RETENTION_DEFAULT_MONTHS).contains(&months) {
            return Err(PrivacyError::InvalidInput(
                "evidence retention must be between one and six months",
            ));
        }
        if due_months.is_some_and(|due| !(1..=3).contains(&due)) {
            return Err(PrivacyError::InvalidInput(
                "a request must be answered within one to three months",
            ));
        }
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let _held = admin.enter(&*transaction).await?;
        let inserted = transaction
            .execute(
                "INSERT INTO privacy_retention_settings (
                    universe_id, evidence_retention_months, changed_by_admin_id, reason_code,
                    request_due_months
                 )
                 SELECT $1, $2, id, $4, COALESCE($5, privacy_request_due_months($1)) FROM users
                 WHERE id = $3 AND staff_can(id, $1, 'privacy:retention')
                   AND (privacy_evidence_retention_months($1) <> $2
                        OR privacy_request_due_months($1) <> $5)",
                &[
                    &universe_id,
                    &months,
                    &admin.user_id(),
                    &reason_code.trim(),
                    &due_months,
                ],
            )
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        drop(client);
        let settings = self.privacy_retention_settings(universe_id).await?;
        if inserted == 1 {
            Ok(settings)
        } else if settings.evidence_retention_months == months
            && due_months.is_none_or(|due| due == settings.request_due_months)
        {
            Err(PrivacyError::Conflict("the periods are unchanged"))
        } else {
            Err(PrivacyError::Forbidden)
        }
    }

    pub async fn record_privacy_admin_decision(
        &self,
        input: PrivacyAdminDecisionInput,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        let admin = input.admin_user_id.into();
        self.record_privacy_admin_decision_internal(input, &admin, None)
            .await
    }

    /// The same for somebody whose account may be on another shard.
    /// `admin_user_id` of the input does not count.
    pub async fn record_privacy_decision_of(
        &self,
        admin: &PrivacyStaff,
        input: PrivacyAdminDecisionInput,
        expected_version: Option<i64>,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        if expected_version.is_some_and(|version| version <= 0) {
            return Err(PrivacyError::InvalidInput(
                "expected request version is invalid",
            ));
        }
        let input = PrivacyAdminDecisionInput {
            admin_user_id: admin.user_id(),
            ..input
        };
        self.record_privacy_admin_decision_internal(input, admin, expected_version)
            .await
    }

    pub async fn record_privacy_admin_decision_if_version(
        &self,
        input: PrivacyAdminDecisionInput,
        expected_version: i64,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        let admin = input.admin_user_id.into();
        self.record_privacy_decision_of(&admin, input, Some(expected_version))
            .await
    }

    async fn record_privacy_admin_decision_internal(
        &self,
        input: PrivacyAdminDecisionInput,
        admin: &PrivacyStaff,
        expected_version: Option<i64>,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        validate_reason_code(&input.reason_code)?;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let _held = admin.enter(&*transaction).await?;
        // Before the state of the request, so that the answer is the same in every state.
        if transaction
            .query_opt(
                "SELECT 1 FROM gdpr_requests
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3",
                &[&input.request_id, &input.universe_id, &input.admin_user_id],
            )
            .await
            .map_err(database_error)?
            .is_some()
        {
            return Err(PrivacyError::OwnRequest);
        }
        set_actor(
            &transaction,
            "admin",
            Some(input.admin_user_id),
            input.reason_code.as_str(),
        )
        .await?;
        let request = transaction
            .query_opt(
                "SELECT id, universe_id, user_id, request_type, status,
                    cooling_off_until, legal_hold_active, legal_hold_cycle
                 FROM gdpr_requests
                 WHERE id = $1 AND universe_id = $2
                   AND ($3::BIGINT IS NULL OR version = $3)
                 FOR UPDATE",
                &[&input.request_id, &input.universe_id, &expected_version],
            )
            .await
            .map_err(database_error)?
            .ok_or_else(|| {
                if expected_version.is_some() {
                    PrivacyError::Conflict("privacy request version is stale")
                } else {
                    PrivacyError::NotFound
                }
            })?;
        let user_id: i32 = request.get("user_id");
        let request_type: String = request.get("request_type");
        let status: String = request.get("status");
        let legal_hold: bool = request.get("legal_hold_active");

        if legal_hold && input.decision != PrivacyAdminDecision::ReleaseLegalHold {
            return Err(PrivacyError::LegalHold);
        }
        match input.decision {
            PrivacyAdminDecision::ApplyLegalHold => {
                if matches!(status.as_str(), "completed" | "cancelled" | "rejected") {
                    return Err(PrivacyError::Conflict(
                        "a terminal request cannot receive a legal hold",
                    ));
                }
            }
            PrivacyAdminDecision::ReleaseLegalHold => {
                if !legal_hold {
                    return Err(PrivacyError::Conflict("request has no active legal hold"));
                }
            }
            PrivacyAdminDecision::Reject => {
                if status != "in_review" {
                    return Err(PrivacyError::Conflict(
                        "request is not awaiting an administrative decision",
                    ));
                }
            }
            PrivacyAdminDecision::Approve => {
                let approvable = if request_type == "erasure" {
                    matches!(status.as_str(), "cooling_off" | "in_review")
                } else {
                    status == "in_review"
                };
                if !approvable {
                    return Err(PrivacyError::Conflict(
                        "request is not awaiting an administrative decision",
                    ));
                }
                if matches!(request_type.as_str(), "erasure" | "restriction") {
                    refuse_last_superadmin(&*transaction, user_id).await?;
                }
            }
            PrivacyAdminDecision::CompleteCorrection | PrivacyAdminDecision::CompleteErasure => {
                return Err(PrivacyError::Forbidden);
            }
        }

        let current_cycle: i32 = request.get("legal_hold_cycle");
        let hold_cycle = match input.decision {
            PrivacyAdminDecision::ApplyLegalHold => {
                lock_account_for_hold(&transaction, input.universe_id, user_id).await?;
                Some(current_cycle + 1)
            }
            PrivacyAdminDecision::ReleaseLegalHold => Some(current_cycle),
            _ => None,
        };
        let inserted = transaction
            .execute(
                "INSERT INTO privacy_admin_decisions (
                    request_id, universe_id, user_id, admin_user_id, decision, reason_code,
                    hold_cycle
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT DO NOTHING",
                &[
                    &input.request_id,
                    &input.universe_id,
                    &user_id,
                    &input.admin_user_id,
                    &input.decision.as_str(),
                    &input.reason_code.trim(),
                    &hold_cycle,
                ],
            )
            .await
            .map_err(database_error)?;
        if inserted != 1 {
            return Err(PrivacyError::Conflict(
                "the administrator already recorded this decision",
            ));
        }

        match input.decision {
            PrivacyAdminDecision::ApplyLegalHold => {
                transaction
                    .execute(
                        "UPDATE gdpr_requests
                             SET legal_hold_active = TRUE, legal_hold_at = now(),
                                 legal_hold_by_admin_id = $3,
                                 legal_hold_reason_code = $4,
                                 legal_hold_released_at = NULL,
                                 legal_hold_released_by_admin_id = NULL,
                                 legal_hold_cycle = legal_hold_cycle + 1,
                                 legal_hold_review_on = CURRENT_DATE + $5::INTEGER,
                                 status_before_legal_hold = status,
                                 status = 'blocked_legal_hold'
                             WHERE id = $1 AND universe_id = $2",
                        &[
                            &input.request_id,
                            &input.universe_id,
                            &input.admin_user_id,
                            &input.reason_code.trim(),
                            &super::holds::LEGAL_HOLD_REVIEW_DAYS,
                        ],
                    )
                    .await
                    .map_err(database_error)?;
                invalidate_processing_jobs_for_hold(
                    &transaction,
                    input.request_id,
                    input.universe_id,
                    user_id,
                )
                .await?;
            }
            PrivacyAdminDecision::ReleaseLegalHold => {
                transaction
                    .execute(
                        "UPDATE gdpr_requests
                             SET legal_hold_active = FALSE,
                                 legal_hold_released_at = now(),
                                 legal_hold_released_by_admin_id = $3,
                                 status = CASE status_before_legal_hold
                                    WHEN 'cooling_off' THEN 'cooling_off'
                                    WHEN 'approved' THEN 'approved'
                                    WHEN 'queued' THEN 'queued'
                                    WHEN 'processing' THEN 'queued'
                                    WHEN 'failed' THEN 'queued'
                                    ELSE 'in_review'
                                 END
                             WHERE id = $1 AND universe_id = $2",
                        &[&input.request_id, &input.universe_id, &input.admin_user_id],
                    )
                    .await
                    .map_err(database_error)?;
            }
            PrivacyAdminDecision::Reject => {
                if legal_hold {
                    return Err(PrivacyError::LegalHold);
                }
                transaction
                    .execute(
                        "UPDATE gdpr_requests SET status = 'rejected'
                             WHERE id = $1 AND universe_id = $2 AND status = 'in_review'",
                        &[&input.request_id, &input.universe_id],
                    )
                    .await
                    .map_err(database_error)?;
                cancel_active_jobs(
                    &transaction,
                    input.request_id,
                    input.universe_id,
                    user_id,
                    "request_rejected",
                )
                .await?;
            }
            PrivacyAdminDecision::Approve => {
                if legal_hold {
                    return Err(PrivacyError::LegalHold);
                }
                if request_type == "erasure" {
                    let cooling_elapsed = transaction
                        .query_one(
                            "SELECT cooling_off_until <= now() AS elapsed
                                 FROM gdpr_requests WHERE id = $1",
                            &[&input.request_id],
                        )
                        .await
                        .map_err(database_error)?
                        .get::<_, bool>("elapsed");
                    if !cooling_elapsed {
                        return Err(PrivacyError::CoolingOff);
                    }
                    if status == "cooling_off" {
                        transaction
                            .execute(
                                "UPDATE gdpr_requests SET status = 'in_review'
                                     WHERE id = $1 AND universe_id = $2",
                                &[&input.request_id, &input.universe_id],
                            )
                            .await
                            .map_err(database_error)?;
                    }
                    let enough = transaction
                        .query_one(
                            "SELECT (SELECT COUNT(DISTINCT admin_user_id)
                                     FROM privacy_admin_decisions
                                     WHERE request_id = $1 AND decision = 'approve')
                                    >= privacy_approvals_needed(request_source, user_id) AS enough
                             FROM gdpr_requests WHERE id = $1",
                            &[&input.request_id],
                        )
                        .await
                        .map_err(database_error)?
                        .get::<_, bool>("enough");
                    if enough {
                        transaction
                            .execute(
                                "UPDATE gdpr_requests SET status = 'approved'
                                     WHERE id = $1 AND universe_id = $2",
                                &[&input.request_id, &input.universe_id],
                            )
                            .await
                            .map_err(database_error)?;
                        enqueue_outbox(
                            &transaction,
                            input.request_id,
                            input.universe_id,
                            user_id,
                            "privacy.erasure.execute",
                        )
                        .await?;
                        transaction
                            .execute(
                                "UPDATE gdpr_requests SET status = 'queued'
                                     WHERE id = $1 AND universe_id = $2",
                                &[&input.request_id, &input.universe_id],
                            )
                            .await
                            .map_err(database_error)?;
                    }
                } else if request_type == "correction" {
                    transaction
                        .execute(
                            "UPDATE gdpr_requests SET status = 'approved'
                                 WHERE id = $1 AND universe_id = $2 AND status = 'in_review'",
                            &[&input.request_id, &input.universe_id],
                        )
                        .await
                        .map_err(database_error)?;
                    let has_payload = transaction
                        .query_one(
                            "SELECT request_payload_ciphertext IS NOT NULL AS has_payload
                                 FROM gdpr_requests WHERE id = $1 AND universe_id = $2",
                            &[&input.request_id, &input.universe_id],
                        )
                        .await
                        .map_err(database_error)?
                        .get::<_, bool>("has_payload");
                    if !has_payload {
                        return Err(PrivacyError::Conflict(
                            "correction request has no encrypted change set",
                        ));
                    }
                    enqueue_outbox(
                        &transaction,
                        input.request_id,
                        input.universe_id,
                        user_id,
                        "privacy.correction.apply",
                    )
                    .await?;
                    transaction
                        .execute(
                            "UPDATE gdpr_requests SET status = 'queued'
                                 WHERE id = $1 AND universe_id = $2 AND status = 'approved'",
                            &[&input.request_id, &input.universe_id],
                        )
                        .await
                        .map_err(database_error)?;
                } else {
                    transaction
                        .execute(
                            "UPDATE gdpr_requests SET status = 'approved'
                                 WHERE id = $1 AND universe_id = $2 AND status = 'in_review'",
                            &[&input.request_id, &input.universe_id],
                        )
                        .await
                        .map_err(database_error)?;
                }
            }
            PrivacyAdminDecision::CompleteCorrection | PrivacyAdminDecision::CompleteErasure => {
                return Err(PrivacyError::Forbidden);
            }
        }

        let row = request_row_by_id(&transaction, input.universe_id, input.request_id).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(row)
    }
}

/// Erasure locks the account row before its first irreversible statement and
/// then looks for holds. Taking the same lock here means that either the hold is
/// visible to the erasure, or the erasure is finished and the hold is refused.
async fn lock_account_for_hold(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
) -> Result<(), PrivacyError> {
    let erased: bool = transaction
        .query_opt(
            "SELECT privacy_erased_at IS NOT NULL AS erased
             FROM users WHERE universe_id = $1 AND id = $2
             FOR NO KEY UPDATE",
            &[&universe_id, &user_id],
        )
        .await
        .map_err(database_error)?
        .ok_or(PrivacyError::NotFound)?
        .get("erased");
    if erased {
        return Err(PrivacyError::Conflict("the account is already erased"));
    }
    Ok(())
}

async fn invalidate_processing_jobs_for_hold(
    transaction: &Transaction<'_>,
    request_id: i32,
    universe_id: i64,
    user_id: i32,
) -> Result<u64, PrivacyError> {
    transaction
        .execute(
            "UPDATE privacy_outbox
             SET status = 'retry', available_at = now(),
                 lease_owner = NULL, lease_expires_at = NULL,
                 last_error_code = 'legal_hold', updated_at = now()
             WHERE request_id = $1 AND universe_id = $2 AND user_id = $3
               AND status = 'processing'",
            &[&request_id, &universe_id, &user_id],
        )
        .await
        .map_err(database_error)
}

async fn enqueue_outbox(
    transaction: &Transaction<'_>,
    request_id: i32,
    universe_id: i64,
    user_id: i32,
    event_type: &str,
) -> Result<(), PrivacyError> {
    let dedupe_key = format!("privacy-request:{request_id}:{event_type}");
    transaction
        .execute(
            "INSERT INTO privacy_outbox (
                request_id, universe_id, user_id, event_type, dedupe_key
             ) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (dedupe_key) DO NOTHING",
            &[
                &request_id,
                &universe_id,
                &user_id,
                &event_type,
                &dedupe_key,
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

async fn request_row_by_id(
    transaction: &Transaction<'_>,
    universe_id: i64,
    request_id: i32,
) -> Result<PrivacyRequestRow, PrivacyError> {
    let row = transaction
        .query_opt(
            "SELECT id, universe_id, user_id, request_type, status,
                idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                EXTRACT(EPOCH FROM completed_at)::BIGINT,
                EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                version
             FROM gdpr_requests WHERE id = $1 AND universe_id = $2",
            &[&request_id, &universe_id],
        )
        .await
        .map_err(database_error)?
        .ok_or(PrivacyError::NotFound)?;
    map_request_row(&row)
}

fn map_due_date(row: &tokio_postgres::Row) -> PrivacyDueDate {
    PrivacyDueDate {
        due_at_unix: row.get("due_at_unix"),
        overdue: row.get("overdue"),
    }
}

fn validate_admin_filter(filter: &PrivacyAdminRequestFilter) -> Result<(), PrivacyError> {
    if filter
        .universes
        .iter()
        .flatten()
        .any(|universe_id| *universe_id <= 0)
        || !(1..=200).contains(&filter.limit)
        || filter.user_id.is_some_and(|value| value <= 0)
        || filter.before_request_id.is_some_and(|value| value <= 0)
    {
        return Err(PrivacyError::InvalidInput(
            "privacy administration filter is invalid",
        ));
    }
    Ok(())
}
