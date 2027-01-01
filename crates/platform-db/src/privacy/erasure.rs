//! Erasure authorization and execution.

use std::time::SystemTime;

use tokio_postgres::Transaction;
use zeroize::{Zeroize, Zeroizing};

use super::inventory::{Category, Keep, DATA_INVENTORY};
use super::jobs::{
    cancel_active_jobs, insert_privacy_execution_event, insert_privacy_request_execution_event,
    lock_request_and_job, mark_job_delivered, revoke_sessions, set_actor,
    set_communication_contact_actor, validate_job_lease, validate_job_lease_any_type,
    validate_request_for_job,
};
use super::types::{database_error, encode_hex, PrivacyErasureResult, PrivacyError};
use crate::rbac::staff_account_error;
use crate::{release_departed_member, CommunicationEvidenceKey, Database};

impl Database {
    pub async fn complete_erasure_authorization_job(
        &self,
        job_id: i64,
        worker_id: &str,
    ) -> Result<bool, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, "erasure_access_invalidated").await?;
        lock_account_of_job(&transaction, job_id).await?;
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
            .map_err(account_error)?;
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
        lock_account_of_job(&transaction, job_id).await?;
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
                "SELECT privacy_erased_at IS NOT NULL AS erased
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

        // A primary's approved erasure covers its linked characters on this shard.
        // Lock and check each legal hold before committing any changes. Each
        // character needs a separate tenant-scoped execution for backup replay.
        let children = transaction
            .query(
                "SELECT id, universe_id FROM users WHERE season_owner_id=$1
             AND privacy_erased_at IS NULL ORDER BY id",
                &[&job.user_id],
            )
            .await
            .map_err(database_error)?;
        for child in children {
            let child_id: i32 = child.get("id");
            let world: i64 = child.get("universe_id");
            lock_requests_and_alliance_of(&transaction, child_id).await?;
            transaction
                .query_one(
                    "SELECT id FROM users WHERE id=$1 AND season_owner_id=$2 AND universe_id=$3
                 AND privacy_erased_at IS NULL FOR UPDATE",
                    &[&child_id, &job.user_id, &world],
                )
                .await
                .map_err(database_error)?;
            refuse_while_account_is_held(&transaction, world, child_id).await?;
            let child_request: i32 = transaction.query_one(
                "INSERT INTO gdpr_requests
                    (universe_id,user_id,request_type,status,idempotency_key,request_source,
                     requested_at,completed_at,cooling_off_until,approved_at,erasure_executed_at,retention_until)
                 SELECT $1,$2,'erasure','completed','season-owner-' || r.id::text,'season_owner',
                        r.requested_at,now(),r.cooling_off_until,r.approved_at,now(),r.retention_until
                 FROM gdpr_requests r JOIN users c ON c.season_owner_id=r.user_id
                 WHERE r.id=$3 AND r.user_id=$4 AND r.universe_id=$5 AND c.id=$2 AND c.universe_id=$1
                   AND r.request_type='erasure' AND r.status='processing' AND NOT r.legal_hold_active
                 RETURNING id",
                &[&world,&child_id,&job.request_id,&job.user_id,&job.universe_id],
            ).await.map_err(database_error)?.get(0);
            erase_account(
                &transaction,
                world,
                child_id,
                child_request,
                None,
                evidence_key,
            )
            .await?;
        }
        let erased = erase_account(
            &transaction,
            job.universe_id,
            job.user_id,
            job.request_id,
            None,
            evidence_key,
        )
        .await?;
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
            Some(&erased.subject_hmac),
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
        Ok(erased.result)
    }

    /// Repeats an erasure that a restored backup has undone (PRV-011).
    ///
    /// Run it as the owner of the tables, for every entry of the list of erased
    /// accounts, before a service or a player can use the restored database. It
    /// needs no job, no approvals and no waiting time, because all of that
    /// happened before the backup was restored, and a legal hold from before
    /// the erasure does not stop it. It can be called again at any time.
    pub async fn repeat_erasure(
        &self,
        account: &ErasedAccount,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<RepeatedErasure, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let owner: bool = transaction
            .query_one(
                "SELECT pg_has_role(current_user, relowner, 'USAGE')
                 FROM pg_class WHERE oid = 'gdpr_requests'::REGCLASS",
                &[],
            )
            .await
            .map_err(database_error)?
            .get(0);
        if !owner {
            return Err(PrivacyError::Forbidden);
        }
        set_actor(&transaction, "system", None, "erasure_repeated").await?;
        lock_requests_and_alliance_of(&transaction, account.user_id).await?;
        // The universe may have been merged since, or not yet. A later person
        // who got the same number after the backup keeps the account.
        let Some(found) = transaction
            .query_opt(
                "SELECT universe_id, privacy_erased_at IS NOT NULL AS erased
                 FROM users
                 WHERE id = $1 AND created_at <= $2::TIMESTAMPTZ FOR UPDATE",
                &[&account.user_id, &account.erased_at],
            )
            .await
            .map_err(database_error)?
        else {
            return Ok(RepeatedErasure::UnknownAccount);
        };
        if found.get::<_, bool>("erased") {
            return Ok(RepeatedErasure::AlreadyErased);
        }
        let universe_id: i64 = found.get("universe_id");
        let request_id: i32 = transaction
            .query_one(
                "SELECT privacy_adopt_erasure($1, $2, $3, $4)",
                &[
                    &account.request_id,
                    &universe_id,
                    &account.user_id,
                    &account.erased_at,
                ],
            )
            .await
            .map_err(database_error)?
            .get(0);
        erase_account(
            &transaction,
            universe_id,
            account.user_id,
            request_id,
            Some(account.erased_at),
            evidence_key,
        )
        .await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(RepeatedErasure::Erased)
    }

    /// Erased accounts that a restore of a backup from after `since` can bring
    /// back. Keep this list outside the database for as long as the backups.
    pub async fn erased_accounts(
        &self,
        since: SystemTime,
    ) -> Result<Vec<ErasedAccount>, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let rows = client
            .query(
                "SELECT universe_id, user_id, request_id, completed_at
                 FROM privacy_erasure_executions WHERE completed_at >= $1
                 ORDER BY completed_at, request_id",
                &[&since],
            )
            .await
            .map_err(database_error)?;
        Ok(rows
            .iter()
            .map(|row| ErasedAccount {
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                request_id: row.get("request_id"),
                erased_at: row.get("completed_at"),
            })
            .collect())
    }
}

