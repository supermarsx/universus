//! Erasure authorization and execution.

use tokio_postgres::Transaction;
use zeroize::{Zeroize, Zeroizing};

use super::jobs::{
    insert_privacy_execution_event, insert_privacy_request_execution_event, lock_request_and_job,
    mark_job_delivered, revoke_sessions, set_actor, set_communication_contact_actor,
    validate_job_lease, validate_job_lease_any_type, validate_request_for_job,
};
use super::types::{database_error, encode_hex, PrivacyErasureResult, PrivacyError};
use crate::rbac::staff_account_error;
use crate::{CommunicationEvidenceKey, Database};

impl Database {
    pub async fn complete_erasure_authorization_job(
        &self,
        job_id: i64,
        worker_id: &str,
    ) -> Result<bool, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, "erasure_access_invalidated").await?;
        let Some((request, job)) = lock_request_and_job(&transaction, job_id).await? else {
            return Err(PrivacyError::NotFound);
        };
        if job.status == "delivered" {
            return Ok(false);
        }
        validate_job_lease(&job, worker_id, "privacy.erasure.invalidate_access")?;
        validate_request_for_job(&request, "privacy.erasure.invalidate_access")?;
        transaction
            .query_opt(
                "SELECT id FROM users WHERE universe_id = $1 AND id = $2 FOR UPDATE",
                &[&job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        refuse_while_account_is_held(&transaction, job.universe_id, job.user_id).await?;
        transaction
            .execute(
                "UPDATE users
                 SET privacy_erasure_pending = TRUE,
                     privacy_restriction_active = TRUE,
                     privacy_restricted_at = COALESCE(privacy_restricted_at, now()),
                     auth_epoch = auth_epoch + 1
                 WHERE universe_id = $1 AND id = $2",
                &[&job.universe_id, &job.user_id],
            )
            .await
            .map_err(staff_account_error)?;
        revoke_sessions(&transaction, job.user_id).await?;
        let authorized = transaction
            .execute(
                "UPDATE gdpr_requests SET status = 'approved'
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                   AND status = 'processing' AND legal_hold_active = FALSE",
                &[&job.request_id, &job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?;
        if authorized != 1 {
            return Err(PrivacyError::Conflict(
                "privacy request is no longer executable",
            ));
        }
        mark_job_delivered(&transaction, job_id, worker_id).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(true)
    }

    pub async fn complete_privacy_erasure_job(
        &self,
        job_id: i64,
        worker_id: &str,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<PrivacyErasureResult, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, "erasure_completed").await?;
        let Some((request, job)) = lock_request_and_job(&transaction, job_id).await? else {
            return Err(PrivacyError::NotFound);
        };
        if job.status == "delivered" {
            let existing = erasure_execution_result(&transaction, job.request_id).await?;
            return Ok(PrivacyErasureResult {
                already_completed: true,
                ..existing
            });
        }
        validate_job_lease_any_type(&job, worker_id)?;
        if !matches!(
            job.event_type.as_str(),
            "privacy.erasure.execute" | "privacy.erasure.invalidate_access"
        ) {
            return Err(PrivacyError::Conflict(
                "privacy outbox event type does not match erasure execution",
            ));
        }
        validate_request_for_job(&request, "privacy.erasure.execute")?;

        let subject = transaction
            .query_opt(
                "SELECT username, email, phone_number, privacy_erased_at IS NOT NULL AS erased
                 FROM users
                 WHERE universe_id = $1 AND id = $2
                 FOR UPDATE",
                &[&job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        if subject.get::<_, bool>("erased") {
            let existing = erasure_execution_result(&transaction, job.request_id).await?;
            mark_job_delivered(&transaction, job_id, worker_id).await?;
            transaction.commit().await.map_err(database_error)?;
            return Ok(PrivacyErasureResult {
                already_completed: true,
                ..existing
            });
        }

        refuse_while_account_is_held(&transaction, job.universe_id, job.user_id).await?;

        let mut subject_material = Zeroizing::new(format!(
            "{}\0{}\0{}\0{}\0{}",
            job.universe_id,
            job.user_id,
            subject.get::<_, String>("username"),
            subject.get::<_, String>("email"),
            subject
                .get::<_, Option<String>>("phone_number")
                .unwrap_or_default()
        ));
        let subject_hmac =
            evidence_key.evidence_hmac("privacy-erased-subject-v1", subject_material.as_str());
        subject_material.zeroize();
        let actor_hmac =
            evidence_key.evidence_hmac("communication-actor-v1", "service:app-privacy-worker");
        set_communication_contact_actor(&transaction, &actor_hmac, "privacy_erasure").await?;

        let pseudonym_suffix = encode_hex(&subject_hmac[..8]);
        let pseudonym = format!("erased-{}-{pseudonym_suffix}", job.request_id);
        let pseudonymous_email = format!("{pseudonym}@privacy.invalid");

        let mut credentials_deleted = 0u64;
        for (table, column) in [
            ("account_transfers", "user_id"),
            ("account_data_backups", "user_id"),
            ("email_verifications", "user_id"),
            ("sms_verifications", "user_id"),
            ("password_resets", "user_id"),
            ("two_factor_auth", "user_id"),
            ("oauth_accounts", "user_id"),
            ("oauth_connections", "user_id"),
            ("oauth_tokens", "user_id"),
            ("user_devices", "user_id"),
            ("trusted_devices", "user_id"),
            ("device_sessions", "user_id"),
        ] {
            credentials_deleted = credentials_deleted.saturating_add(
                delete_subject_rows_if_present(
                    &transaction,
                    table,
                    column,
                    job.universe_id,
                    job.user_id,
                )
                .await?,
            );
        }

        let mut sessions_deleted = 0u64;
        for (table, column) in [("auth_sessions", "user_id"), ("user_sessions", "user_id")] {
            sessions_deleted = sessions_deleted.saturating_add(
                delete_subject_rows_if_present(
                    &transaction,
                    table,
                    column,
                    job.universe_id,
                    job.user_id,
                )
                .await?,
            );
        }

        let mut personal_content_deleted = 0u64;
        personal_content_deleted = personal_content_deleted.saturating_add(
            transaction
                .execute(
                    "DELETE FROM private_conversations
                     WHERE user1_id = $1 OR user2_id = $1",
                    &[&job.user_id],
                )
                .await
                .map_err(database_error)?,
        );
        for (table, column) in [
            ("private_messages", "sender_id"),
            ("alliance_chat", "user_id"),
            ("alliance_messages", "sender_id"),
            ("chat_messages", "user_id"),
            ("notifications", "user_id"),
            ("user_activity_logs", "user_id"),
            ("espionage_reports", "spy_id"),
            ("espionage_reports", "target_owner_id"),
            ("acs_invitations", "user_id"),
            ("acs_invitations", "invited_by"),
            ("alliance_depot_supplies", "host_user_id"),
            ("alliance_depot_supplies", "guest_user_id"),
        ] {
            personal_content_deleted = personal_content_deleted.saturating_add(
                delete_subject_rows_if_present(
                    &transaction,
                    table,
                    column,
                    job.universe_id,
                    job.user_id,
                )
                .await?,
            );
        }
        personal_content_deleted = personal_content_deleted.saturating_add(
            transaction
                .execute(
                    "DELETE FROM messages
                     WHERE from_user_id = $1 OR to_user_id = $1",
                    &[&job.user_id],
                )
                .await
                .map_err(database_error)?,
        );
        personal_content_deleted = personal_content_deleted.saturating_add(
            transaction
                .execute(
                    "DELETE FROM shard_chat_messages
                     WHERE sender_id = $1 OR recipient_id = $1",
                    &[&job.user_id],
                )
                .await
                .map_err(database_error)?,
        );

        // A battle is also the opponent's record. It names accounts by number only,
        // so it stays under the pseudonym until all who fought are erased.
        personal_content_deleted = personal_content_deleted.saturating_add(
            transaction
                .execute(
                    "DELETE FROM combat_reports AS report
                     WHERE report.universe_id = $1
                       AND (report.attacker_id = $2 OR report.defender_id = $2
                            OR EXISTS (SELECT 1 FROM combat_report_participants AS part
                                       WHERE part.report_id = report.id AND part.user_id = $2))
                       AND NOT EXISTS (
                           SELECT 1 FROM users AS other
                           WHERE (other.id IN (report.attacker_id, report.defender_id)
                                  OR other.id IN (SELECT user_id FROM combat_report_participants
                                                  WHERE report_id = report.id))
                             AND other.id <> $2
                             AND other.privacy_erased_at IS NULL)",
                    &[&job.universe_id, &job.user_id],
                )
                .await
                .map_err(database_error)?,
        );

        personal_content_deleted = personal_content_deleted.saturating_add(
            redact_subject_metadata(&transaction, job.universe_id, job.user_id, &pseudonym).await?,
        );

        let user_updated = transaction
            .execute(
                "UPDATE users
                 SET username = $3,
                     email = $4,
                     password_hash = '!privacy-erased!',
                     phone_number = NULL,
                     email_verified = FALSE,
                     email_verified_at = NULL,
                     phone_verified = FALSE,
                     phone_verified_at = NULL,
                     last_login = NULL,
                     last_login_at = NULL,
                     last_ip = NULL,
                     last_login_ip = NULL,
                     country_code = NULL,
                     referral_source = NULL,
                     admin_notes = NULL,
                     admin_flags = NULL,
                     alliance_id = NULL,
                     is_banned = TRUE,
                     is_locked = TRUE,
                     locked_at = CURRENT_TIMESTAMP,
                     locked_reason = 'privacy_erasure',
                     account_status = 'deleted',
                     deleted_at = CURRENT_TIMESTAMP,
                     deletion_reason = 'privacy_erasure',
                     privacy_restriction_active = TRUE,
                     privacy_restricted_at = COALESCE(privacy_restricted_at, now()),
                     privacy_erasure_pending = FALSE,
                     privacy_erased_at = now(),
                     privacy_subject_hmac = $5,
                     privacy_erasure_request_id = $6,
                     auth_epoch = auth_epoch + 1
                 WHERE universe_id = $1 AND id = $2
                   AND privacy_erased_at IS NULL",
                &[
                    &job.universe_id,
                    &job.user_id,
                    &pseudonym,
                    &pseudonymous_email,
                    &subject_hmac.as_slice(),
                    &job.request_id,
                ],
            )
            .await
            .map_err(database_error)?;
        if user_updated != 1 {
            return Err(PrivacyError::Conflict(
                "privacy subject changed during erasure",
            ));
        }

        let contact_rows = transaction
            .execute(
                "DELETE FROM communication_verified_contacts
                 WHERE universe_id = $1 AND user_id = $2",
                &[&job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "DELETE FROM communication_contact_versions
                 WHERE universe_id = $1 AND user_id = $2",
                &[&job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?;
        let communication_jobs = transaction
            .query(
                "UPDATE communication_outbox
                 SET state = CASE
                        WHEN state IN ('pending', 'leased', 'retry') THEN 'suppressed'
                        ELSE state END,
                     lease_owner = NULL,
                     lease_until = NULL,
                     sent_at = CASE
                        WHEN state IN ('pending', 'leased', 'retry') THEN NULL
                        ELSE sent_at END,
                     terminal_at = CASE
                        WHEN state IN ('pending', 'leased', 'retry')
                        THEN COALESCE(terminal_at, now()) ELSE terminal_at END,
                     provider_message_hmac = NULL,
                     destination_hmac = NULL,
                     destination_masked = NULL,
                     last_reason_code = CASE
                        WHEN state IN ('pending', 'leased', 'retry', 'suppressed')
                        THEN 'privacy_erasure' ELSE last_reason_code END,
                     updated_at = now()
                 WHERE universe_id = $1 AND user_id = $2
                 RETURNING id, universe_id, channel, category, state, attempts",
                &[&job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?;
        for row in &communication_jobs {
            transaction
                .execute(
                    "INSERT INTO communication_outbox_events (
                        outbox_id, universe_id, channel, category, event_type,
                        state, reason_code, attempt, actor_subject_hmac
                     ) VALUES ($1, $2, $3, $4, 'contact_evidence_redacted',
                        $5, 'privacy_erasure', $6, $7)",
                    &[
                        &row.get::<_, i64>("id"),
                        &row.get::<_, i64>("universe_id"),
                        &row.get::<_, String>("channel"),
                        &row.get::<_, String>("category"),
                        &row.get::<_, String>("state"),
                        &row.get::<_, i32>("attempts"),
                        &actor_hmac.as_slice(),
                    ],
                )
                .await
                .map_err(database_error)?;
        }
        let contact_evidence_redacted =
            contact_rows.saturating_add(communication_jobs.len() as u64);

        transaction
            .execute(
                "INSERT INTO privacy_erasure_executions (
                    request_id, universe_id, user_id, subject_hmac,
                    credentials_deleted, sessions_deleted, personal_content_deleted,
                    contact_evidence_redacted
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                &[
                    &job.request_id,
                    &job.universe_id,
                    &job.user_id,
                    &subject_hmac.as_slice(),
                    &(credentials_deleted as i64),
                    &(sessions_deleted as i64),
                    &(personal_content_deleted as i64),
                    &(contact_evidence_redacted as i64),
                ],
            )
            .await
            .map_err(database_error)?;
        let completed = transaction
            .query_opt(
                "UPDATE gdpr_requests
                 SET status = 'completed', erasure_executed_at = now(),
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
            "erasure_completed",
            "worker",
            None,
            "erasure_completed",
            &[],
            Some(&subject_hmac),
        )
        .await?;
        insert_privacy_request_execution_event(
            &transaction,
            &job,
            "erasure_completed",
            version,
            "erasure_completed",
        )
        .await?;
        mark_job_delivered(&transaction, job_id, worker_id).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(PrivacyErasureResult {
            already_completed: false,
            credentials_deleted,
            sessions_deleted,
            personal_content_deleted,
            contact_evidence_redacted,
        })
    }
}

/// A hold on any request of the account stops its erasure. The caller holds the
/// account row lock that a new hold also needs, so the answer stays true until
/// the erasure commits.
async fn refuse_while_account_is_held(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
) -> Result<(), PrivacyError> {
    let held: bool = transaction
        .query_one(
            "SELECT privacy_subject_has_active_legal_hold($1, $2)",
            &[&universe_id, &user_id],
        )
        .await
        .map_err(database_error)?
        .get(0);
    if held {
        return Err(PrivacyError::LegalHold);
    }
    Ok(())
}

async fn erasure_execution_result(
    transaction: &Transaction<'_>,
    request_id: i32,
) -> Result<PrivacyErasureResult, PrivacyError> {
    let row = transaction
        .query_opt(
            "SELECT credentials_deleted, sessions_deleted,
                personal_content_deleted, contact_evidence_redacted
             FROM privacy_erasure_executions WHERE request_id = $1",
            &[&request_id],
        )
        .await
        .map_err(database_error)?
        .ok_or(PrivacyError::Conflict(
            "erased subject has no execution evidence",
        ))?;
    Ok(PrivacyErasureResult {
        already_completed: false,
        credentials_deleted: row.get::<_, i64>("credentials_deleted") as u64,
        sessions_deleted: row.get::<_, i64>("sessions_deleted") as u64,
        personal_content_deleted: row.get::<_, i64>("personal_content_deleted") as u64,
        contact_evidence_redacted: row.get::<_, i64>("contact_evidence_redacted") as u64,
    })
}

async fn delete_subject_rows_if_present(
    transaction: &Transaction<'_>,
    table: &str,
    user_column: &str,
    universe_id: i64,
    user_id: i32,
) -> Result<u64, PrivacyError> {
    if !valid_sql_identifier(table) || !valid_sql_identifier(user_column) {
        return Err(PrivacyError::InvalidInput(
            "privacy erasure inventory is invalid",
        ));
    }
    let shape = transaction
        .query_one(
            "SELECT
                EXISTS (
                    SELECT 1 FROM information_schema.columns
                    WHERE table_schema = 'public' AND table_name = $1
                      AND column_name = $2
                ) AS has_user,
                EXISTS (
                    SELECT 1 FROM information_schema.columns
                    WHERE table_schema = 'public' AND table_name = $1
                      AND column_name = 'universe_id'
                ) AS has_universe",
            &[&table, &user_column],
        )
        .await
        .map_err(database_error)?;
    if !shape.get::<_, bool>("has_user") {
        return Ok(0);
    }
    let statement = if shape.get::<_, bool>("has_universe") {
        format!("DELETE FROM \"{table}\" WHERE \"{user_column}\" = $1 AND universe_id = $2")
    } else {
        format!("DELETE FROM \"{table}\" WHERE \"{user_column}\" = $1")
    };
    if shape.get::<_, bool>("has_universe") {
        transaction
            .execute(&statement, &[&user_id, &universe_id])
            .await
            .map_err(database_error)
    } else {
        transaction
            .execute(&statement, &[&user_id])
            .await
            .map_err(database_error)
    }
}

async fn redact_subject_metadata(
    transaction: &Transaction<'_>,
    _universe_id: i64,
    user_id: i32,
    pseudonym: &str,
) -> Result<u64, PrivacyError> {
    let mut changed = 0u64;
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE analytics_events
                 SET user_id = NULL, ip_address = NULL, user_agent = NULL,
                     event_properties = '{}'::jsonb
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?,
    );
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE security_audit_logs
                 SET user_id = NULL, ip_address = NULL, user_agent = NULL,
                     metadata = NULL, event_description = 'privacy_erased_subject_event'
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?,
    );
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE shop_security_logs
                 SET user_id = NULL, ip_address = NULL, user_agent = NULL,
                     metadata = NULL
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?,
    );
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE shop_purchases_enhanced
                 SET ip_address = NULL, user_agent = NULL, device_type = NULL,
                     referrer = NULL
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?,
    );
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE shop_gifts
                 SET recipient_email = NULL, personal_message = NULL, gift_code = NULL
                 WHERE sender_user_id = $1 OR recipient_user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?,
    );
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE player_leaderboard_snapshots
                 SET username = $2 WHERE user_id = $1",
                &[&user_id, &pseudonym],
            )
            .await
            .map_err(database_error)?,
    );
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE planets SET name = 'Erased planet ' || id::TEXT
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?,
    );
    changed = changed.saturating_add(
        transaction
            .execute(
                "UPDATE moons SET name = 'Erased moon ' || id::TEXT
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?,
    );
    Ok(changed)
}

fn valid_sql_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}
