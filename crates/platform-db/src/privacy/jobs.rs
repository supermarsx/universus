//! Job claims and leases, corrections and retention.

use tokio_postgres::Transaction;

use super::types::{
    database_error, encode_hex, fixed_array, validate_reason_code, EncryptedPrivacyPayload,
    PrivacyCorrectionPatch, PrivacyError, PrivacyJob, PrivacyRetentionAudit,
    PrivacyRetentionResult,
};
use super::PrivacyStaff;
use crate::{CommunicationEvidenceKey, Database};

impl Database {
    /// Leases due jobs to one worker. Both rows are locked, request first: only a
    /// lock on the outbox row makes PostgreSQL check it again when another worker
    /// claimed the job after this statement took its snapshot.
    pub async fn claim_privacy_jobs(
        &self,
        worker_id: &str,
        universe_id: Option<i64>,
        limit: i64,
        lease_seconds: i64,
    ) -> Result<Vec<PrivacyJob>, PrivacyError> {
        if worker_id.trim().is_empty() || worker_id.len() > 200 {
            return Err(PrivacyError::InvalidInput("worker id is invalid"));
        }
        if !(1..=1000).contains(&limit) || !(1..=3600).contains(&lease_seconds) {
            return Err(PrivacyError::InvalidInput(
                "worker claim bounds are invalid",
            ));
        }
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, "worker_claimed").await?;
        let rows = transaction
            .query(
                "WITH candidates AS (
                    SELECT outbox.id
                    FROM privacy_outbox AS outbox
                    JOIN gdpr_requests AS request
                      ON request.id = outbox.request_id
                     AND request.universe_id = outbox.universe_id
                     AND request.user_id = outbox.user_id
                    WHERE ($1::BIGINT IS NULL OR outbox.universe_id = $1)
                      AND request.legal_hold_active = FALSE
                      AND request.status IN ('queued', 'processing', 'failed')
                      AND (request.request_type <> 'erasure'
                           OR NOT privacy_subject_has_active_legal_hold(
                               outbox.universe_id, outbox.user_id))
                      AND (
                        (outbox.status IN ('pending', 'retry') AND outbox.available_at <= now())
                        OR
                        (outbox.status = 'processing' AND outbox.lease_expires_at <= now())
                      )
                      AND outbox.attempt_count < outbox.max_attempts
                    ORDER BY outbox.available_at, outbox.id
                    FOR UPDATE OF request, outbox SKIP LOCKED
                    LIMIT $2
                 ), claimed AS (
                    UPDATE privacy_outbox AS outbox
                    SET status = 'processing', lease_owner = $3,
                        lease_expires_at = now() + ($4::BIGINT * interval '1 second'),
                        attempt_count = outbox.attempt_count + 1,
                        last_error_code = NULL, updated_at = now()
                    FROM candidates
                    WHERE outbox.id = candidates.id
                    RETURNING outbox.id, outbox.request_id, outbox.universe_id,
                        outbox.user_id, outbox.event_type, outbox.attempt_count,
                        EXTRACT(EPOCH FROM outbox.lease_expires_at)::BIGINT AS lease_expires_at_unix
                 )
                 SELECT * FROM claimed ORDER BY id",
                &[&universe_id, &limit, &worker_id.trim(), &lease_seconds],
            )
            .await
            .map_err(database_error)?;
        if !rows.is_empty() {
            let ids: Vec<i64> = rows.iter().map(|row| row.get("id")).collect();
            transaction
                .execute(
                    "UPDATE gdpr_requests AS request
                     SET status = 'processing', processed_at = COALESCE(processed_at, now())
                     FROM privacy_outbox AS outbox
                     WHERE outbox.id = ANY($1)
                       AND request.id = outbox.request_id
                       AND request.universe_id = outbox.universe_id
                       AND request.user_id = outbox.user_id
                       AND request.status IN ('queued', 'failed')",
                    &[&ids],
                )
                .await
                .map_err(database_error)?;
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(rows
            .iter()
            .map(|row| PrivacyJob {
                id: row.get("id"),
                request_id: row.get("request_id"),
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                event_type: row.get("event_type"),
                attempt_count: row.get("attempt_count"),
                lease_expires_at_unix: row.get("lease_expires_at_unix"),
            })
            .collect())
    }

    pub async fn privacy_correction_payload_for_job(
        &self,
        job_id: i64,
        worker_id: &str,
    ) -> Result<EncryptedPrivacyPayload, PrivacyError> {
        if job_id <= 0 || worker_id.trim().is_empty() || worker_id.len() > 200 {
            return Err(PrivacyError::InvalidInput(
                "privacy correction worker identity is invalid",
            ));
        }
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_opt(
                "SELECT request.request_payload_ciphertext, request.payload_key_id,
                    request.payload_nonce, request.payload_sha256
                 FROM privacy_outbox AS outbox
                 JOIN gdpr_requests AS request
                   ON request.id = outbox.request_id
                  AND request.universe_id = outbox.universe_id
                  AND request.user_id = outbox.user_id
                 WHERE outbox.id = $1
                   AND outbox.event_type = 'privacy.correction.apply'
                   AND outbox.status = 'processing'
                   AND outbox.lease_owner = $2
                   AND outbox.lease_expires_at > now()
                   AND request.request_type = 'correction'
                   AND request.status = 'processing'
                   AND request.legal_hold_active = FALSE",
                &[&job_id, &worker_id.trim()],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::LeaseLost)?;
        let ciphertext: Option<Vec<u8>> = row.get("request_payload_ciphertext");
        let key_id: Option<String> = row.get("payload_key_id");
        let nonce: Option<Vec<u8>> = row.get("payload_nonce");
        let digest: Option<Vec<u8>> = row.get("payload_sha256");
        Ok(EncryptedPrivacyPayload {
            ciphertext: ciphertext.ok_or(PrivacyError::Conflict(
                "correction request has no encrypted change set",
            ))?,
            key_id: key_id.ok_or(PrivacyError::Conflict(
                "correction request has no encryption key id",
            ))?,
            nonce: fixed_array::<12>(nonce.ok_or(PrivacyError::Conflict(
                "correction request has no encryption nonce",
            ))?)?,
            plaintext_sha256: fixed_array::<32>(digest.ok_or(PrivacyError::Conflict(
                "correction request has no plaintext digest",
            ))?)?,
        })
    }

    pub async fn complete_privacy_correction_job(
        &self,
        job_id: i64,
        worker_id: &str,
        mut patch: PrivacyCorrectionPatch,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<bool, PrivacyError> {
        normalize_correction_patch(&mut patch)?;
        let mut fields = patch.field_names();
        fields.sort_unstable();
        fields.dedup();
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, "correction_applied").await?;
        let Some((request, job)) = lock_request_and_job(&transaction, job_id).await? else {
            return Err(PrivacyError::NotFound);
        };
        if job.status == "delivered" {
            return Ok(false);
        }
        validate_job_lease(&job, worker_id, "privacy.correction.apply")?;
        validate_request_for_job(&request, "privacy.correction.apply")?;
        let actor_hmac =
            evidence_key.evidence_hmac("communication-actor-v1", "service:app-privacy-worker");
        set_communication_contact_actor(&transaction, &actor_hmac, "privacy_correction").await?;
        let phone_requested = patch.phone_number.is_some();
        let phone_value = patch.phone_number.clone().flatten();

        let changed = transaction
            .execute(
                "UPDATE users
                 SET username = COALESCE($3, username),
                     email = COALESCE($4, email),
                     phone_number = CASE WHEN $5 THEN $6 ELSE phone_number END
                 WHERE universe_id = $1 AND id = $2
                   AND privacy_erased_at IS NULL",
                &[
                    &job.universe_id,
                    &job.user_id,
                    &patch.username,
                    &patch.email,
                    &phone_requested,
                    &phone_value,
                ],
            )
            .await
            .map_err(correction_database_error)?;
        if changed != 1 {
            return Err(PrivacyError::NotFound);
        }
        transaction
            .execute(
                "INSERT INTO privacy_correction_executions (
                    request_id, universe_id, user_id, applied_fields
                 ) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (request_id) DO NOTHING",
                &[&job.request_id, &job.universe_id, &job.user_id, &fields],
            )
            .await
            .map_err(database_error)?;
        let completed = transaction
            .query_opt(
                "UPDATE gdpr_requests
                 SET status = 'completed', correction_applied_at = now(),
                     request_payload_ciphertext = NULL, payload_key_id = NULL,
                     payload_nonce = NULL, payload_sha256 = NULL
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                   AND status = 'processing' AND legal_hold_active = FALSE
                 RETURNING version",
                &[&job.request_id, &job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::Conflict(
                "privacy request is no longer executable",
            ))?;
        let version: i64 = completed.get("version");
        insert_privacy_execution_event(
            &transaction,
            &job,
            "correction_applied",
            "worker",
            None,
            "correction_applied",
            &fields,
            None,
        )
        .await?;
        insert_privacy_request_execution_event(
            &transaction,
            &job,
            "correction_applied",
            version,
            "correction_applied",
        )
        .await?;
        mark_job_delivered(&transaction, job_id, worker_id).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(true)
    }

    pub async fn fail_privacy_job(
        &self,
        job_id: i64,
        worker_id: &str,
        error_code: &str,
        retry_delay_seconds: i64,
    ) -> Result<(), PrivacyError> {
        validate_reason_code(error_code)?;
        if !(0..=24 * 60 * 60).contains(&retry_delay_seconds) {
            return Err(PrivacyError::InvalidInput("retry delay is invalid"));
        }
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, error_code).await?;
        let Some((request, job)) = lock_request_and_job(&transaction, job_id).await? else {
            return Err(PrivacyError::NotFound);
        };
        validate_job_lease_any_type(&job, worker_id)?;
        validate_request_for_job(&request, &job.event_type)?;
        let terminal = job.attempt_count >= job.max_attempts;
        let updated = transaction
            .execute(
                "UPDATE privacy_outbox
                 SET status = CASE WHEN $4 THEN 'dead' ELSE 'retry' END,
                     available_at = now() + ($5::BIGINT * interval '1 second'),
                     lease_owner = NULL, lease_expires_at = NULL,
                     last_error_code = $3, updated_at = now()
                 WHERE id = $1 AND status = 'processing' AND lease_owner = $2",
                &[
                    &job_id,
                    &worker_id.trim(),
                    &error_code.trim(),
                    &terminal,
                    &retry_delay_seconds,
                ],
            )
            .await
            .map_err(database_error)?;
        if updated != 1 {
            return Err(PrivacyError::LeaseLost);
        }
        let request_updated = transaction
            .execute(
                "UPDATE gdpr_requests
                 SET status = CASE WHEN $4 THEN 'failed' ELSE 'queued' END
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                   AND status = 'processing' AND legal_hold_active = FALSE",
                &[&job.request_id, &job.universe_id, &job.user_id, &terminal],
            )
            .await
            .map_err(database_error)?;
        if request_updated != 1 {
            return Err(PrivacyError::Conflict(
                "privacy request is no longer executable",
            ));
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub async fn purge_privacy_retention(
        &self,
        delivered_outbox_retention_days: i32,
    ) -> Result<PrivacyRetentionResult, PrivacyError> {
        self.run_privacy_retention(
            delivered_outbox_retention_days,
            PrivacyRetentionAudit {
                universe_id: None,
                admin_user_id: None,
                communication_evidence_redacted: 0,
                communication_events_deleted: 0,
            },
        )
        .await
        .map(|(result, _)| result)
    }

    /// Applies privacy retention and appends its immutable audit row in the
    /// same transaction. Any audit failure rolls all destructive work back.
    pub async fn run_privacy_retention(
        &self,
        delivered_outbox_retention_days: i32,
        audit: PrivacyRetentionAudit,
    ) -> Result<(PrivacyRetentionResult, i64), PrivacyError> {
        let admin = audit.admin_user_id.map(PrivacyStaff::from);
        self.run_privacy_retention_by(delivered_outbox_retention_days, audit, admin)
            .await
    }

    /// The same for staff whose account may be on another shard.
    pub async fn run_privacy_retention_by(
        &self,
        delivered_outbox_retention_days: i32,
        audit: PrivacyRetentionAudit,
        admin: Option<PrivacyStaff>,
    ) -> Result<(PrivacyRetentionResult, i64), PrivacyError> {
        let audit = PrivacyRetentionAudit {
            admin_user_id: admin.as_ref().map(PrivacyStaff::user_id),
            ..audit
        };
        if !(1..=3650).contains(&delivered_outbox_retention_days) {
            return Err(PrivacyError::InvalidInput("outbox retention is invalid"));
        }
        if audit.universe_id.is_some_and(|value| value <= 0)
            || audit.admin_user_id.is_some_and(|value| value <= 0)
            || audit.admin_user_id.is_some() != audit.universe_id.is_some()
        {
            return Err(PrivacyError::InvalidInput(
                "privacy retention actor is invalid",
            ));
        }
        let universe_id = audit.universe_id;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let _held = match &admin {
            Some(admin) => admin.enter(&*transaction).await?,
            None => None,
        };
        set_actor(
            &transaction,
            if audit.admin_user_id.is_some() {
                "admin"
            } else {
                "system"
            },
            audit.admin_user_id,
            "retention_expired",
        )
        .await?;
        let artifacts_purged = transaction
            .execute(
                "UPDATE privacy_export_artifacts AS artifact
                 SET ciphertext = NULL, encryption_key_id = NULL,
                     encryption_nonce = NULL, plaintext_sha256 = NULL,
                     download_token_digest = NULL, token_issued_at = NULL,
                     token_expires_at = NULL, purged_at = now()
                 FROM gdpr_requests AS request
                 WHERE request.id = artifact.request_id
                   AND request.universe_id = artifact.universe_id
                   AND request.user_id = artifact.user_id
                   AND request.legal_hold_active = FALSE
                   AND NOT EXISTS (SELECT 1 FROM privacy_legal_holds AS held
                                   WHERE held.user_id = request.user_id AND held.released_at IS NULL)
                   AND ($1::BIGINT IS NULL OR request.universe_id = $1)
                   AND artifact.purged_at IS NULL
                   AND artifact.expires_at <= now()",
                &[&universe_id],
            )
            .await
            .map_err(database_error)?;
        let request_payloads_redacted = transaction
            .execute(
                "UPDATE gdpr_requests
                 SET request_payload_ciphertext = NULL, payload_key_id = NULL,
                     payload_nonce = NULL, payload_sha256 = NULL
                 WHERE legal_hold_active = FALSE
                   AND NOT EXISTS (SELECT 1 FROM privacy_legal_holds AS held
                                   WHERE held.user_id = gdpr_requests.user_id AND held.released_at IS NULL)
                   AND ($1::BIGINT IS NULL OR universe_id = $1)
                   AND retention_until <= now()
                   AND status IN ('completed', 'cancelled', 'rejected')
                   AND request_payload_ciphertext IS NOT NULL",
                &[&universe_id],
            )
            .await
            .map_err(database_error)?;
        let outbox_rows_deleted = transaction
            .execute(
                "DELETE FROM privacy_outbox AS outbox
                 WHERE outbox.status IN ('delivered', 'cancelled', 'dead')
                   AND outbox.updated_at < now() - ($1::INTEGER * interval '1 day')
                   AND ($2::BIGINT IS NULL OR outbox.universe_id = $2)
                   AND NOT EXISTS (
                       SELECT 1 FROM gdpr_requests AS request
                       WHERE request.id = outbox.request_id
                         AND request.universe_id = outbox.universe_id
                         AND request.user_id = outbox.user_id
                         AND request.legal_hold_active = TRUE
                   )
                   AND NOT EXISTS (SELECT 1 FROM privacy_legal_holds AS held
                                   WHERE held.user_id = outbox.user_id AND held.released_at IS NULL)",
                &[&delivered_outbox_retention_days, &universe_id],
            )
            .await
            .map_err(database_error)?;
        let result = PrivacyRetentionResult {
            artifacts_purged,
            request_payloads_redacted,
            outbox_rows_deleted,
        };
        let run_id: i64 = transaction
            .query_one(
                "INSERT INTO privacy_retention_runs (
                    universe_id, actor_type, actor_user_id, reason_code,
                    artifacts_purged, request_payloads_redacted,
                    privacy_outbox_rows_deleted,
                    communication_evidence_redacted,
                    communication_events_deleted
                 ) VALUES (
                    $1, CASE WHEN $2::INTEGER IS NULL THEN 'system' ELSE 'admin' END,
                    $2, 'retention_expired', $3, $4, $5, $6, $7
                 ) RETURNING id",
                &[
                    &audit.universe_id,
                    &audit.admin_user_id,
                    &(result.artifacts_purged as i64),
                    &(result.request_payloads_redacted as i64),
                    &(result.outbox_rows_deleted as i64),
                    &(audit.communication_evidence_redacted as i64),
                    &(audit.communication_events_deleted as i64),
                ],
            )
            .await
            .map_err(database_error)?
            .get("id");
        transaction.commit().await.map_err(database_error)?;
        Ok((result, run_id))
    }
}

