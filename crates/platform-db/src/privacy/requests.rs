//! Requests, consents and communication preferences of an account owner.

use super::jobs::{cancel_active_jobs, set_actor};
use super::types::{
    database_error, privacy_communication_category_is_essential, validate_reason_code,
    CommunicationPreferenceRow, CommunicationPreferenceUpdate, ConsentStatus, ConsentUpdate,
    PrivacyConsentRow, PrivacyError, PrivacyExportAvailability, PrivacyRequestCreateInput,
    PrivacyRequestDetail, PrivacyRequestEventRow, PrivacyRequestRow, PrivacyRequestStatus,
    PrivacyRequestSummary, PrivacyRequestType,
};
use crate::Database;

impl Database {
    pub async fn privacy_repository_ready(&self) -> Result<(), PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let ready = client
            .query_one(
                "SELECT
                    to_regclass('public.gdpr_requests') IS NOT NULL
                    AND to_regclass('public.privacy_request_events') IS NOT NULL
                    AND to_regclass('public.privacy_admin_decisions') IS NOT NULL
                    AND to_regclass('public.privacy_consents') IS NOT NULL
                    AND to_regclass('public.privacy_communication_preferences') IS NOT NULL
                    AND to_regclass('public.privacy_outbox') IS NOT NULL
                    AND to_regclass('public.privacy_export_artifacts') IS NOT NULL
                    AND to_regclass('public.privacy_correction_executions') IS NOT NULL
                    AND to_regclass('public.privacy_erasure_executions') IS NOT NULL
                    AND to_regclass('public.privacy_execution_events') IS NOT NULL
                    AND to_regclass('public.privacy_retention_runs') IS NOT NULL
                    AND to_regclass('public.privacy_restriction_events') IS NOT NULL
                    AND to_regclass('public.privacy_retention_settings') IS NOT NULL
                    AND to_regclass('public.idx_gdpr_requests_idempotency') IS NOT NULL
                    AND to_regclass('public.idx_privacy_outbox_claim') IS NOT NULL
                    AND EXISTS (
                        SELECT 1 FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'users'
                          AND column_name = 'auth_epoch' AND is_nullable = 'NO'
                    )
                    AND EXISTS (
                        SELECT 1 FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'users'
                          AND column_name = 'privacy_erased_at'
                    )
                    AND EXISTS (
                        SELECT 1 FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'gdpr_requests'
                          AND column_name = 'correction_applied_at'
                    )
                    AND EXISTS (
                        SELECT 1 FROM pg_trigger
                        WHERE tgrelid = 'privacy_request_events'::regclass
                          AND tgname = 'privacy_request_events_immutable'
                          AND tgenabled <> 'D'
                    ) AS ready",
                &[],
            )
            .await
            .map_err(database_error)?
            .get::<_, bool>("ready");
        if ready {
            Ok(())
        } else {
            Err(PrivacyError::Database(
                "privacy schema is incomplete; run ordered database migrations".to_string(),
            ))
        }
    }

    pub async fn create_privacy_request(
        &self,
        input: PrivacyRequestCreateInput,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        validate_request_input(&input)?;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "user", Some(input.user_id), "request_created").await?;
        if matches!(
            input.request_type,
            PrivacyRequestType::Restriction | PrivacyRequestType::Erasure
        ) {
            crate::rbac::refuse_last_superadmin(&*transaction, input.user_id).await?;
        }

        let initial_status = match input.request_type {
            PrivacyRequestType::Export | PrivacyRequestType::Restriction => "queued",
            PrivacyRequestType::Correction => "in_review",
            PrivacyRequestType::Erasure => "cooling_off",
        };
        let cooling_seconds = input
            .erasure_cooling_off_seconds
            .unwrap_or(14 * 24 * 60 * 60);
        if !(0..=90 * 24 * 60 * 60).contains(&cooling_seconds) {
            return Err(PrivacyError::InvalidInput(
                "erasure cooling-off period must be between zero and 90 days",
            ));
        }

        let (ciphertext, key_id, nonce, payload_digest) = match &input.encrypted_payload {
            Some(payload) => (
                Some(payload.ciphertext.as_slice()),
                Some(payload.key_id.as_str()),
                Some(payload.nonce.as_slice()),
                Some(payload.plaintext_sha256.as_slice()),
            ),
            None => (None, None, None, None),
        };
        let ip_digest = input
            .requester_ip_digest
            .as_ref()
            .map(|digest| digest.as_slice());

        // Serialize request creation per tenant subject. The exact
        // idempotency replay is resolved before the active-request bound so a
        // retried network request always receives its original durable row.
        let already_restricted: bool = transaction
            .query_opt(
                "SELECT privacy_restriction_active FROM users
                 WHERE universe_id = $1 AND id = $2
                 FOR UPDATE",
                &[&input.universe_id, &input.user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?
            .get("privacy_restriction_active");
        if let Some(row) = transaction
            .query_opt(
                "SELECT id, universe_id, user_id, request_type, status,
                    idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                    legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                    version, payload_sha256
                 FROM gdpr_requests
                 WHERE universe_id = $1 AND user_id = $2 AND idempotency_key = $3",
                &[
                    &input.universe_id,
                    &input.user_id,
                    &input.idempotency_key.trim(),
                ],
            )
            .await
            .map_err(database_error)?
        {
            let existing_type: String = row.get("request_type");
            let existing_digest: Option<Vec<u8>> = row.get("payload_sha256");
            let expected_digest = input
                .encrypted_payload
                .as_ref()
                .map(|payload| payload.plaintext_sha256.to_vec());
            if existing_type != input.request_type.as_str() || existing_digest != expected_digest {
                return Err(PrivacyError::Conflict(
                    "idempotency key was already used for different request content",
                ));
            }
            let request = map_request_row(&row)?;
            transaction.commit().await.map_err(database_error)?;
            return Ok(request);
        }
        let active_same_type = transaction
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM gdpr_requests
                    WHERE universe_id = $1 AND user_id = $2 AND request_type = $3
                      AND status NOT IN ('completed', 'cancelled', 'rejected')
                 ) AS active",
                &[
                    &input.universe_id,
                    &input.user_id,
                    &input.request_type.as_str(),
                ],
            )
            .await
            .map_err(database_error)?
            .get::<_, bool>("active");
        if active_same_type {
            return Err(PrivacyError::Conflict(
                "an active request of this type already exists",
            ));
        }

        if input.request_type == PrivacyRequestType::Restriction && already_restricted {
            return Err(PrivacyError::Conflict("a restriction is already active"));
        }
        // Keep the portal reachable until automatic renewal is off. A
        // scheduled cancellation is sufficient; do not wait for paid time to
        // expire, and never make an old, unconfirmed checkout a permanent hold.
        if input.request_type == PrivacyRequestType::Erasure
            && transaction
                .query_one(
                    "SELECT EXISTS(SELECT FROM funding_payments
             WHERE user_id=$1 AND kind<>'donation' AND NOT closed AND NOT cancelling
             AND ((subscription_id IS NULL AND expires_at>now())
               OR (subscription_id IS NOT NULL AND checked_at>now()-interval '35 days')))",
                    &[&input.user_id],
                )
                .await
                .map_err(database_error)?
                .get::<_, bool>(0)
        {
            return Err(PrivacyError::Conflict(
                "cancel recurring funding in the billing portal first",
            ));
        }

        let inserted = transaction
            .query_opt(
                "INSERT INTO gdpr_requests (
                    universe_id, user_id, request_type, status, idempotency_key,
                    request_source, requester_ip_digest, request_payload_ciphertext,
                    payload_key_id, payload_nonce, payload_sha256,
                    cooling_off_until
                 ) VALUES (
                    $1, $2, $3::TEXT, $4::TEXT, $5, $6, $7, $8, $9, $10, $11,
                    CASE WHEN $3::TEXT = 'erasure'
                        THEN now() + ($12::BIGINT * interval '1 second') ELSE NULL END
                 )
                 ON CONFLICT (universe_id, user_id, idempotency_key) DO NOTHING
                 RETURNING id, universe_id, user_id, request_type, status,
                    idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                    legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                    version",
                &[
                    &input.universe_id,
                    &input.user_id,
                    &input.request_type.as_str(),
                    &initial_status,
                    &input.idempotency_key.trim(),
                    &input.request_source.trim(),
                    &ip_digest,
                    &ciphertext,
                    &key_id,
                    &nonce,
                    &payload_digest,
                    &cooling_seconds,
                ],
            )
            .await
            .map_err(database_error)?;

        let request = if let Some(row) = inserted {
            map_request_row(&row)?
        } else {
            let row = transaction
                .query_opt(
                    "SELECT id, universe_id, user_id, request_type, status,
                        idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                        EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                        EXTRACT(EPOCH FROM completed_at)::BIGINT,
                        EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                        legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                        version, payload_sha256
                     FROM gdpr_requests
                     WHERE universe_id = $1 AND user_id = $2 AND idempotency_key = $3",
                    &[
                        &input.universe_id,
                        &input.user_id,
                        &input.idempotency_key.trim(),
                    ],
                )
                .await
                .map_err(database_error)?
                .ok_or(PrivacyError::Conflict("idempotency race"))?;
            let existing_type: String = row.get("request_type");
            let existing_digest: Option<Vec<u8>> = row.get("payload_sha256");
            let expected_digest = input
                .encrypted_payload
                .as_ref()
                .map(|payload| payload.plaintext_sha256.to_vec());
            if existing_type != input.request_type.as_str() || existing_digest != expected_digest {
                return Err(PrivacyError::Conflict(
                    "idempotency key was already used for different request content",
                ));
            }
            map_request_row(&row)?
        };

        if let Some(event_type) = initial_outbox_event(input.request_type) {
            let dedupe_key = format!("privacy-request:{}:{event_type}", request.id);
            transaction
                .execute(
                    "INSERT INTO privacy_outbox (
                        request_id, universe_id, user_id, event_type, dedupe_key
                     ) VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (dedupe_key) DO NOTHING",
                    &[
                        &request.id,
                        &request.universe_id,
                        &request.user_id,
                        &event_type,
                        &dedupe_key,
                    ],
                )
                .await
                .map_err(database_error)?;
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(request)
    }

    pub async fn privacy_request_for_owner(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
    ) -> Result<Option<PrivacyRequestRow>, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_opt(
                "SELECT id, universe_id, user_id, request_type, status,
                    idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                    legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                    version
                 FROM gdpr_requests
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3",
                &[&request_id, &universe_id, &user_id],
            )
            .await
            .map_err(database_error)?;
        row.map(|row| map_request_row(&row)).transpose()
    }

    pub async fn list_privacy_requests_for_owner(
        &self,
        universe_id: i64,
        user_id: i32,
        limit: i64,
    ) -> Result<Vec<PrivacyRequestSummary>, PrivacyError> {
        validate_owner(universe_id, user_id)?;
        if !(1..=100).contains(&limit) {
            return Err(PrivacyError::InvalidInput(
                "privacy request list limit is invalid",
            ));
        }
        let client = self.pool.get().await.map_err(database_error)?;
        let rows = client
            .query(
                "SELECT requests.id, requests.universe_id, requests.user_id,
                    requests.request_type, requests.status, requests.idempotency_key,
                    EXTRACT(EPOCH FROM requests.requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM requests.cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM requests.completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM requests.cancelled_at)::BIGINT,
                    requests.legal_hold_active,
                    EXTRACT(EPOCH FROM requests.retention_until)::BIGINT,
                    requests.version,
                    artifacts.id IS NOT NULL AS export_prepared,
                    artifacts.ciphertext IS NOT NULL
                        AND artifacts.purged_at IS NULL
                        AND artifacts.expires_at > now() AS export_ready,
                    artifacts.expires_at <= now() OR artifacts.purged_at IS NOT NULL
                        AS export_expired,
                    EXTRACT(EPOCH FROM artifacts.expires_at)::BIGINT AS export_expires_at,
                    artifacts.plaintext_size AS export_plaintext_size
                 FROM gdpr_requests AS requests
                 LEFT JOIN privacy_export_artifacts AS artifacts
                   ON artifacts.request_id = requests.id
                  AND artifacts.universe_id = requests.universe_id
                  AND artifacts.user_id = requests.user_id
                 WHERE requests.universe_id = $1 AND requests.user_id = $2
                 ORDER BY requests.requested_at DESC, requests.id DESC
                 LIMIT $3",
                &[&universe_id, &user_id, &limit],
            )
            .await
            .map_err(database_error)?;
        rows.iter().map(map_request_summary).collect()
    }

    pub async fn privacy_request_detail_for_owner(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
    ) -> Result<Option<PrivacyRequestDetail>, PrivacyError> {
        validate_owner(universe_id, user_id)?;
        if request_id <= 0 {
            return Err(PrivacyError::InvalidInput("privacy request id is invalid"));
        }
        let client = self.pool.get().await.map_err(database_error)?;
        let Some(row) = client
            .query_opt(
                "SELECT requests.id, requests.universe_id, requests.user_id,
                    requests.request_type, requests.status, requests.idempotency_key,
                    EXTRACT(EPOCH FROM requests.requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM requests.cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM requests.completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM requests.cancelled_at)::BIGINT,
                    requests.legal_hold_active,
                    EXTRACT(EPOCH FROM requests.retention_until)::BIGINT,
                    requests.version,
                    artifacts.id IS NOT NULL AS export_prepared,
                    artifacts.ciphertext IS NOT NULL
                        AND artifacts.purged_at IS NULL
                        AND artifacts.expires_at > now() AS export_ready,
                    artifacts.expires_at <= now() OR artifacts.purged_at IS NOT NULL
                        AS export_expired,
                    EXTRACT(EPOCH FROM artifacts.expires_at)::BIGINT AS export_expires_at,
                    artifacts.plaintext_size AS export_plaintext_size
                 FROM gdpr_requests AS requests
                 LEFT JOIN privacy_export_artifacts AS artifacts
                   ON artifacts.request_id = requests.id
                  AND artifacts.universe_id = requests.universe_id
                  AND artifacts.user_id = requests.user_id
                 WHERE requests.id = $1
                   AND requests.universe_id = $2
                   AND requests.user_id = $3",
                &[&request_id, &universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
        else {
            return Ok(None);
        };
        let summary = map_request_summary(&row)?;
        let timeline = client
            .query(
                "SELECT id, event_type, from_status, to_status, actor_type,
                    reason_code, request_version,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix
                 FROM privacy_request_events
                 WHERE request_id = $1 AND universe_id = $2 AND user_id = $3
                 ORDER BY id",
                &[&request_id, &universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .iter()
            .map(map_request_event)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(PrivacyRequestDetail {
            request: summary.request,
            timeline,
            export: summary.export,
        }))
    }

    pub async fn list_privacy_consents_for_owner(
        &self,
        universe_id: i64,
        user_id: i32,
    ) -> Result<Vec<PrivacyConsentRow>, PrivacyError> {
        validate_owner(universe_id, user_id)?;
        let client = self.pool.get().await.map_err(database_error)?;
        let rows = client
            .query(
                "SELECT purpose, channel, status, lawful_basis, policy_version,
                    EXTRACT(EPOCH FROM collected_at)::BIGINT AS collected_at_unix,
                    EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at_unix,
                    version
                 FROM privacy_consents
                 WHERE universe_id = $1 AND user_id = $2
                 ORDER BY purpose, channel",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?;
        rows.iter().map(map_consent_row).collect()
    }

    pub async fn communication_preferences_for_owner(
        &self,
        universe_id: i64,
        user_id: i32,
    ) -> Result<Vec<CommunicationPreferenceRow>, PrivacyError> {
        validate_owner(universe_id, user_id)?;
        let client = self.pool.get().await.map_err(database_error)?;
        let rows = client
            .query(
                "WITH matrix(channel, category) AS (
                    VALUES
                        ('email', 'marketing'),
                        ('email', 'product_updates'),
                        ('email', 'gameplay_digest'),
                        ('email', 'security'),
                        ('email', 'transactional'),
                        ('in_app', 'marketing'),
                        ('in_app', 'product_updates'),
                        ('in_app', 'gameplay_digest'),
                        ('in_app', 'security'),
                        ('in_app', 'transactional'),
                        ('push', 'marketing'),
                        ('push', 'product_updates'),
                        ('push', 'gameplay_digest'),
                        ('push', 'security'),
                        ('push', 'transactional'),
                        ('sms', 'marketing'),
                        ('sms', 'product_updates'),
                        ('sms', 'gameplay_digest'),
                        ('sms', 'security'),
                        ('sms', 'transactional')
                 ), state AS (
                    SELECT matrix.channel, matrix.category,
                        preferences.enabled AS configured_enabled,
                        preferences.version,
                        EXTRACT(EPOCH FROM preferences.updated_at)::BIGINT AS updated_at_unix,
                        matrix.category IN ('security', 'transactional') AS essential,
                        users.privacy_restriction_active OR users.privacy_erasure_pending
                            AS restricted,
                        COALESCE(
                            (
                                SELECT consents.status = 'granted'
                                   AND consents.lawful_basis = 'consent'
                                   AND (consents.expires_at IS NULL OR consents.expires_at > now())
                                FROM privacy_consents AS consents
                                WHERE consents.universe_id = users.universe_id
                                  AND consents.user_id = users.id
                                  AND consents.purpose = 'marketing'
                                  AND consents.channel = matrix.channel
                            ),
                            (
                                SELECT consents.status = 'granted'
                                   AND consents.lawful_basis = 'consent'
                                   AND (consents.expires_at IS NULL OR consents.expires_at > now())
                                FROM privacy_consents AS consents
                                WHERE consents.universe_id = users.universe_id
                                  AND consents.user_id = users.id
                                  AND consents.purpose = 'marketing'
                                  AND consents.channel = 'all'
                            ),
                            FALSE
                        ) AS marketing_consent_current
                    FROM users CROSS JOIN matrix
                    LEFT JOIN privacy_communication_preferences AS preferences
                      ON preferences.universe_id = users.universe_id
                     AND preferences.user_id = users.id
                     AND preferences.channel = matrix.channel
                     AND preferences.category = matrix.category
                    WHERE users.universe_id = $1 AND users.id = $2
                 )
                 SELECT channel, category,
                    CASE WHEN essential THEN TRUE
                         ELSE COALESCE(configured_enabled, FALSE) END AS enabled,
                    configured_enabled IS NOT NULL AS explicitly_configured,
                    CASE
                        WHEN essential THEN TRUE
                        WHEN NOT essential AND restricted THEN FALSE
                        WHEN NOT COALESCE(configured_enabled, FALSE) THEN FALSE
                        WHEN category = 'marketing' AND NOT marketing_consent_current THEN FALSE
                        ELSE TRUE
                    END AS effective_allowed,
                    essential,
                    marketing_consent_current,
                    NOT essential AND restricted AS suppressed_by_restriction,
                    updated_at_unix,
                    COALESCE(version, 0) AS version
                 FROM state
                 ORDER BY array_position(ARRAY['email', 'in_app', 'push', 'sms'], channel),
                    array_position(ARRAY['marketing', 'product_updates', 'gameplay_digest',
                                         'security', 'transactional'], category)",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?;
        if rows.is_empty() {
            return Err(PrivacyError::NotFound);
        }
        Ok(rows.iter().map(map_communication_row).collect())
    }

    pub async fn cancel_privacy_request(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        reason_code: &str,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        self.cancel_privacy_request_internal(universe_id, user_id, request_id, None, reason_code)
            .await
    }

    pub async fn cancel_privacy_request_if_version(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        expected_version: i64,
        reason_code: &str,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        if expected_version <= 0 {
            return Err(PrivacyError::InvalidInput(
                "privacy request version is invalid",
            ));
        }
        self.cancel_privacy_request_internal(
            universe_id,
            user_id,
            request_id,
            Some(expected_version),
            reason_code,
        )
        .await
    }

    async fn cancel_privacy_request_internal(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        expected_version: Option<i64>,
        reason_code: &str,
    ) -> Result<PrivacyRequestRow, PrivacyError> {
        validate_reason_code(reason_code)?;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "user", Some(user_id), reason_code).await?;
        let current = transaction
            .query_opt(
                "SELECT status, legal_hold_active, version
                 FROM gdpr_requests
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                 FOR UPDATE",
                &[&request_id, &universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        let status: String = current.get("status");
        if expected_version.is_some_and(|version| current.get::<_, i64>("version") != version) {
            return Err(PrivacyError::Conflict("privacy request version changed"));
        }
        if current.get::<_, bool>("legal_hold_active") {
            return Err(PrivacyError::LegalHold);
        }
        let irreversible_job_completed = transaction
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM privacy_outbox
                    WHERE request_id = $1 AND universe_id = $2 AND user_id = $3
                      AND status = 'delivered'
                 ) AS completed",
                &[&request_id, &universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .get::<_, bool>("completed");
        if irreversible_job_completed {
            return Err(PrivacyError::Conflict(
                "request side effects have already completed",
            ));
        }
        if !matches!(
            status.as_str(),
            "pending"
                | "cooling_off"
                | "in_review"
                | "approved"
                | "queued"
                | "processing"
                | "failed"
        ) {
            return Err(PrivacyError::Conflict("request can no longer be cancelled"));
        }
        // The canonical lifecycle permits processing -> queued and queued ->
        // cancelled, but not a direct processing -> cancelled edge. Both
        // transitions occur under this request lock and transaction, so a
        // claimed worker cannot observe or act on the intermediate state.
        if status == "processing" {
            transaction
                .execute(
                    "UPDATE gdpr_requests SET status = 'queued'
                     WHERE id = $1 AND universe_id = $2 AND user_id = $3
                       AND status = 'processing'",
                    &[&request_id, &universe_id, &user_id],
                )
                .await
                .map_err(database_error)?;
        }
        let row = transaction
            .query_one(
                "UPDATE gdpr_requests
                 SET status = 'cancelled', cancelled_at = now(),
                     cancelled_by_user_id = $3, cancellation_reason_code = $4
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                 RETURNING id, universe_id, user_id, request_type, status,
                    idempotency_key, EXTRACT(EPOCH FROM requested_at)::BIGINT,
                    EXTRACT(EPOCH FROM cooling_off_until)::BIGINT,
                    EXTRACT(EPOCH FROM completed_at)::BIGINT,
                    EXTRACT(EPOCH FROM cancelled_at)::BIGINT,
                    legal_hold_active, EXTRACT(EPOCH FROM retention_until)::BIGINT,
                    version",
                &[&request_id, &universe_id, &user_id, &reason_code],
            )
            .await
            .map_err(database_error)?;
        cancel_active_jobs(&transaction, request_id, universe_id, user_id, reason_code).await?;
        transaction.commit().await.map_err(database_error)?;
        map_request_row(&row)
    }

    pub async fn set_privacy_consent(&self, input: ConsentUpdate) -> Result<(), PrivacyError> {
        self.set_privacy_consent_internal(input, None).await
    }

    pub async fn set_privacy_consent_if_version(
        &self,
        input: ConsentUpdate,
        expected_version: i64,
    ) -> Result<(), PrivacyError> {
        if expected_version < 0 {
            return Err(PrivacyError::InvalidInput("consent version is invalid"));
        }
        self.set_privacy_consent_internal(input, Some(expected_version))
            .await
    }

    async fn set_privacy_consent_internal(
        &self,
        input: ConsentUpdate,
        expected_version: Option<i64>,
    ) -> Result<(), PrivacyError> {
        validate_consent(&input)?;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(
            &transaction,
            input.actor_type.as_str(),
            Some(input.changed_by_user_id),
            "consent_updated",
        )
        .await?;
        let proof = input.proof_digest.as_ref().map(|value| value.as_slice());
        let consent_values: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[
            &input.universe_id,
            &input.user_id,
            &input.purpose.trim(),
            &input.channel.as_str(),
            &input.status.as_str(),
            &input.lawful_basis.as_str(),
            &input.policy_version.trim(),
            &proof,
            &input.expires_at_unix,
        ];
        let changed = match expected_version {
            None => {
                transaction
                    .query_opt(
                        "INSERT INTO privacy_consents (
                        universe_id, user_id, purpose, channel, status, lawful_basis,
                        policy_version, proof_digest, collected_at, expires_at
                     ) VALUES (
                        $1, $2, $3, $4, $5, $6, $7, $8, now(),
                        CASE WHEN $9::BIGINT IS NULL THEN NULL
                             ELSE TIMESTAMPTZ 'epoch' + ($9::BIGINT * interval '1 second') END
                     )
                     ON CONFLICT (universe_id, user_id, purpose, channel) DO UPDATE
                     SET status = EXCLUDED.status,
                         lawful_basis = EXCLUDED.lawful_basis,
                         policy_version = EXCLUDED.policy_version,
                         proof_digest = EXCLUDED.proof_digest,
                         collected_at = EXCLUDED.collected_at,
                         expires_at = EXCLUDED.expires_at
                     RETURNING version",
                        consent_values,
                    )
                    .await
            }
            Some(0) => {
                transaction
                    .query_opt(
                        "INSERT INTO privacy_consents (
                        universe_id, user_id, purpose, channel, status, lawful_basis,
                        policy_version, proof_digest, collected_at, expires_at
                     ) VALUES (
                        $1, $2, $3, $4, $5, $6, $7, $8, now(),
                        CASE WHEN $9::BIGINT IS NULL THEN NULL
                             ELSE TIMESTAMPTZ 'epoch' + ($9::BIGINT * interval '1 second') END
                     )
                     ON CONFLICT (universe_id, user_id, purpose, channel) DO NOTHING
                     RETURNING version",
                        consent_values,
                    )
                    .await
            }
            Some(version) => {
                transaction
                    .query_opt(
                        "UPDATE privacy_consents
                     SET status = $5,
                         lawful_basis = $6,
                         policy_version = $7,
                         proof_digest = $8,
                         collected_at = now(),
                         expires_at = CASE WHEN $9::BIGINT IS NULL THEN NULL
                              ELSE TIMESTAMPTZ 'epoch' + ($9::BIGINT * interval '1 second') END
                     WHERE universe_id = $1 AND user_id = $2
                       AND purpose = $3 AND channel = $4 AND version = $10
                     RETURNING version",
                        &[
                            consent_values[0],
                            consent_values[1],
                            consent_values[2],
                            consent_values[3],
                            consent_values[4],
                            consent_values[5],
                            consent_values[6],
                            consent_values[7],
                            consent_values[8],
                            &version,
                        ],
                    )
                    .await
            }
        }
        .map_err(database_error)?;
        if changed.is_none() {
            return Err(PrivacyError::Conflict("consent version changed"));
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub async fn set_communication_preference(
        &self,
        input: CommunicationPreferenceUpdate,
    ) -> Result<(), PrivacyError> {
        self.set_communication_preference_internal(input, None)
            .await
    }

    pub async fn set_communication_preference_if_version(
        &self,
        input: CommunicationPreferenceUpdate,
        expected_version: i64,
    ) -> Result<(), PrivacyError> {
        if expected_version < 0 {
            return Err(PrivacyError::InvalidInput(
                "communication preference version is invalid",
            ));
        }
        self.set_communication_preference_internal(input, Some(expected_version))
            .await
    }

    async fn set_communication_preference_internal(
        &self,
        input: CommunicationPreferenceUpdate,
        expected_version: Option<i64>,
    ) -> Result<(), PrivacyError> {
        validate_communication(&input)?;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(
            &transaction,
            input.actor_type.as_str(),
            Some(input.changed_by_user_id),
            "communication_preference_updated",
        )
        .await?;
        let preference_values: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[
            &input.universe_id,
            &input.user_id,
            &input.channel.as_str(),
            &input.category.as_str(),
            &input.enabled,
        ];
        let changed = match expected_version {
            None => {
                transaction
                    .query_opt(
                        "INSERT INTO privacy_communication_preferences (
                        universe_id, user_id, channel, category, enabled
                     ) VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (universe_id, user_id, channel, category) DO UPDATE
                     SET enabled = EXCLUDED.enabled
                     RETURNING version",
                        preference_values,
                    )
                    .await
            }
            Some(0) => {
                transaction
                    .query_opt(
                        "INSERT INTO privacy_communication_preferences (
                        universe_id, user_id, channel, category, enabled
                     ) VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (universe_id, user_id, channel, category) DO NOTHING
                     RETURNING version",
                        preference_values,
                    )
                    .await
            }
            Some(version) => {
                transaction
                    .query_opt(
                        "UPDATE privacy_communication_preferences
                     SET enabled = $5
                     WHERE universe_id = $1 AND user_id = $2
                       AND channel = $3 AND category = $4 AND version = $6
                     RETURNING version",
                        &[
                            preference_values[0],
                            preference_values[1],
                            preference_values[2],
                            preference_values[3],
                            preference_values[4],
                            &version,
                        ],
                    )
                    .await
            }
        }
        .map_err(database_error)?;
        if changed.is_none() {
            return Err(PrivacyError::Conflict(
                "communication preference version changed",
            ));
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub async fn communication_allowed(
        &self,
        universe_id: i64,
        user_id: i32,
        channel: &str,
        category: &str,
    ) -> Result<bool, PrivacyError> {
        validate_channel(channel, false)?;
        validate_category(category)?;
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_opt(
                "SELECT privacy_restriction_active, privacy_erasure_pending,
                    COALESCE((
                        SELECT enabled
                        FROM privacy_communication_preferences
                        WHERE universe_id = $1 AND user_id = $2
                          AND channel = $3 AND category = $4
                    ), $4 IN ('security', 'transactional')) AS preference_enabled,
                    COALESCE(
                        (
                            SELECT status = 'granted'
                               AND lawful_basis = 'consent'
                               AND (expires_at IS NULL OR expires_at > now())
                            FROM privacy_consents
                            WHERE universe_id = $1 AND user_id = $2
                              AND purpose = 'marketing' AND channel = $3
                        ),
                        (
                            SELECT status = 'granted'
                               AND lawful_basis = 'consent'
                               AND (expires_at IS NULL OR expires_at > now())
                            FROM privacy_consents
                            WHERE universe_id = $1 AND user_id = $2
                              AND purpose = 'marketing' AND channel = 'all'
                        ),
                        FALSE
                    ) AS marketing_consent
                 FROM users
                 WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &user_id, &channel, &category],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        let essential = privacy_communication_category_is_essential(category);
        if essential {
            return Ok(true);
        }
        if row.get::<_, bool>("privacy_restriction_active")
            || row.get::<_, bool>("privacy_erasure_pending")
        {
            return Ok(false);
        }
        if !row.get::<_, bool>("preference_enabled") {
            return Ok(false);
        }
        if category == "marketing" && !row.get::<_, bool>("marketing_consent") {
            return Ok(false);
        }
        Ok(true)
    }
}

pub(crate) fn map_request_row(
    row: &tokio_postgres::Row,
) -> Result<PrivacyRequestRow, PrivacyError> {
    Ok(PrivacyRequestRow {
        id: row.get("id"),
        universe_id: row.get("universe_id"),
        user_id: row.get("user_id"),
        request_type: PrivacyRequestType::parse(row.get::<_, String>("request_type").as_str())?,
        status: PrivacyRequestStatus::parse(row.get::<_, String>("status").as_str())?,
        idempotency_key: row.get("idempotency_key"),
        requested_at_unix: row.get(6),
        cooling_off_until_unix: row.get(7),
        completed_at_unix: row.get(8),
        cancelled_at_unix: row.get(9),
        legal_hold_active: row.get("legal_hold_active"),
        retention_until_unix: row.get(11),
        version: row.get("version"),
    })
}

fn map_request_summary(row: &tokio_postgres::Row) -> Result<PrivacyRequestSummary, PrivacyError> {
    let request = map_request_row(row)?;
    let export = if row.get::<_, bool>("export_prepared") {
        Some(PrivacyExportAvailability {
            ready: row.get("export_ready"),
            expired: row.get("export_expired"),
            expires_at_unix: row.get("export_expires_at"),
            plaintext_size: row.get("export_plaintext_size"),
        })
    } else {
        None
    };
    Ok(PrivacyRequestSummary { request, export })
}

pub(crate) fn map_request_event(
    row: &tokio_postgres::Row,
) -> Result<PrivacyRequestEventRow, PrivacyError> {
    let from_status = row
        .get::<_, Option<String>>("from_status")
        .map(|status| PrivacyRequestStatus::parse(&status))
        .transpose()?;
    Ok(PrivacyRequestEventRow {
        id: row.get("id"),
        event_type: row.get("event_type"),
        from_status,
        to_status: PrivacyRequestStatus::parse(&row.get::<_, String>("to_status"))?,
        actor_type: row.get("actor_type"),
        reason_code: row.get("reason_code"),
        request_version: row.get("request_version"),
        created_at_unix: row.get("created_at_unix"),
    })
}

fn map_consent_row(row: &tokio_postgres::Row) -> Result<PrivacyConsentRow, PrivacyError> {
    Ok(PrivacyConsentRow {
        purpose: row.get("purpose"),
        channel: row.get("channel"),
        status: ConsentStatus::parse(&row.get::<_, String>("status"))?,
        lawful_basis: row.get("lawful_basis"),
        policy_version: row.get("policy_version"),
        collected_at_unix: row.get("collected_at_unix"),
        expires_at_unix: row.get("expires_at_unix"),
        version: row.get("version"),
    })
}

fn map_communication_row(row: &tokio_postgres::Row) -> CommunicationPreferenceRow {
    CommunicationPreferenceRow {
        channel: row.get("channel"),
        category: row.get("category"),
        enabled: row.get("enabled"),
        explicitly_configured: row.get("explicitly_configured"),
        effective_allowed: row.get("effective_allowed"),
        essential: row.get("essential"),
        marketing_consent_current: row.get("marketing_consent_current"),
        suppressed_by_restriction: row.get("suppressed_by_restriction"),
        updated_at_unix: row.get("updated_at_unix"),
        version: row.get("version"),
    }
}

fn validate_owner(universe_id: i64, user_id: i32) -> Result<(), PrivacyError> {
    if universe_id <= 0 || user_id <= 0 {
        return Err(PrivacyError::InvalidInput(
            "tenant and user ids must be positive",
        ));
    }
    Ok(())
}

fn validate_request_input(input: &PrivacyRequestCreateInput) -> Result<(), PrivacyError> {
    validate_owner(input.universe_id, input.user_id)?;
    if input.idempotency_key.trim().is_empty() || input.idempotency_key.len() > 200 {
        return Err(PrivacyError::InvalidInput("idempotency key is invalid"));
    }
    if input.request_source.trim().is_empty() || input.request_source.len() > 100 {
        return Err(PrivacyError::InvalidInput("request source is invalid"));
    }
    if let Some(payload) = &input.encrypted_payload {
        if payload.ciphertext.is_empty() || payload.key_id.trim().is_empty() {
            return Err(PrivacyError::InvalidInput(
                "encrypted request payload is incomplete",
            ));
        }
    }
    if (input.request_type == PrivacyRequestType::Correction) != input.encrypted_payload.is_some() {
        return Err(PrivacyError::InvalidInput(
            "correction requests require exactly one encrypted change set",
        ));
    }
    Ok(())
}

fn validate_consent(input: &ConsentUpdate) -> Result<(), PrivacyError> {
    if input.universe_id <= 0 || input.user_id <= 0 || input.changed_by_user_id <= 0 {
        return Err(PrivacyError::InvalidInput("consent actor ids are invalid"));
    }
    validate_short_identifier(&input.purpose, "consent purpose")?;
    validate_channel(&input.channel, true)?;
    if !matches!(
        input.lawful_basis.as_str(),
        "consent"
            | "contract"
            | "legal_obligation"
            | "vital_interests"
            | "public_task"
            | "legitimate_interests"
    ) {
        return Err(PrivacyError::InvalidInput("lawful basis is invalid"));
    }
    validate_short_identifier(&input.policy_version, "policy version")?;
    if !matches!(input.actor_type.as_str(), "user" | "admin" | "system") {
        return Err(PrivacyError::InvalidInput("consent actor type is invalid"));
    }
    if input.status == ConsentStatus::Granted
        && input.lawful_basis == "consent"
        && input.proof_digest.is_none()
    {
        return Err(PrivacyError::InvalidInput(
            "explicit consent requires a proof digest",
        ));
    }
    Ok(())
}

fn validate_communication(input: &CommunicationPreferenceUpdate) -> Result<(), PrivacyError> {
    if input.universe_id <= 0 || input.user_id <= 0 || input.changed_by_user_id <= 0 {
        return Err(PrivacyError::InvalidInput(
            "communication preference actor ids are invalid",
        ));
    }
    validate_channel(&input.channel, false)?;
    validate_category(&input.category)?;
    if privacy_communication_category_is_essential(&input.category) && !input.enabled {
        return Err(PrivacyError::InvalidInput(
            "essential communications cannot be disabled",
        ));
    }
    if !matches!(input.actor_type.as_str(), "user" | "admin" | "system") {
        return Err(PrivacyError::InvalidInput(
            "communication preference actor type is invalid",
        ));
    }
    Ok(())
}

fn validate_channel(channel: &str, allow_all: bool) -> Result<(), PrivacyError> {
    if matches!(channel, "email" | "in_app" | "push" | "sms") || (allow_all && channel == "all") {
        Ok(())
    } else {
        Err(PrivacyError::InvalidInput(
            "communication channel is invalid",
        ))
    }
}

fn validate_category(category: &str) -> Result<(), PrivacyError> {
    if matches!(
        category,
        "marketing" | "product_updates" | "gameplay_digest" | "security" | "transactional"
    ) {
        Ok(())
    } else {
        Err(PrivacyError::InvalidInput(
            "communication category is invalid",
        ))
    }
}

fn validate_short_identifier(value: &str, field: &'static str) -> Result<(), PrivacyError> {
    if value.trim().is_empty() || value.len() > 100 {
        return Err(PrivacyError::InvalidInput(field));
    }
    Ok(())
}

fn initial_outbox_event(request_type: PrivacyRequestType) -> Option<&'static str> {
    match request_type {
        PrivacyRequestType::Export => Some("privacy.export.prepare"),
        PrivacyRequestType::Restriction => Some("privacy.restriction.apply"),
        PrivacyRequestType::Correction | PrivacyRequestType::Erasure => None,
    }
}