/// One entry of the list of erased accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErasedAccount {
    pub universe_id: i64,
    pub user_id: i32,
    pub request_id: i32,
    pub erased_at: SystemTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatedErasure {
    Erased,
    AlreadyErased,
    /// The backup is from before the account, or its number now belongs to
    /// someone who came later.
    UnknownAccount,
}

fn account_error(error: tokio_postgres::Error) -> PrivacyError {
    let cause = database_error(&error);
    match staff_account_error(error) {
        PrivacyError::Database(_) => cause,
        refusal => refusal,
    }
}

struct ErasedSubject {
    subject_hmac: [u8; 32],
    result: PrivacyErasureResult,
}

/// Empties an account and everything the inventory lists, in the caller's
/// transaction: either all of it happens, or nothing. The caller has locked the
/// alliance and the account, and has checked that the erasure is allowed.
async fn erase_account(
    transaction: &crate::cached::Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    request_id: i32,
    // When it happened first, if this repeats it.
    happened_at: Option<SystemTime>,
    evidence_key: &CommunicationEvidenceKey,
) -> Result<ErasedSubject, PrivacyError> {
    refuse_unlisted_tables(transaction).await?;
    let subject = transaction
        .query_one(
            "SELECT username, email, phone_number FROM users WHERE universe_id = $1 AND id = $2",
            &[&universe_id, &user_id],
        )
        .await
        .map_err(database_error)?;
    let username = Zeroizing::new(subject.get::<_, String>("username"));
    let mut subject_material = Zeroizing::new(format!(
        "{universe_id}\0{user_id}\0{}\0{}\0{}",
        username.as_str(),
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
    set_communication_contact_actor(transaction, &actor_hmac, "privacy_erasure").await?;

    end_other_requests(transaction, universe_id, user_id, request_id).await?;
    // The table that records direct changes of staff roles would copy the rows
    // with their texts. One entry without them takes its place.
    transaction
        .execute(
            "INSERT INTO staff_audit_log (source, action, target_type, target_id, universe_id,
                                          after_state, result)
             SELECT 'rule', 'privacy.roles_removed', 'player', $1::INTEGER::TEXT, $2,
                    jsonb_build_object('roles', COUNT(*), 'requestId', $3::INTEGER), 'done'
             FROM staff_role_grants WHERE user_id = $1 HAVING COUNT(*) > 0",
            &[&user_id, &universe_id, &request_id],
        )
        .await
        .map_err(database_error)?;
    transaction
        .query_one(
            "SELECT set_config('app.staff_audited', 'yes', TRUE),
                    set_config('app.privacy_erasing', $1::INTEGER::TEXT, TRUE)",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;

    let mut result = PrivacyErasureResult::default();
    result.personal_content_deleted += transaction
        .query_one("SELECT analytics_forget_person($1)", &[&user_id])
        .await
        .map_err(database_error)?
        .get::<_, i64>(0) as u64;
    // Before the account itself, because some conditions compare with its name.
    for table in DATA_INVENTORY {
        for statement in table.erase_sql() {
            let changed = transaction
                .execute(&statement, &[&user_id])
                .await
                .map_err(|error| {
                    tracing::error!(table = table.name, "an erasure could not change a table");
                    database_error(error)
                })?;
            match (table.name, table.keep) {
                ("auth_sessions" | "user_sessions", _) => result.sessions_deleted += changed,
                (
                    _,
                    Keep::Months {
                        category: Category::Security,
                        ..
                    },
                )
                | (
                    "auth_second_factors"
                    | "auth_external_identities"
                    | "two_factor_auth"
                    | "auth_passkeys"
                    | "auth_passkey_challenges",
                    _,
                ) => {
                    result.credentials_deleted += changed;
                }
                _ => result.personal_content_deleted += changed,
            }
        }
    }

    let pseudonym = format!("erased-{request_id}-{}", encode_hex(&subject_hmac[..8]));
    let emptied = transaction
        .execute(
            "UPDATE users
             SET username = $3::TEXT, honor_points = 0, commander_class = NULL, bio = '', profile_flag = NULL,
                 profile_views = 0, profile_view_visibility = 'off', show_relationships = FALSE,
                 helpbot_requests = ARRAY[]::BIGINT[], universe_feed_seen = ARRAY[]::TEXT[],
                 email = $3::TEXT || '@privacy.invalid',
                 password_hash = '!privacy-erased!',
                 phone_number = NULL,
                 email_verified = FALSE, email_verified_at = NULL,
                 phone_verified = FALSE, phone_verified_at = NULL,
                 last_login = NULL, last_login_at = NULL,
                 last_ip = NULL, last_login_ip = NULL,
                 lobby_universe_id = NULL, preferred_currency = NULL, country_code = NULL, referral_source = NULL, language = NULL,
                 admin_notes = NULL, admin_flags = NULL,
                 risk_score = NULL, lifetime_value = NULL,
                 alliance_id = NULL,
                 is_banned = TRUE, ban_reason = NULL,
                 is_locked = TRUE, locked_at = CURRENT_TIMESTAMP,
                 locked_reason = 'privacy_erasure',
                 account_status = 'deleted',
                 deleted_at = CURRENT_TIMESTAMP, deletion_reason = 'privacy_erasure',
                 privacy_restriction_active = TRUE,
                 privacy_restricted_at = COALESCE(privacy_restricted_at, now()),
                 privacy_erasure_pending = FALSE,
                 privacy_erased_at = COALESCE($6, now()),
                 privacy_subject_hmac = $4,
                 privacy_erasure_request_id = $5,
                 auth_epoch = auth_epoch + 1
             WHERE universe_id = $1 AND id = $2 AND privacy_erased_at IS NULL",
            &[
                &universe_id,
                &user_id,
                &pseudonym,
                &subject_hmac.as_slice(),
                &request_id,
                &happened_at,
            ],
        )
        .await
        .map_err(account_error)?;
    if emptied != 1 {
        return Err(PrivacyError::Conflict(
            "privacy subject changed during erasure",
        ));
    }
    release_departed_member(transaction, user_id)
        .await
        .map_err(|error| PrivacyError::Database(error.to_string()))?;
    result.contact_evidence_redacted =
        forget_contacts(transaction, universe_id, user_id, &actor_hmac).await?;

    transaction
        .execute(
            "INSERT INTO privacy_erasure_executions (
                request_id, universe_id, user_id, subject_hmac,
                credentials_deleted, sessions_deleted, personal_content_deleted,
                contact_evidence_redacted, completed_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, COALESCE($9, now()))",
            &[
                &request_id,
                &universe_id,
                &user_id,
                &subject_hmac.as_slice(),
                &(result.credentials_deleted as i64),
                &(result.sessions_deleted as i64),
                &(result.personal_content_deleted as i64),
                &(result.contact_evidence_redacted as i64),
                &happened_at,
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(ErasedSubject {
        subject_hmac,
        result,
    })
}

/// A table that nobody has decided about could keep what should go, so nothing
/// is exported or erased until it is listed (PRV-017).
pub(super) async fn refuse_unlisted_tables(client: &Transaction<'_>) -> Result<(), PrivacyError> {
    let known: Vec<&str> = DATA_INVENTORY.iter().map(|table| table.name).collect();
    let unlisted: Vec<String> = client
        .query(
            "SELECT relname::TEXT FROM pg_class
             WHERE relnamespace = 'public'::REGNAMESPACE AND relkind IN ('r', 'p', 'm')
               AND NOT relispartition AND relname <> ALL ($1::TEXT[]) ORDER BY 1",
            &[&known],
        )
        .await
        .map_err(database_error)?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if unlisted.is_empty() {
        return Ok(());
    }
    tracing::error!(tables = ?unlisted, "tables are missing in the privacy inventory");
    Err(PrivacyError::Conflict(
        "the privacy inventory is incomplete",
    ))
}

/// Requests before the account, as holds and cancellations do. All requests of
/// the account, because an erasure ends the others as well.
async fn lock_account_of_job(
    transaction: &Transaction<'_>,
    job_id: i64,
) -> Result<(), PrivacyError> {
    let user_id: i32 = transaction
        .query_opt(
            "SELECT user_id FROM privacy_outbox WHERE id = $1",
            &[&job_id],
        )
        .await
        .map_err(database_error)?
        .ok_or(PrivacyError::NotFound)?
        .get(0);
    lock_requests_and_alliance_of(transaction, user_id).await
}

/// Everyone who changes an alliance locks it before accounts.
async fn lock_requests_and_alliance_of(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), PrivacyError> {
    transaction
        .query(
            "SELECT id FROM gdpr_requests WHERE user_id = $1 ORDER BY id FOR UPDATE",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    transaction
        .query(
            "SELECT id FROM alliances
             WHERE id = (SELECT alliance_id FROM alliance_members WHERE user_id = $1)
             FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

/// Without the account there is nothing left to export or correct. An export
/// that a worker is preparing right now loses its job, so that it cannot store
/// what it has read before.
async fn end_other_requests(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    request_id: i32,
) -> Result<(), PrivacyError> {
    let open = transaction
        .query(
            "SELECT id, status FROM gdpr_requests
             WHERE user_id = $1 AND id <> $2 AND NOT legal_hold_active
               AND status NOT IN ('completed', 'cancelled', 'rejected')",
            &[&user_id, &request_id],
        )
        .await
        .map_err(database_error)?;
    for request in &open {
        let id: i32 = request.get("id");
        // There is no direct way from "processing" to "cancelled".
        if request.get::<_, &str>("status") == "processing" {
            transaction
                .execute(
                    "UPDATE gdpr_requests SET status = 'queued' WHERE id = $1",
                    &[&id],
                )
                .await
                .map_err(database_error)?;
        }
        transaction
            .execute(
                "UPDATE gdpr_requests
                 SET status = 'cancelled', cancelled_at = now(), cancelled_by_user_id = user_id,
                     cancellation_reason_code = 'account_erased'
                 WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(database_error)?;
        cancel_active_jobs(transaction, id, universe_id, user_id, "account_erased").await?;
    }
    Ok(())
}

/// Deletes the confirmed addresses and ends what waits to be sent.
async fn forget_contacts(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    actor_hmac: &[u8; 32],
) -> Result<u64, PrivacyError> {
    let contacts = transaction
        .execute(
            "DELETE FROM communication_verified_contacts WHERE universe_id = $1 AND user_id = $2",
            &[&universe_id, &user_id],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "DELETE FROM communication_contact_versions WHERE universe_id = $1 AND user_id = $2",
            &[&universe_id, &user_id],
        )
        .await
        .map_err(database_error)?;
    let jobs = transaction
        .execute(
            "WITH ended AS (
                UPDATE communication_outbox
                SET state = CASE WHEN state IN ('pending', 'leased', 'retry')
                                 THEN 'suppressed' ELSE state END,
                    lease_owner = NULL, lease_until = NULL,
                    terminal_at = COALESCE(terminal_at, now()),
                    provider_message_hmac = NULL, destination_hmac = NULL,
                    destination_masked = NULL,
                    last_reason_code = CASE
                        WHEN state IN ('pending', 'leased', 'retry', 'suppressed')
                        THEN 'privacy_erasure' ELSE last_reason_code END,
                    updated_at = now()
                WHERE universe_id = $1 AND user_id = $2
                RETURNING id, universe_id, channel, category, state, attempts
             )
             INSERT INTO communication_outbox_events (
                outbox_id, universe_id, channel, category, event_type,
                state, reason_code, attempt, actor_subject_hmac)
             SELECT id, universe_id, channel, category, 'contact_evidence_redacted',
                    state, 'privacy_erasure', attempts, $3 FROM ended",
            &[&universe_id, &user_id, &actor_hmac.as_slice()],
        )
        .await
        .map_err(database_error)?;
    Ok(contacts + jobs)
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