pub fn validate_privacy_correction_patch(
    mut patch: PrivacyCorrectionPatch,
) -> Result<PrivacyCorrectionPatch, PrivacyError> {
    normalize_correction_patch(&mut patch)?;
    Ok(patch)
}

fn normalize_correction_patch(patch: &mut PrivacyCorrectionPatch) -> Result<(), PrivacyError> {
    if let Some(username) = &mut patch.username {
        *username = username.trim().to_string();
        if !(3..=32).contains(&username.len())
            || crate::reserved_player_name(username)
            || !username
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(PrivacyError::InvalidInput("correction username is invalid"));
        }
    }
    if let Some(email) = &mut patch.email {
        *email = email.trim().to_ascii_lowercase();
        let mut parts = email.split('@');
        let local = parts.next().unwrap_or_default();
        let domain = parts.next().unwrap_or_default();
        if !(3..=254).contains(&email.len())
            || local.is_empty()
            || domain.is_empty()
            || !domain.contains('.')
            || parts.next().is_some()
            || email.bytes().any(|byte| byte.is_ascii_whitespace())
        {
            return Err(PrivacyError::InvalidInput("correction email is invalid"));
        }
    }
    if let Some(Some(phone)) = &mut patch.phone_number {
        *phone = phone.trim().to_string();
        if !(8..=16).contains(&phone.len())
            || !phone.starts_with('+')
            || !phone[1..].bytes().all(|byte| byte.is_ascii_digit())
            || phone.as_bytes().get(1) == Some(&b'0')
        {
            return Err(PrivacyError::InvalidInput(
                "correction phone number is invalid",
            ));
        }
    }
    if patch.field_names().is_empty() {
        return Err(PrivacyError::InvalidInput("correction change set is empty"));
    }
    Ok(())
}

#[cfg(test)]
mod correction_name_tests {
    use super::*;

    #[test]
    fn requests_cannot_rename_a_player_to_a_staff_role() {
        let patch = |username: &str| PrivacyCorrectionPatch {
            username: Some(username.to_string()),
            email: None,
            phone_number: None,
        };
        assert!(validate_privacy_correction_patch(patch("  sTa_Ff  ")).is_err());
        assert!(validate_privacy_correction_patch(patch("Lynx-3")).is_ok());
    }
}

fn correction_database_error(error: tokio_postgres::Error) -> PrivacyError {
    if error.code().is_some_and(|code| code.code() == "23505") {
        PrivacyError::Conflict("corrected identity is already in use")
    } else {
        database_error(error)
    }
}

pub(crate) async fn set_communication_contact_actor(
    transaction: &Transaction<'_>,
    actor_hmac: &[u8; 32],
    reason_code: &str,
) -> Result<(), PrivacyError> {
    transaction
        .execute(
            "SELECT set_config('app.communication_actor_subject_hmac', $1, TRUE),
                    set_config('app.communication_change_reason', $2, TRUE)",
            &[&encode_hex(actor_hmac), &reason_code],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn insert_privacy_execution_event(
    transaction: &Transaction<'_>,
    job: &LockedJob,
    action: &str,
    actor_type: &str,
    actor_user_id: Option<i32>,
    reason_code: &str,
    field_names: &[String],
    subject_hmac: Option<&[u8; 32]>,
) -> Result<(), PrivacyError> {
    let dedupe_key = format!("privacy-execution:{}:{action}", job.request_id);
    let subject_hmac = subject_hmac.map(|value| value.as_slice());
    transaction
        .execute(
            "INSERT INTO privacy_execution_events (
                request_id, universe_id, user_id, action, actor_type,
                actor_user_id, reason_code, field_names, subject_hmac, dedupe_key
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             ON CONFLICT (dedupe_key) DO NOTHING",
            &[
                &job.request_id,
                &job.universe_id,
                &job.user_id,
                &action,
                &actor_type,
                &actor_user_id,
                &reason_code,
                &field_names,
                &subject_hmac,
                &dedupe_key,
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

pub(crate) async fn insert_privacy_request_execution_event(
    transaction: &Transaction<'_>,
    job: &LockedJob,
    event_type: &str,
    request_version: i64,
    reason_code: &str,
) -> Result<(), PrivacyError> {
    let dedupe_key = format!("{}:{request_version}:{event_type}", job.request_id);
    transaction
        .execute(
            "INSERT INTO privacy_request_events (
                request_id, universe_id, user_id, event_type, from_status,
                to_status, actor_type, actor_user_id, reason_code,
                request_version, dedupe_key
             ) VALUES ($1, $2, $3, $4, 'processing', 'completed',
                'worker', NULL, $5, $6, $7)
             ON CONFLICT (dedupe_key) DO NOTHING",
            &[
                &job.request_id,
                &job.universe_id,
                &job.user_id,
                &event_type,
                &reason_code,
                &request_version,
                &dedupe_key,
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

#[derive(Debug)]
pub(crate) struct LockedRequest {
    pub(crate) request_type: String,
    pub(crate) status: String,
    pub(crate) legal_hold_active: bool,
}

#[derive(Debug)]
pub(crate) struct LockedJob {
    pub(crate) request_id: i32,
    pub(crate) universe_id: i64,
    pub(crate) user_id: i32,
    pub(crate) event_type: String,
    pub(crate) status: String,
    pub(crate) lease_owner: Option<String>,
    pub(crate) lease_current: bool,
    pub(crate) attempt_count: i32,
    pub(crate) max_attempts: i32,
}

/// Locks lifecycle rows in the global order used by cancellation, legal-hold,
/// claim, failure and completion transactions: request first, outbox second.
/// Reading immutable identity before either lock lets a worker locate the
/// request without ever taking the outbox lock first.
pub(crate) async fn lock_request_and_job(
    transaction: &Transaction<'_>,
    job_id: i64,
) -> Result<Option<(LockedRequest, LockedJob)>, PrivacyError> {
    let Some(identity) = transaction
        .query_opt(
            "SELECT request_id, universe_id, user_id
             FROM privacy_outbox WHERE id = $1",
            &[&job_id],
        )
        .await
        .map_err(database_error)?
    else {
        return Ok(None);
    };
    let request_id = identity.get::<_, i32>("request_id");
    let universe_id = identity.get::<_, i64>("universe_id");
    let user_id = identity.get::<_, i32>("user_id");
    let request = transaction
        .query_opt(
            "SELECT request_type, status, legal_hold_active
             FROM gdpr_requests
             WHERE id = $1 AND universe_id = $2 AND user_id = $3
             FOR UPDATE",
            &[&request_id, &universe_id, &user_id],
        )
        .await
        .map_err(database_error)?
        .ok_or(PrivacyError::NotFound)?;
    let Some(job) = lock_job(transaction, job_id).await? else {
        return Ok(None);
    };
    if job.request_id != request_id || job.universe_id != universe_id || job.user_id != user_id {
        return Err(PrivacyError::Conflict("privacy job identity changed"));
    }
    Ok(Some((
        LockedRequest {
            request_type: request.get("request_type"),
            status: request.get("status"),
            legal_hold_active: request.get("legal_hold_active"),
        },
        job,
    )))
}

async fn lock_job(
    transaction: &Transaction<'_>,
    job_id: i64,
) -> Result<Option<LockedJob>, PrivacyError> {
    let row = transaction
        .query_opt(
            "SELECT request_id, universe_id, user_id, event_type, status,
                lease_owner, COALESCE(lease_expires_at > now(), FALSE) AS lease_current,
                attempt_count, max_attempts
             FROM privacy_outbox WHERE id = $1 FOR UPDATE",
            &[&job_id],
        )
        .await
        .map_err(database_error)?;
    Ok(row.map(|row| LockedJob {
        request_id: row.get("request_id"),
        universe_id: row.get("universe_id"),
        user_id: row.get("user_id"),
        event_type: row.get("event_type"),
        status: row.get("status"),
        lease_owner: row.get("lease_owner"),
        lease_current: row.get("lease_current"),
        attempt_count: row.get("attempt_count"),
        max_attempts: row.get("max_attempts"),
    }))
}

pub(crate) fn validate_job_lease(
    job: &LockedJob,
    worker_id: &str,
    expected_event: &str,
) -> Result<(), PrivacyError> {
    validate_job_lease_any_type(job, worker_id)?;
    if job.event_type != expected_event {
        return Err(PrivacyError::Conflict(
            "worker handler does not match job type",
        ));
    }
    Ok(())
}

pub(crate) fn validate_job_lease_any_type(
    job: &LockedJob,
    worker_id: &str,
) -> Result<(), PrivacyError> {
    if job.status != "processing"
        || job.lease_owner.as_deref() != Some(worker_id.trim())
        || !job.lease_current
    {
        return Err(PrivacyError::LeaseLost);
    }
    Ok(())
}

pub(crate) fn validate_request_for_job(
    request: &LockedRequest,
    event_type: &str,
) -> Result<(), PrivacyError> {
    if request.legal_hold_active {
        return Err(PrivacyError::LegalHold);
    }
    if request.status != "processing" {
        return Err(PrivacyError::Conflict(
            "privacy request is no longer executable",
        ));
    }
    let expected_request_type = match event_type {
        "privacy.export.prepare" => "export",
        "privacy.restriction.apply" => "restriction",
        "privacy.erasure.invalidate_access" | "privacy.erasure.execute" => "erasure",
        "privacy.correction.apply" => "correction",
        _ => {
            return Err(PrivacyError::Conflict(
                "worker handler does not match job type",
            ))
        }
    };
    if request.request_type != expected_request_type {
        return Err(PrivacyError::Conflict(
            "worker handler does not match request type",
        ));
    }
    Ok(())
}

pub(crate) async fn mark_job_delivered(
    transaction: &Transaction<'_>,
    job_id: i64,
    worker_id: &str,
) -> Result<(), PrivacyError> {
    let updated = transaction
        .execute(
            "UPDATE privacy_outbox
             SET status = 'delivered', delivered_at = now(),
                 lease_owner = NULL, lease_expires_at = NULL, updated_at = now()
             WHERE id = $1 AND status = 'processing' AND lease_owner = $2
               AND lease_expires_at > now()",
            &[&job_id, &worker_id.trim()],
        )
        .await
        .map_err(database_error)?;
    if updated == 1 {
        Ok(())
    } else {
        Err(PrivacyError::LeaseLost)
    }
}

pub(crate) async fn cancel_active_jobs(
    transaction: &Transaction<'_>,
    request_id: i32,
    universe_id: i64,
    user_id: i32,
    reason_code: &str,
) -> Result<u64, PrivacyError> {
    transaction
        .execute(
            "UPDATE privacy_outbox
             SET status = 'cancelled', lease_owner = NULL, lease_expires_at = NULL,
                 last_error_code = $4, updated_at = now()
             WHERE request_id = $1 AND universe_id = $2 AND user_id = $3
               AND status IN ('pending', 'retry', 'processing')",
            &[&request_id, &universe_id, &user_id, &reason_code.trim()],
        )
        .await
        .map_err(database_error)
}

pub(crate) async fn revoke_sessions(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), PrivacyError> {
    transaction
        .execute(
            "UPDATE user_sessions
             SET status = 'revoked', last_activity = now()
             WHERE user_id = $1 AND status = 'active'",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

pub(crate) async fn set_actor(
    transaction: &Transaction<'_>,
    actor_type: &str,
    actor_user_id: Option<i32>,
    reason_code: &str,
) -> Result<(), PrivacyError> {
    transaction
        .query_one(
            "SELECT set_config('app.privacy_actor_type', $1, TRUE),
                    set_config('app.privacy_actor_user_id', COALESCE($2::INTEGER::TEXT, ''), TRUE),
                    set_config('app.privacy_reason_code', $3, TRUE)",
            &[&actor_type, &actor_user_id, &reason_code],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}
