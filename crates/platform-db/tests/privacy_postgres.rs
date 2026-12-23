use platform_db::{
    CommunicationEvidenceKey, CommunicationPreferenceUpdate, ConsentStatus, ConsentUpdate,
    Database, EncryptedPrivacyPayload, PreparedExportArtifact, PrivacyAdminDecision,
    PrivacyAdminDecisionInput, PrivacyAuthGuard, PrivacyCorrectionPatch, PrivacyError,
    PrivacyRequestCreateInput, PrivacyRequestStatus, PrivacyRequestType,
    PrivacyRestrictionReleaseActor, DATA_INVENTORY,
};
use platform_testkit::TestDatabase;
use tokio::time::{sleep, Duration};
use tokio_postgres::Client;

const PRIVACY_SCHEMA: &str = include_str!("../../../database/sql/steps/52_privacy_lifecycle.sql");

#[derive(Debug, Clone, Copy)]
struct Actors {
    subject: i32,
    second_tenant_subject: i32,
    admin_one: i32,
    admin_two: i32,
    second_tenant_admin: i32,
}

fn request_input(
    universe_id: i64,
    user_id: i32,
    request_type: PrivacyRequestType,
    key: &str,
) -> PrivacyRequestCreateInput {
    PrivacyRequestCreateInput {
        universe_id,
        user_id,
        request_type,
        idempotency_key: key.to_string(),
        request_source: "integration_test".to_string(),
        requester_ip_digest: Some([3; 32]),
        encrypted_payload: (request_type == PrivacyRequestType::Correction).then_some(
            EncryptedPrivacyPayload {
                ciphertext: vec![1; 32],
                key_id: "privacy-request-key-v1".to_string(),
                nonce: [1; 12],
                plaintext_sha256: [2; 32],
            },
        ),
        erasure_cooling_off_seconds: Some(0),
    }
}

#[derive(Debug, Clone, Copy)]
enum ClaimedEffect {
    Export,
    Restriction,
    Erasure,
}

impl ClaimedEffect {
    fn request_type(self) -> PrivacyRequestType {
        match self {
            Self::Export => PrivacyRequestType::Export,
            Self::Restriction => PrivacyRequestType::Restriction,
            Self::Erasure => PrivacyRequestType::Erasure,
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Restriction => "restriction",
            Self::Erasure => "erasure",
        }
    }
}

async fn create_and_claim_effect(
    database: &Database,
    actors: Actors,
    subject: i32,
    effect: ClaimedEffect,
    key: &str,
    worker: &str,
) -> (i32, i64) {
    let request = database
        .create_privacy_request(request_input(1, subject, effect.request_type(), key))
        .await
        .unwrap();
    if matches!(effect, ClaimedEffect::Erasure) {
        for (admin_user_id, reason_code) in [
            (actors.admin_one, "barrier_approval_one"),
            (actors.admin_two, "barrier_approval_two"),
        ] {
            database
                .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                    universe_id: 1,
                    request_id: request.id,
                    admin_user_id,
                    decision: PrivacyAdminDecision::Approve,
                    reason_code: reason_code.to_string(),
                })
                .await
                .unwrap();
        }
    }
    let jobs = database
        .claim_privacy_jobs(worker, Some(1), 100, 30)
        .await
        .unwrap();
    let job = jobs
        .iter()
        .find(|job| job.request_id == request.id)
        .unwrap_or_else(|| panic!("{} request was not claimed", effect.slug()));
    (request.id, job.id)
}

async fn complete_claimed_effect(
    database: &Database,
    effect: ClaimedEffect,
    job_id: i64,
    worker: &str,
) -> Result<bool, PrivacyError> {
    match effect {
        ClaimedEffect::Export => {
            database
                .complete_privacy_export_job(
                    job_id,
                    worker,
                    PreparedExportArtifact {
                        ciphertext: vec![4, 3, 2, 1],
                        encryption_key_id: "barrier-export-key".to_string(),
                        encryption_nonce: [7; 12],
                        plaintext_sha256: [8; 32],
                        plaintext_size: 4,
                        expires_in_seconds: 3600,
                    },
                )
                .await
        }
        ClaimedEffect::Restriction => {
            database
                .complete_privacy_restriction_job(job_id, worker)
                .await
        }
        ClaimedEffect::Erasure => {
            database
                .complete_erasure_authorization_job(job_id, worker)
                .await
        }
    }
}

async fn wait_for_lifecycle_barrier(client: &Client) {
    for _ in 0..200 {
        let paused = client
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM pg_stat_activity
                    WHERE datname = current_database()
                      AND wait_event_type = 'Lock'
                      AND wait_event = 'advisory'
                      AND query LIKE '%UPDATE gdpr_requests%'
                 )",
                &[],
            )
            .await
            .unwrap()
            .get::<_, bool>(0);
        if paused {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("lifecycle transition did not reach the PostgreSQL barrier");
}

async fn wait_for_worker_request_lock(client: &Client) {
    for _ in 0..200 {
        let paused = client
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM pg_stat_activity
                    WHERE datname = current_database()
                      AND wait_event_type = 'Lock'
                      AND wait_event <> 'advisory'
                      AND query LIKE '%FROM gdpr_requests%FOR UPDATE%'
                 )",
                &[],
            )
            .await
            .unwrap()
            .get::<_, bool>(0);
        if paused {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("worker did not block behind the request lifecycle lock");
}

fn encrypted_request_input(user_id: i32, key: &str) -> PrivacyRequestCreateInput {
    let mut input = request_input(1, user_id, PrivacyRequestType::Correction, key);
    input.encrypted_payload = Some(EncryptedPrivacyPayload {
        ciphertext: vec![7; 32],
        key_id: "privacy-request-key-v1".to_string(),
        nonce: [4; 12],
        plaintext_sha256: [5; 32],
    });
    input
}

async fn seed_pre_privacy_schema(client: &Client) -> Actors {
    client
        .execute(
            "INSERT INTO universes (id, name, speed, registration_open)
             VALUES (2, 'Second Tenant', 1, TRUE)
             ON CONFLICT (id) DO NOTHING",
            &[],
        )
        .await
        .unwrap();

    let rows = client
        .query(
            "INSERT INTO users (
                username, email, password_hash, universe_id, is_admin
             ) VALUES
                ('PrivacySubject', 'privacy-subject@example.test', '!test!', 1, FALSE),
                ('OtherTenantSubject', 'other-subject@example.test', '!test!', 2, FALSE),
                ('PrivacyAdminOne', 'privacy-admin-one@example.test', '!test!', 1, TRUE),
                ('PrivacyAdminTwo', 'privacy-admin-two@example.test', '!test!', 1, TRUE),
                ('OtherTenantAdmin', 'other-admin@example.test', '!test!', 2, TRUE)
             RETURNING id, username",
            &[],
        )
        .await
        .unwrap();
    let id = |name: &str| {
        rows.iter()
            .find(|row| row.get::<_, String>("username") == name)
            .unwrap()
            .get::<_, i32>("id")
    };
    let actors = Actors {
        subject: id("PrivacySubject"),
        second_tenant_subject: id("OtherTenantSubject"),
        admin_one: id("PrivacyAdminOne"),
        admin_two: id("PrivacyAdminTwo"),
        second_tenant_admin: id("OtherTenantAdmin"),
    };
    client
        .execute(
            "INSERT INTO gdpr_requests (
                user_id, request_type, status, data_url, notes
             ) VALUES ($1, 'export_data', 'pending',
                'https://legacy.invalid/download?bearer=legacy-secret-token',
                'legacy raw note containing subject data')",
            &[&actors.subject],
        )
        .await
        .unwrap();
    actors
}

async fn seed_extended_export_inventory(client: &Client, actors: Actors) {
    let conversation_id: i32 = client
        .query_one(
            "INSERT INTO private_conversations (user1_id, user2_id)
             VALUES (LEAST($1::INTEGER, $2::INTEGER),
                     GREATEST($1::INTEGER, $2::INTEGER)) RETURNING id",
            &[&actors.subject, &actors.admin_one],
        )
        .await
        .unwrap()
        .get("id");
    client
        .execute(
            "INSERT INTO private_messages (conversation_id, sender_id, message)
             VALUES
                ($1, $2, 'subject-private-message'),
                ($1, $3, 'received-private-message')",
            &[&conversation_id, &actors.subject, &actors.admin_one],
        )
        .await
        .unwrap();
    let other_conversation_id: i32 = client
        .query_one(
            "INSERT INTO private_conversations (user1_id, user2_id)
             VALUES (LEAST($1::INTEGER, $2::INTEGER),
                     GREATEST($1::INTEGER, $2::INTEGER)) RETURNING id",
            &[&actors.second_tenant_subject, &actors.second_tenant_admin],
        )
        .await
        .unwrap()
        .get("id");
    client
        .execute(
            "INSERT INTO private_messages (conversation_id, sender_id, message)
             VALUES ($1, $2, 'other-tenant-private-message')",
            &[&other_conversation_id, &actors.second_tenant_subject],
        )
        .await
        .unwrap();

    let alliance_id: i32 = client
        .query_one(
            "INSERT INTO alliances (name, tag, founder_id, admin_notes, auto_application_notes)
             VALUES ('Privacy Alliance', 'PRIV', $1,
                     'alliance-admin-secret', 'alliance-application-secret')
             RETURNING id",
            &[&actors.admin_one],
        )
        .await
        .unwrap()
        .get("id");
    // Migration 11's alliance-member statistics trigger still reads the
    // removed users.score column. Bypass only that known legacy trigger while
    // creating this export fixture; a forward social/alliance migration owns
    // the repair, not the privacy lifecycle migration.
    client
        .batch_execute(&format!(
            "BEGIN;
             ALTER TABLE alliance_members DISABLE TRIGGER alliance_member_stats_update;
             INSERT INTO alliance_members (alliance_id, user_id, role)
             VALUES ({alliance_id}, {}, 'member');
             ALTER TABLE alliance_members ENABLE TRIGGER alliance_member_stats_update;
             COMMIT;",
            actors.subject
        ))
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO alliance_chat (alliance_id, user_id, message)
             VALUES ($1, $2, 'subject-alliance-chat')",
            &[&alliance_id, &actors.subject],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO alliance_messages (alliance_id, sender_id, content)
             VALUES ($1, $2, 'subject-alliance-message')",
            &[&alliance_id, &actors.subject],
        )
        .await
        .unwrap();

    let badge_id: i32 = client
        .query_one(
            "INSERT INTO badges (code, name, description)
             VALUES ('PRIVACY_BADGE', 'Privacy Badge', 'subject-badge-description')
             RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get("id");
    client
        .execute(
            "INSERT INTO user_badges (user_id, badge_id) VALUES ($1, $2)",
            &[&actors.subject, &badge_id],
        )
        .await
        .unwrap();
    let reward_id: i32 = client
        .query_one(
            "INSERT INTO rewards (code, name, description, reward_type, value)
             VALUES ('PRIVACY_REWARD', 'Privacy Reward',
                     'subject-reward-description', 'title', 1)
             RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get("id");
    client
        .execute(
            "INSERT INTO user_rewards (user_id, reward_id) VALUES ($1, $2)",
            &[&actors.subject, &reward_id],
        )
        .await
        .unwrap();

    client
        .execute(
            "INSERT INTO chat_restrictions (
                user_id, restriction_type, reason, restricted_by
             ) VALUES ($1, 'mute', 'subject-chat-restriction', $2)",
            &[&actors.subject, &actors.admin_one],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO user_blocks (
                user_id, block_type, reason, blocked_by, notes, severity_level
             ) VALUES ($1, 'warning', 'subject-account-warning', $2,
                       'account-block-admin-secret', 2)",
            &[&actors.subject, &actors.admin_one],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO shop_purchases_enhanced (
                user_id, item_type, item_id, price_usd, final_price,
                stripe_payment_intent_id, stripe_charge_id, device_type
             ) VALUES ($1, 'cosmetic', 'subject-enhanced-purchase', 499, 499,
                       'payment-intent-secret', 'payment-charge-secret', 'desktop')",
            &[&actors.subject],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO shop_purchases_enhanced (
                user_id, item_type, item_id, price_usd, final_price
             ) VALUES ($1, 'cosmetic', 'other-tenant-purchase', 299, 299)",
            &[&actors.second_tenant_subject],
        )
        .await
        .unwrap();

    client
        .execute(
            "INSERT INTO messages (
                from_user_id, to_user_id, subject, content, message_type, metadata
             ) VALUES ($1, $2, 'Export test', 'subject-standard-message',
                       'player_message',
                       '{\"password_hash\":\"nested-message-secret\",\"safe\":true}'::jsonb)",
            &[&actors.subject, &actors.admin_one],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO security_audit_logs (
                user_id, event_type, event_description, severity, metadata
             ) VALUES ($1, 'login', 'subject-security-event', 'low',
                       '{\"session_token\":\"nested-audit-secret\"}'::jsonb)",
            &[&actors.subject],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO admin_audit_logs (
                admin_id, admin_username, action_type, action_category,
                target_type, target_id, action_details
             ) VALUES
                ($1, 'PrivacyAdminOne', 'subject-user-audit', 'user_management',
                 'user-account', $2, '{\"session_token\":\"admin-audit-secret\"}'::jsonb),
                ($1, 'PrivacyAdminOne', 'numeric-resource-collision', 'data_modification',
                 'planet', $2, '{\"note\":\"must-not-export\"}'::jsonb)",
            &[&actors.admin_one, &actors.subject],
        )
        .await
        .unwrap();
}

fn assert_export_field_denylist(value: &serde_json::Value) {
    match value {
        serde_json::Value::Array(values) => {
            for value in values {
                assert_export_field_denylist(value);
            }
        }
        serde_json::Value::Object(fields) => {
            for (name, value) in fields {
                let normalized = name.to_ascii_lowercase();
                assert!(
                    !normalized.contains("password"),
                    "exported forbidden key {name}"
                );
                assert!(
                    !normalized.contains("secret"),
                    "exported forbidden key {name}"
                );
                assert!(
                    !normalized.contains("token"),
                    "exported forbidden key {name}"
                );
                assert!(!matches!(
                    normalized.as_str(),
                    "backup_codes"
                        | "requester_ip_digest"
                        | "proof_digest"
                        | "request_payload_ciphertext"
                        | "payload_key_id"
                        | "payload_nonce"
                        | "payload_sha256"
                        | "stripe_payment_intent_id"
                        | "stripe_charge_id"
                        | "lease_owner"
                        | "lease_expires_at"
                        | "attempt_count"
                        | "max_attempts"
                        | "last_error_code"
                ));
                assert_export_field_denylist(value);
            }
        }
        _ => {}
    }
}

async fn expect_sql_rejected(client: &Client, sql: &str) {
    assert!(
        client.batch_execute(sql).await.is_err(),
        "database accepted adversarial SQL: {sql}"
    );
}

/// Upgrades a database that holds rows from before migration 52, then
/// exercises the repository on the full migration chain.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn privacy_lifecycle_repository_round_trip() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(51).await;
    let client = db.client().await;

    let actors = seed_pre_privacy_schema(&client).await;
    db.migrate_through(52).await;
    let legacy_before_repeat = client
        .query_one(
            "SELECT id, version, legacy_content_redacted_at IS NOT NULL AS redacted
             FROM gdpr_requests WHERE idempotency_key LIKE 'legacy:%'",
            &[],
        )
        .await
        .unwrap();
    let legacy_request_id: i32 = legacy_before_repeat.get("id");
    let legacy_version: i64 = legacy_before_repeat.get("version");
    assert!(legacy_before_repeat.get::<_, bool>("redacted"));
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(*)::BIGINT AS count
                 FROM information_schema.columns
                 WHERE table_schema = 'public' AND table_name = 'gdpr_requests'
                   AND column_name IN ('data_url', 'notes')",
                &[],
            )
            .await
            .unwrap()
            .get::<_, i64>("count"),
        0,
        "legacy raw URL/note columns must be retired"
    );
    let evidence_text: String = client
        .query_one(
            "SELECT COALESCE(string_agg(row_to_json(events)::TEXT, ''), '') AS evidence
             FROM privacy_request_events AS events",
            &[],
        )
        .await
        .unwrap()
        .get("evidence");
    assert!(!evidence_text.contains("legacy-secret-token"));
    assert!(!evidence_text.contains("legacy raw note"));

    client
        .batch_execute(PRIVACY_SCHEMA)
        .await
        .expect("privacy migration repeat application");
    let repeat = client
        .query_one(
            "SELECT version,
                    (SELECT COUNT(*) FROM privacy_request_events
                     WHERE request_id = gdpr_requests.id)::BIGINT AS event_count
             FROM gdpr_requests WHERE id = $1",
            &[&legacy_request_id],
        )
        .await
        .unwrap();
    assert_eq!(repeat.get::<_, i64>("version"), legacy_version);
    assert_eq!(repeat.get::<_, i64>("event_count"), 1);

    // Every request/evidence/job/artifact relationship rejects a request id
    // paired with another universe or subject, even over direct SQL.
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_request_events (
                request_id, universe_id, user_id, event_type, to_status,
                actor_type, request_version, dedupe_key
             ) VALUES ({legacy_request_id}, 2, {}, 'status_changed', 'pending',
                'system', 1, 'cross-tenant-event')",
            actors.second_tenant_subject
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_request_events (
                request_id, universe_id, user_id, event_type, to_status,
                actor_type, actor_user_id, request_version, dedupe_key
             ) VALUES ({legacy_request_id}, 1, {}, 'status_changed', 'pending',
                'user', {}, 1, 'forged-same-tenant-user-actor')",
            actors.subject, actors.admin_one
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_request_events (
                request_id, universe_id, user_id, event_type, to_status,
                actor_type, actor_user_id, request_version, dedupe_key
             ) VALUES ({legacy_request_id}, 1, {}, 'status_changed', 'pending',
                'admin', {}, 1, 'forged-non-admin-actor')",
            actors.subject, actors.subject
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_request_events (
                request_id, universe_id, user_id, event_type, to_status,
                actor_type, actor_user_id, request_version, dedupe_key
             ) VALUES ({legacy_request_id}, 1, {}, 'status_changed', 'pending',
                'worker', {}, 1, 'forged-worker-user-actor')",
            actors.subject, actors.admin_one
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_outbox (
                request_id, universe_id, user_id, event_type, dedupe_key
             ) VALUES ({legacy_request_id}, 2, {},
                'privacy.export.prepare', 'cross-tenant-outbox')",
            actors.second_tenant_subject
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_export_artifacts (
                request_id, universe_id, user_id, ciphertext, encryption_key_id,
                encryption_nonce, plaintext_sha256, plaintext_size, expires_at
             ) VALUES ({legacy_request_id}, 2, {}, decode('aa', 'hex'), 'key',
                decode(repeat('01', 12), 'hex'), decode(repeat('02', 32), 'hex'),
                1, now() + interval '1 day')",
            actors.second_tenant_subject
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_admin_decisions (
                request_id, universe_id, user_id, admin_user_id, decision, reason_code
             ) VALUES ({legacy_request_id}, 2, {}, {}, 'approve', 'cross_tenant')",
            actors.second_tenant_subject, actors.second_tenant_admin
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_request_events (
                request_id, universe_id, user_id, event_type, to_status,
                actor_type, actor_user_id, request_version, dedupe_key
             ) VALUES ({legacy_request_id}, 1, {}, 'status_changed', 'pending',
                'admin', {}, 1, 'cross-tenant-actor')",
            actors.subject, actors.second_tenant_admin
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_consent_events (
                universe_id, user_id, purpose, channel, status, lawful_basis,
                policy_version, changed_by_user_id, actor_type, consent_version
             ) VALUES (1, {}, 'marketing', 'email', 'denied', 'consent',
                'v1', {}, 'admin', 99)",
            actors.subject, actors.second_tenant_admin
        ),
    )
    .await;
    expect_sql_rejected(
        &client,
        &format!(
            "INSERT INTO privacy_communication_preference_events (
                universe_id, user_id, channel, category, enabled,
                changed_by_user_id, actor_type, preference_version
             ) VALUES (1, {}, 'email', 'marketing', FALSE,
                {}, 'admin', 99)",
            actors.subject, actors.second_tenant_admin
        ),
    )
    .await;

    db.migrate().await;

    let database = db.database();
    database
        .privacy_repository_ready()
        .await
        .expect("privacy repository readiness");
    assert_eq!(
        database
            .privacy_auth_guard(1, actors.subject, 0)
            .await
            .unwrap(),
        PrivacyAuthGuard::Allowed
    );
    database
        .cancel_privacy_request(
            1,
            actors.subject,
            legacy_request_id,
            "legacy_fixture_retired",
        )
        .await
        .expect("retire the migrated active export before testing the bounded create policy");

    // Repository ownership is tenant + subject, and idempotency returns the
    // same request without duplicating its outbox delivery.
    let export_request = database
        .create_privacy_request(request_input(
            1,
            actors.subject,
            PrivacyRequestType::Export,
            "export-idempotency",
        ))
        .await
        .unwrap();
    let repeated_export = database
        .create_privacy_request(request_input(
            1,
            actors.subject,
            PrivacyRequestType::Export,
            "export-idempotency",
        ))
        .await
        .unwrap();
    assert_eq!(export_request.id, repeated_export.id);
    assert!(matches!(
        database
            .create_privacy_request(request_input(
                1,
                actors.subject,
                PrivacyRequestType::Correction,
                "export-idempotency",
            ))
            .await,
        Err(PrivacyError::Conflict(_))
    ));
    assert!(database
        .privacy_request_for_owner(2, actors.second_tenant_subject, export_request.id)
        .await
        .unwrap()
        .is_none());
    assert!(database
        .create_privacy_request(request_input(
            2,
            actors.subject,
            PrivacyRequestType::Export,
            "mismatched-tenant-owner",
        ))
        .await
        .is_err());
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(*)::BIGINT AS count FROM privacy_outbox
                 WHERE request_id = $1",
                &[&export_request.id],
            )
            .await
            .unwrap()
            .get::<_, i64>("count"),
        1
    );
    database
        .cancel_privacy_request(1, actors.subject, export_request.id, "user_cancelled")
        .await
        .unwrap();
    assert!(matches!(
        database
            .cancel_privacy_request_if_version(
                1,
                actors.subject,
                export_request.id,
                export_request.version,
                "stale_user_cancelled",
            )
            .await,
        Err(PrivacyError::Conflict(_))
    ));
    let owned_requests = database
        .list_privacy_requests_for_owner(1, actors.subject, 50)
        .await
        .unwrap();
    let owned_export = owned_requests
        .iter()
        .find(|summary| summary.request.id == export_request.id)
        .expect("new export appears in the owner's list alongside legacy fixtures");
    assert!(owned_export.export.is_none());
    let owned_detail = database
        .privacy_request_detail_for_owner(1, actors.subject, export_request.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(owned_detail.request.status, PrivacyRequestStatus::Cancelled);
    assert!(owned_detail.timeline.len() >= 2);
    assert_eq!(
        owned_detail.timeline.last().unwrap().to_status,
        PrivacyRequestStatus::Cancelled
    );
    assert!(database
        .privacy_request_detail_for_owner(2, actors.second_tenant_subject, export_request.id)
        .await
        .unwrap()
        .is_none());

    let bounded_subjects = client
        .query(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES
                ('PrivacyBoundedDistinct', 'privacy-bounded-distinct@example.test', '!test!', 1, FALSE),
                ('PrivacyBoundedReplay', 'privacy-bounded-replay@example.test', '!test!', 1, FALSE)
             RETURNING id, username",
            &[],
        )
        .await
        .unwrap();
    let bounded_id = |username: &str| {
        bounded_subjects
            .iter()
            .find(|row| row.get::<_, String>("username") == username)
            .unwrap()
            .get::<_, i32>("id")
    };
    let bounded_distinct = bounded_id("PrivacyBoundedDistinct");
    let bounded_replay = bounded_id("PrivacyBoundedReplay");
    let concurrent_database = database.clone();
    let (first_distinct, second_distinct) = tokio::join!(
        database.create_privacy_request(request_input(
            1,
            bounded_distinct,
            PrivacyRequestType::Correction,
            "bounded-distinct-one",
        )),
        concurrent_database.create_privacy_request(request_input(
            1,
            bounded_distinct,
            PrivacyRequestType::Correction,
            "bounded-distinct-two",
        )),
    );
    assert_eq!(
        usize::from(first_distinct.is_ok()) + usize::from(second_distinct.is_ok()),
        1
    );
    assert!(matches!(
        first_distinct
            .as_ref()
            .err()
            .or(second_distinct.as_ref().err()),
        Some(PrivacyError::Conflict(
            "an active request of this type already exists"
        ))
    ));
    let bounded_distinct_id = first_distinct
        .as_ref()
        .ok()
        .or(second_distinct.as_ref().ok())
        .unwrap()
        .id;
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(*)::BIGINT FROM gdpr_requests
                 WHERE universe_id = 1 AND user_id = $1 AND request_type = 'correction'",
                &[&bounded_distinct],
            )
            .await
            .unwrap()
            .get::<_, i64>(0),
        1
    );
    database
        .cancel_privacy_request(
            1,
            bounded_distinct,
            bounded_distinct_id,
            "bounded_test_cleanup",
        )
        .await
        .unwrap();

    let concurrent_database = database.clone();
    let (first_replay, second_replay) = tokio::join!(
        database.create_privacy_request(request_input(
            1,
            bounded_replay,
            PrivacyRequestType::Correction,
            "bounded-exact-replay",
        )),
        concurrent_database.create_privacy_request(request_input(
            1,
            bounded_replay,
            PrivacyRequestType::Correction,
            "bounded-exact-replay",
        )),
    );
    assert_eq!(
        first_replay.as_ref().unwrap().id,
        second_replay.as_ref().unwrap().id
    );
    database
        .cancel_privacy_request(
            1,
            bounded_replay,
            first_replay.unwrap().id,
            "bounded_test_cleanup",
        )
        .await
        .unwrap();

    // A user cannot mutate another subject's consent/preferences. Marketing
    // requires both an enabled preference and current explicit consent.
    let impersonated_consent = ConsentUpdate {
        universe_id: 1,
        user_id: actors.subject,
        purpose: "marketing".to_string(),
        channel: "email".to_string(),
        status: ConsentStatus::Granted,
        lawful_basis: "consent".to_string(),
        policy_version: "privacy-v1".to_string(),
        proof_digest: Some([8; 32]),
        expires_at_unix: None,
        changed_by_user_id: actors.admin_one,
        actor_type: "user".to_string(),
    };
    assert!(database
        .set_privacy_consent(impersonated_consent)
        .await
        .is_err());
    assert!(database
        .set_communication_preference(CommunicationPreferenceUpdate {
            universe_id: 1,
            user_id: actors.subject,
            channel: "email".to_string(),
            category: "marketing".to_string(),
            enabled: true,
            changed_by_user_id: actors.admin_one,
            actor_type: "user".to_string(),
        })
        .await
        .is_err());
    database
        .set_communication_preference(CommunicationPreferenceUpdate {
            universe_id: 1,
            user_id: actors.subject,
            channel: "email".to_string(),
            category: "marketing".to_string(),
            enabled: true,
            changed_by_user_id: actors.subject,
            actor_type: "user".to_string(),
        })
        .await
        .unwrap();
    assert!(matches!(
        database
            .set_communication_preference_if_version(
                CommunicationPreferenceUpdate {
                    universe_id: 1,
                    user_id: actors.subject,
                    channel: "email".to_string(),
                    category: "marketing".to_string(),
                    enabled: false,
                    changed_by_user_id: actors.subject,
                    actor_type: "user".to_string(),
                },
                0,
            )
            .await,
        Err(PrivacyError::Conflict(_))
    ));
    assert!(!database
        .communication_allowed(1, actors.subject, "email", "marketing")
        .await
        .unwrap());
    let consent = |status| ConsentUpdate {
        universe_id: 1,
        user_id: actors.subject,
        purpose: "marketing".to_string(),
        channel: "email".to_string(),
        status,
        lawful_basis: "consent".to_string(),
        policy_version: "privacy-v1".to_string(),
        proof_digest: Some([8; 32]),
        expires_at_unix: None,
        changed_by_user_id: actors.subject,
        actor_type: "user".to_string(),
    };
    database
        .set_privacy_consent(consent(ConsentStatus::Granted))
        .await
        .unwrap();
    assert!(database
        .communication_allowed(1, actors.subject, "email", "marketing")
        .await
        .unwrap());
    database
        .set_privacy_consent(consent(ConsentStatus::Withdrawn))
        .await
        .unwrap();
    assert!(!database
        .communication_allowed(1, actors.subject, "email", "marketing")
        .await
        .unwrap());
    let consent_expiry = client
        .query_one(
            "SELECT EXTRACT(EPOCH FROM now() + interval '1 hour')::BIGINT AS expires_at",
            &[],
        )
        .await
        .unwrap()
        .get::<_, i64>("expires_at");
    database
        .set_privacy_consent(ConsentUpdate {
            universe_id: 1,
            user_id: actors.subject,
            purpose: "marketing".to_string(),
            channel: "push".to_string(),
            status: ConsentStatus::Granted,
            lawful_basis: "consent".to_string(),
            policy_version: "privacy-v1".to_string(),
            proof_digest: Some([9; 32]),
            expires_at_unix: Some(consent_expiry),
            changed_by_user_id: actors.subject,
            actor_type: "user".to_string(),
        })
        .await
        .unwrap();
    let expiring_update = |status| ConsentUpdate {
        universe_id: 1,
        user_id: actors.subject,
        purpose: "marketing".to_string(),
        channel: "push".to_string(),
        status,
        lawful_basis: "consent".to_string(),
        policy_version: "privacy-v1".to_string(),
        proof_digest: None,
        expires_at_unix: Some(consent_expiry),
        changed_by_user_id: actors.subject,
        actor_type: "user".to_string(),
    };
    let concurrent_database = database.clone();
    let (first_writer, second_writer) = tokio::join!(
        database.set_privacy_consent_if_version(expiring_update(ConsentStatus::Denied), 1,),
        concurrent_database
            .set_privacy_consent_if_version(expiring_update(ConsentStatus::Withdrawn), 1,)
    );
    assert_eq!(
        usize::from(first_writer.is_ok()) + usize::from(second_writer.is_ok()),
        1
    );
    assert!(matches!(
        first_writer.as_ref().err().or(second_writer.as_ref().err()),
        Some(PrivacyError::Conflict(_))
    ));
    let consent_rows = database
        .list_privacy_consents_for_owner(1, actors.subject)
        .await
        .unwrap();
    assert_eq!(
        consent_rows
            .iter()
            .find(|consent| consent.channel == "push")
            .unwrap()
            .expires_at_unix,
        Some(consent_expiry)
    );
    assert_eq!(
        consent_rows
            .iter()
            .find(|consent| consent.channel == "push")
            .unwrap()
            .version,
        2
    );
    assert!(matches!(
        database
            .set_communication_preference(CommunicationPreferenceUpdate {
                universe_id: 1,
                user_id: actors.subject,
                channel: "email".to_string(),
                category: "security".to_string(),
                enabled: false,
                changed_by_user_id: actors.subject,
                actor_type: "user".to_string(),
            })
            .await,
        Err(PrivacyError::InvalidInput(
            "essential communications cannot be disabled"
        ))
    ));
    client
        .execute(
            "INSERT INTO privacy_communication_preferences (
                universe_id, user_id, channel, category, enabled
             ) VALUES (1, $1, 'email', 'security', FALSE)",
            &[&actors.subject],
        )
        .await
        .expect("seed a legacy essential preference that predates read-only enforcement");
    let communication_matrix = database
        .communication_preferences_for_owner(1, actors.subject)
        .await
        .unwrap();
    assert_eq!(communication_matrix.len(), 20);
    let email_security = communication_matrix
        .iter()
        .find(|entry| entry.channel == "email" && entry.category == "security")
        .unwrap();
    assert!(email_security.essential);
    assert!(email_security.enabled);
    assert!(email_security.effective_allowed);
    assert!(email_security.explicitly_configured);
    assert!(database
        .communication_allowed(1, actors.subject, "email", "security")
        .await
        .unwrap());
    let email_marketing = communication_matrix
        .iter()
        .find(|entry| entry.channel == "email" && entry.category == "marketing")
        .unwrap();
    assert!(email_marketing.enabled);
    assert!(!email_marketing.effective_allowed);
    assert!(!email_marketing.marketing_consent_current);

    let precedence_subject = client
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES ('PrivacyConsentPrecedence', 'privacy-consent-precedence@example.test',
                     '!test!', 1, FALSE)
             RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get::<_, i32>("id");
    for channel in ["email", "push"] {
        database
            .set_communication_preference(CommunicationPreferenceUpdate {
                universe_id: 1,
                user_id: precedence_subject,
                channel: channel.to_string(),
                category: "marketing".to_string(),
                enabled: true,
                changed_by_user_id: precedence_subject,
                actor_type: "user".to_string(),
            })
            .await
            .unwrap();
    }
    let precedence_consent =
        |channel: &str, status: ConsentStatus, expires_at_unix| ConsentUpdate {
            universe_id: 1,
            user_id: precedence_subject,
            purpose: "marketing".to_string(),
            channel: channel.to_string(),
            status,
            lawful_basis: "consent".to_string(),
            policy_version: "privacy-v1".to_string(),
            proof_digest: (status == ConsentStatus::Granted).then_some([11; 32]),
            expires_at_unix,
            changed_by_user_id: precedence_subject,
            actor_type: "user".to_string(),
        };
    database
        .set_privacy_consent(precedence_consent("all", ConsentStatus::Granted, None))
        .await
        .unwrap();
    database
        .set_privacy_consent(precedence_consent("email", ConsentStatus::Denied, None))
        .await
        .unwrap();
    assert!(!database
        .communication_allowed(1, precedence_subject, "email", "marketing")
        .await
        .unwrap());
    assert!(database
        .communication_allowed(1, precedence_subject, "push", "marketing")
        .await
        .unwrap());

    database
        .set_privacy_consent(precedence_consent("email", ConsentStatus::Granted, None))
        .await
        .unwrap();
    database
        .set_privacy_consent(precedence_consent("all", ConsentStatus::Withdrawn, None))
        .await
        .unwrap();
    assert!(database
        .communication_allowed(1, precedence_subject, "email", "marketing")
        .await
        .unwrap());
    assert!(!database
        .communication_allowed(1, precedence_subject, "push", "marketing")
        .await
        .unwrap());

    let expired_at = client
        .query_one(
            "SELECT EXTRACT(EPOCH FROM now() - interval '1 minute')::BIGINT",
            &[],
        )
        .await
        .unwrap()
        .get::<_, i64>(0);
    database
        .set_privacy_consent(precedence_consent("all", ConsentStatus::Granted, None))
        .await
        .unwrap();
    database
        .set_privacy_consent(precedence_consent(
            "email",
            ConsentStatus::Granted,
            Some(expired_at),
        ))
        .await
        .unwrap();
    let precedence_matrix = database
        .communication_preferences_for_owner(1, precedence_subject)
        .await
        .unwrap();
    assert!(
        !precedence_matrix
            .iter()
            .find(|entry| entry.channel == "email" && entry.category == "marketing")
            .unwrap()
            .marketing_consent_current
    );
    assert!(
        precedence_matrix
            .iter()
            .find(|entry| entry.channel == "push" && entry.category == "marketing")
            .unwrap()
            .marketing_consent_current
    );
    expect_sql_rejected(
        &client,
        "UPDATE privacy_consent_events SET status = 'granted' WHERE id = (
            SELECT MIN(id) FROM privacy_consent_events
         )",
    )
    .await;

    // Only one concurrent worker claims the restriction job. An expired lease
    // is recovered after restart; the stale worker cannot commit side effects.
    let restriction = database
        .create_privacy_request(request_input(
            1,
            actors.subject,
            PrivacyRequestType::Restriction,
            "restriction-restart",
        ))
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO user_sessions (
                user_id, session_token, device_name, ip_address, status, expires_at
             ) VALUES
                ($1, 'subject-session-secret', 'subject-device', '192.0.2.10',
                 'active', now() + interval '1 day'),
                ($2, 'other-session-secret', 'other-tenant-device', '192.0.2.20',
                 'active', now() + interval '1 day')",
            &[&actors.subject, &actors.second_tenant_subject],
        )
        .await
        .unwrap();
    let database_b = database.clone();
    let (claim_a, claim_b) = tokio::join!(
        database.claim_privacy_jobs("worker-a", Some(1), 1, 1),
        database_b.claim_privacy_jobs("worker-b", Some(1), 1, 1)
    );
    let claims_a = claim_a.unwrap();
    let claims_b = claim_b.unwrap();
    assert_eq!(claims_a.len() + claims_b.len(), 1);
    let first_claim = claims_a
        .first()
        .or_else(|| claims_b.first())
        .unwrap()
        .clone();
    assert_eq!(first_claim.request_id, restriction.id);
    sleep(Duration::from_secs(2)).await;
    let recovered = database
        .claim_privacy_jobs("worker-restarted", Some(1), 1, 30)
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, first_claim.id);
    assert_eq!(recovered[0].attempt_count, 2);
    assert!(matches!(
        database
            .complete_privacy_restriction_job(first_claim.id, "worker-a")
            .await,
        Err(PrivacyError::LeaseLost)
    ));
    assert!(database
        .complete_privacy_restriction_job(first_claim.id, "worker-restarted")
        .await
        .unwrap());
    assert_eq!(
        database
            .privacy_auth_guard(1, actors.subject, 0)
            .await
            .unwrap(),
        PrivacyAuthGuard::StaleEpoch
    );
    assert_eq!(
        database
            .privacy_auth_guard(1, actors.subject, 1)
            .await
            .unwrap(),
        PrivacyAuthGuard::Restricted
    );
    assert_eq!(
        client
            .query_one(
                "SELECT status FROM user_sessions WHERE session_token = 'subject-session-secret'",
                &[],
            )
            .await
            .unwrap()
            .get::<_, String>("status"),
        "revoked"
    );
    let restricted_matrix = database
        .communication_preferences_for_owner(1, actors.subject)
        .await
        .unwrap();
    assert!(
        restricted_matrix
            .iter()
            .find(|entry| entry.channel == "email" && entry.category == "security")
            .unwrap()
            .effective_allowed
    );
    let restricted_marketing = restricted_matrix
        .iter()
        .find(|entry| entry.channel == "email" && entry.category == "marketing")
        .unwrap();
    assert!(restricted_marketing.suppressed_by_restriction);
    assert!(!restricted_marketing.effective_allowed);

    // Legal hold blocks erasure. Repeating approval by one administrator is
    // idempotent and cannot satisfy dual control; a second distinct tenant
    // administrator is required.
    let erasure = database
        .create_privacy_request(request_input(
            1,
            actors.subject,
            PrivacyRequestType::Erasure,
            "dual-control-erasure",
        ))
        .await
        .unwrap();
    let decision = |admin_user_id, decision, reason: &str| PrivacyAdminDecisionInput {
        universe_id: 1,
        request_id: erasure.id,
        admin_user_id,
        decision,
        reason_code: reason.to_string(),
    };
    database
        .record_privacy_admin_decision(decision(
            actors.admin_one,
            PrivacyAdminDecision::ApplyLegalHold,
            "litigation_hold",
        ))
        .await
        .unwrap();
    assert!(matches!(
        database
            .record_privacy_admin_decision(decision(
                actors.admin_two,
                PrivacyAdminDecision::Approve,
                "approve_erasure"
            ))
            .await,
        Err(PrivacyError::LegalHold)
    ));
    database
        .record_privacy_admin_decision(decision(
            actors.admin_two,
            PrivacyAdminDecision::ReleaseLegalHold,
            "hold_released",
        ))
        .await
        .unwrap();
    let first_approval = database
        .record_privacy_admin_decision(decision(
            actors.admin_one,
            PrivacyAdminDecision::Approve,
            "approve_erasure",
        ))
        .await
        .unwrap();
    assert_eq!(first_approval.status, PrivacyRequestStatus::InReview);
    // PRV-015: the same decision again changes nothing and says so.
    assert!(matches!(
        database
            .record_privacy_admin_decision(decision(
                actors.admin_one,
                PrivacyAdminDecision::Approve,
                "approve_erasure",
            ))
            .await,
        Err(PrivacyError::Conflict(_))
    ));
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(DISTINCT admin_user_id)::BIGINT AS count
                 FROM privacy_admin_decisions
                 WHERE request_id = $1 AND decision = 'approve'",
                &[&erasure.id],
            )
            .await
            .unwrap()
            .get::<_, i64>("count"),
        1
    );
    let queued_erasure = database
        .record_privacy_admin_decision(decision(
            actors.admin_two,
            PrivacyAdminDecision::Approve,
            "approve_erasure",
        ))
        .await
        .unwrap();
    assert_eq!(queued_erasure.status, PrivacyRequestStatus::Queued);
    assert!(database
        .record_privacy_admin_decision(PrivacyAdminDecisionInput {
            universe_id: 1,
            request_id: erasure.id,
            admin_user_id: actors.second_tenant_admin,
            decision: PrivacyAdminDecision::Approve,
            reason_code: "cross_tenant_admin".to_string(),
        })
        .await
        .is_err());
    let erasure_job = database
        .claim_privacy_jobs("erasure-worker", Some(1), 1, 30)
        .await
        .unwrap();
    assert_eq!(erasure_job.len(), 1);
    assert_eq!(erasure_job[0].request_id, erasure.id);
    database
        .cancel_privacy_request(
            1,
            actors.subject,
            erasure.id,
            "test_preserve_export_subject",
        )
        .await
        .unwrap();
    assert!(matches!(
        database
            .complete_privacy_erasure_job(
                erasure_job[0].id,
                "erasure-worker",
                &CommunicationEvidenceKey::new(vec![90; 32]).unwrap(),
            )
            .await,
        Err(PrivacyError::LeaseLost)
    ));

    // The subject-access snapshot includes durable gameplay/account categories
    // while omitting password/session/reset/export secrets and other tenants.
    client
        .execute(
            "INSERT INTO planets (
                user_id, universe_id, name, galaxy, system, position, metal, crystal, deuterium
             ) VALUES ($1, 1, 'Privacy Prime', 7, 7, 7, 1234, 567, 89)",
            &[&actors.subject],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO research (user_id, energy_technology) VALUES ($1, 3)
             ON CONFLICT (user_id) DO UPDATE SET energy_technology = 3",
            &[&actors.subject],
        )
        .await
        .unwrap();
    seed_extended_export_inventory(&client, actors).await;
    let export_two = database
        .create_privacy_request(request_input(
            1,
            actors.subject,
            PrivacyRequestType::Export,
            "secure-export-delivery",
        ))
        .await
        .unwrap();
    let export_job = database
        .claim_privacy_jobs("export-worker", Some(1), 1, 30)
        .await
        .unwrap();
    assert_eq!(export_job.len(), 1);
    assert_eq!(export_job[0].request_id, export_two.id);
    let snapshot = database
        .privacy_export_snapshot(1, actors.subject)
        .await
        .unwrap();
    let snapshot_text = serde_json::to_string(&snapshot).unwrap();
    assert_eq!(
        snapshot["summary"].as_array().unwrap().len(),
        DATA_INVENTORY
            .iter()
            .filter(|table| table.export_sql().is_some())
            .count()
    );
    assert_eq!(snapshot["planets"][0]["metal"], 1234);
    assert_eq!(snapshot["research"][0]["energy_technology"], 3);
    for key in [
        "privateConversations",
        "privateMessages",
        "allianceChat",
        "allianceMessages",
        "allianceMemberships",
        "badges",
        "rewards",
        "chatRestrictions",
        "accountBlocks",
        "enhancedPurchases",
        "adminAudit",
    ] {
        assert!(
            snapshot[key]
                .as_array()
                .is_some_and(|rows| !rows.is_empty()),
            "full-schema export source {key} was not populated"
        );
    }
    for section in snapshot.as_object().unwrap().values() {
        assert_export_field_denylist(section);
    }
    assert!(snapshot_text.contains("subject-device"));
    assert!(snapshot_text.contains("subject-private-message"));
    assert!(snapshot_text.contains("received-private-message"));
    assert!(snapshot_text.contains("subject-alliance-chat"));
    assert!(snapshot_text.contains("subject-alliance-message"));
    assert!(snapshot_text.contains("subject-badge-description"));
    assert!(snapshot_text.contains("subject-reward-description"));
    assert!(snapshot_text.contains("subject-chat-restriction"));
    assert!(snapshot_text.contains("subject-account-warning"));
    assert!(snapshot_text.contains("subject-enhanced-purchase"));
    assert!(snapshot_text.contains("subject-user-audit"));
    assert!(!snapshot_text.contains("other-tenant-device"));
    assert!(!snapshot_text.contains("other-tenant-private-message"));
    assert!(!snapshot_text.contains("other-tenant-purchase"));
    assert!(!snapshot_text.contains("numeric-resource-collision"));
    assert!(!snapshot_text.contains("subject-session-secret"));
    assert!(!snapshot_text.contains("nested-message-secret"));
    assert!(!snapshot_text.contains("nested-audit-secret"));
    assert!(!snapshot_text.contains("admin-audit-secret"));
    assert!(!snapshot_text.contains("alliance-admin-secret"));
    assert!(!snapshot_text.contains("alliance-application-secret"));
    assert!(!snapshot_text.contains("account-block-admin-secret"));
    assert!(!snapshot_text.contains("payment-intent-secret"));
    assert!(!snapshot_text.contains("payment-charge-secret"));
    assert!(!snapshot_text.contains("password_hash"));
    assert!(!snapshot_text.contains("verification_token"));
    assert!(!snapshot_text.contains("reset_token"));
    assert!(!snapshot_text.contains("download_token_digest"));
    database
        .complete_privacy_export_job(
            export_job[0].id,
            "export-worker",
            PreparedExportArtifact {
                ciphertext: vec![9, 8, 7, 6],
                encryption_key_id: "export-key-v1".to_string(),
                encryption_nonce: [2; 12],
                plaintext_sha256: [6; 32],
                plaintext_size: snapshot_text.len() as i64,
                expires_in_seconds: 3600,
            },
        )
        .await
        .unwrap();
    let grant = database
        .issue_export_delivery(1, actors.subject, export_two.id, 600)
        .await
        .unwrap();
    let stored_digest: Vec<u8> = client
        .query_one(
            "SELECT download_token_digest FROM privacy_export_artifacts
             WHERE request_id = $1",
            &[&export_two.id],
        )
        .await
        .unwrap()
        .get("download_token_digest");
    assert_eq!(stored_digest.len(), 32);
    assert_ne!(stored_digest, grant.token.as_bytes());
    assert!(matches!(
        database
            .prepare_export_delivery(1, actors.subject, export_two.id, "wrong-token")
            .await,
        Err(PrivacyError::DeliveryDenied)
    ));
    let download = database
        .prepare_export_delivery(1, actors.subject, export_two.id, &grant.token)
        .await
        .unwrap();
    assert_eq!(download.ciphertext, vec![9, 8, 7, 6]);
    // A caller-side decrypt/integrity failure deliberately does not finalize.
    // The same grant remains retryable until successful response preparation.
    let retry_after_decrypt_failure = database
        .prepare_export_delivery(1, actors.subject, export_two.id, &grant.token)
        .await
        .unwrap();
    assert_eq!(retry_after_decrypt_failure.ciphertext, vec![9, 8, 7, 6]);
    let first_finalize =
        database.finalize_export_delivery(1, actors.subject, export_two.id, &grant.token);
    let second_finalize =
        database.finalize_export_delivery(1, actors.subject, export_two.id, &grant.token);
    let (first_finalize, second_finalize) = tokio::join!(first_finalize, second_finalize);
    assert_eq!(
        usize::from(first_finalize.is_ok()) + usize::from(second_finalize.is_ok()),
        1,
        "exactly one concurrent delivery may consume the token"
    );
    assert!(matches!(
        database
            .prepare_export_delivery(1, actors.subject, export_two.id, &grant.token)
            .await,
        Err(PrivacyError::DeliveryDenied)
    ));

    // A disposable trigger supplies a real PostgreSQL interleaving barrier:
    // cancellation/legal-hold owns the request row lock while the already-
    // claimed worker attempts completion. Every code path must lock request
    // before outbox, so the worker wakes without deadlocking and observes its
    // atomically invalidated lease before it can apply any side effect.
    client
        .batch_execute(
            "CREATE OR REPLACE FUNCTION privacy_test_lifecycle_barrier()
             RETURNS TRIGGER AS $$
             BEGIN
                 IF OLD.status = 'processing'
                    AND NEW.status IN ('queued', 'blocked_legal_hold') THEN
                     PERFORM pg_advisory_xact_lock(918273645);
                 END IF;
                 RETURN NEW;
             END;
             $$ LANGUAGE plpgsql;
             CREATE TRIGGER zz_privacy_test_lifecycle_barrier
             BEFORE UPDATE ON gdpr_requests
             FOR EACH ROW EXECUTE FUNCTION privacy_test_lifecycle_barrier();",
        )
        .await
        .unwrap();
    let mut barrier_subjects = Vec::new();
    for index in 0..6 {
        let username = format!("PrivacyBarrierSubject{index}");
        let email = format!("privacy-barrier-{index}@example.test");
        let subject = client
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
                 VALUES ($1, $2, '!test!', 1, FALSE) RETURNING id",
                &[&username, &email],
            )
            .await
            .unwrap()
            .get::<_, i32>("id");
        barrier_subjects.push(subject);
    }

    for (index, effect) in [
        ClaimedEffect::Export,
        ClaimedEffect::Restriction,
        ClaimedEffect::Erasure,
    ]
    .into_iter()
    .enumerate()
    {
        let subject = barrier_subjects[index];
        let worker = format!("cancel-barrier-{}-worker", effect.slug());
        let (request_id, job_id) = create_and_claim_effect(
            &database,
            actors,
            subject,
            effect,
            &format!("cancel-barrier-{}", effect.slug()),
            &worker,
        )
        .await;
        client
            .query_one("SELECT pg_advisory_lock(918273645)", &[])
            .await
            .unwrap();
        let cancel_database = database.clone();
        let cancel = tokio::spawn(async move {
            cancel_database
                .cancel_privacy_request(1, subject, request_id, "barrier_user_cancel")
                .await
        });
        wait_for_lifecycle_barrier(&client).await;
        let worker_database = database.clone();
        let worker_id = worker.clone();
        let completion = tokio::spawn(async move {
            complete_claimed_effect(&worker_database, effect, job_id, &worker_id).await
        });
        wait_for_worker_request_lock(&client).await;
        assert!(client
            .query_one("SELECT pg_advisory_unlock(918273645)", &[])
            .await
            .unwrap()
            .get::<_, bool>(0));
        let (cancelled, completed) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(cancel, completion)
        })
        .await
        .expect("cancel/worker interleaving must not deadlock");
        assert_eq!(
            cancelled.unwrap().unwrap().status,
            PrivacyRequestStatus::Cancelled
        );
        assert!(matches!(completed.unwrap(), Err(PrivacyError::LeaseLost)));
        let state = client
            .query_one(
                "SELECT request.status AS request_status,
                    outbox.status AS outbox_status,
                    users.privacy_restriction_active,
                    users.privacy_erasure_pending,
                    EXISTS (SELECT 1 FROM privacy_export_artifacts
                            WHERE request_id = request.id) AS artifact_exists
                 FROM gdpr_requests AS request
                 JOIN privacy_outbox AS outbox ON outbox.request_id = request.id
                 JOIN users ON users.universe_id = request.universe_id
                           AND users.id = request.user_id
                 WHERE request.id = $1",
                &[&request_id],
            )
            .await
            .unwrap();
        assert_eq!(state.get::<_, String>("request_status"), "cancelled");
        assert_eq!(state.get::<_, String>("outbox_status"), "cancelled");
        assert!(!state.get::<_, bool>("privacy_restriction_active"));
        assert!(!state.get::<_, bool>("privacy_erasure_pending"));
        assert!(!state.get::<_, bool>("artifact_exists"));
    }

    for (offset, effect) in [
        ClaimedEffect::Export,
        ClaimedEffect::Restriction,
        ClaimedEffect::Erasure,
    ]
    .into_iter()
    .enumerate()
    {
        let subject = barrier_subjects[offset + 3];
        let worker = format!("hold-barrier-{}-worker", effect.slug());
        let (request_id, job_id) = create_and_claim_effect(
            &database,
            actors,
            subject,
            effect,
            &format!("hold-barrier-{}", effect.slug()),
            &worker,
        )
        .await;
        client
            .query_one("SELECT pg_advisory_lock(918273645)", &[])
            .await
            .unwrap();
        let hold_database = database.clone();
        let hold = tokio::spawn(async move {
            hold_database
                .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                    universe_id: 1,
                    request_id,
                    admin_user_id: actors.admin_one,
                    decision: PrivacyAdminDecision::ApplyLegalHold,
                    reason_code: "barrier_legal_hold".to_string(),
                })
                .await
        });
        wait_for_lifecycle_barrier(&client).await;
        let worker_database = database.clone();
        let worker_id = worker.clone();
        let completion = tokio::spawn(async move {
            complete_claimed_effect(&worker_database, effect, job_id, &worker_id).await
        });
        wait_for_worker_request_lock(&client).await;
        assert!(client
            .query_one("SELECT pg_advisory_unlock(918273645)", &[])
            .await
            .unwrap()
            .get::<_, bool>(0));
        let (held, completed) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(hold, completion)
        })
        .await
        .expect("legal-hold/worker interleaving must not deadlock");
        assert_eq!(
            held.unwrap().unwrap().status,
            PrivacyRequestStatus::BlockedLegalHold
        );
        assert!(matches!(completed.unwrap(), Err(PrivacyError::LeaseLost)));
        let state = client
            .query_one(
                "SELECT request.status AS request_status,
                    request.legal_hold_active,
                    outbox.status AS outbox_status,
                    outbox.lease_owner IS NULL AS lease_cleared,
                    users.privacy_restriction_active,
                    users.privacy_erasure_pending,
                    EXISTS (SELECT 1 FROM privacy_export_artifacts
                            WHERE request_id = request.id) AS artifact_exists
                 FROM gdpr_requests AS request
                 JOIN privacy_outbox AS outbox ON outbox.request_id = request.id
                 JOIN users ON users.universe_id = request.universe_id
                           AND users.id = request.user_id
                 WHERE request.id = $1",
                &[&request_id],
            )
            .await
            .unwrap();
        assert_eq!(
            state.get::<_, String>("request_status"),
            "blocked_legal_hold"
        );
        assert!(state.get::<_, bool>("legal_hold_active"));
        assert_eq!(state.get::<_, String>("outbox_status"), "retry");
        assert!(state.get::<_, bool>("lease_cleared"));
        assert!(!state.get::<_, bool>("privacy_restriction_active"));
        assert!(!state.get::<_, bool>("privacy_erasure_pending"));
        assert!(!state.get::<_, bool>("artifact_exists"));
    }
    client
        .batch_execute(
            "DROP TRIGGER zz_privacy_test_lifecycle_barrier ON gdpr_requests;
             DROP FUNCTION privacy_test_lifecycle_barrier();",
        )
        .await
        .unwrap();

    // Retention scrubs expired encrypted content but preserves a request under
    // legal hold. The redaction itself is immutable lifecycle evidence.
    let terminal_payload = database
        .create_privacy_request(encrypted_request_input(
            actors.subject,
            "terminal-encrypted-correction",
        ))
        .await
        .unwrap();
    database
        .record_privacy_admin_decision(PrivacyAdminDecisionInput {
            universe_id: 1,
            request_id: terminal_payload.id,
            admin_user_id: actors.admin_one,
            decision: PrivacyAdminDecision::Approve,
            reason_code: "correction_approved".to_string(),
        })
        .await
        .unwrap();
    let correction_jobs = database
        .claim_privacy_jobs("retention-correction-worker", Some(1), 25, 30)
        .await
        .unwrap();
    let correction_job = correction_jobs
        .iter()
        .find(|job| job.request_id == terminal_payload.id)
        .expect("approved correction queued for its executor");
    database
        .complete_privacy_correction_job(
            correction_job.id,
            "retention-correction-worker",
            PrivacyCorrectionPatch {
                username: Some("PrivacyRetainedSubject".to_string()),
                email: None,
                phone_number: None,
            },
            &CommunicationEvidenceKey::new(vec![91; 32]).unwrap(),
        )
        .await
        .unwrap();
    let held_payload = database
        .create_privacy_request(encrypted_request_input(
            actors.subject,
            "held-encrypted-correction",
        ))
        .await
        .unwrap();
    database
        .record_privacy_admin_decision(PrivacyAdminDecisionInput {
            universe_id: 1,
            request_id: held_payload.id,
            admin_user_id: actors.admin_one,
            decision: PrivacyAdminDecision::ApplyLegalHold,
            reason_code: "regulatory_hold".to_string(),
        })
        .await
        .unwrap();
    client
        .execute(
            "UPDATE gdpr_requests
             SET retention_until = now() - interval '1 day',
                 request_payload_ciphertext = CASE WHEN id = $1
                    THEN decode(repeat('07', 32), 'hex')
                    ELSE request_payload_ciphertext END,
                 payload_key_id = CASE WHEN id = $1
                    THEN 'v1:legacy-retained' ELSE payload_key_id END,
                 payload_nonce = CASE WHEN id = $1
                    THEN decode(repeat('04', 12), 'hex') ELSE payload_nonce END,
                 payload_sha256 = CASE WHEN id = $1
                    THEN decode(repeat('05', 32), 'hex') ELSE payload_sha256 END
             WHERE id IN ($1, $2)",
            &[&terminal_payload.id, &held_payload.id],
        )
        .await
        .unwrap();
    client
        .execute(
            "UPDATE privacy_export_artifacts
             SET expires_at = now() - interval '1 day'
             WHERE request_id = $1",
            &[&export_two.id],
        )
        .await
        .unwrap();
    let retention = database.purge_privacy_retention(1).await.unwrap();
    assert_eq!(retention.artifacts_purged, 1);
    assert_eq!(retention.request_payloads_redacted, 1);
    let payloads = client
        .query(
            "SELECT id, request_payload_ciphertext IS NOT NULL AS retained
             FROM gdpr_requests WHERE id IN ($1, $2) ORDER BY id",
            &[&terminal_payload.id, &held_payload.id],
        )
        .await
        .unwrap();
    assert!(!payloads
        .iter()
        .find(|row| row.get::<_, i32>("id") == terminal_payload.id)
        .unwrap()
        .get::<_, bool>("retained"));
    assert!(payloads
        .iter()
        .find(|row| row.get::<_, i32>("id") == held_payload.id)
        .unwrap()
        .get::<_, bool>("retained"));
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(*)::BIGINT AS count FROM privacy_request_events
                 WHERE request_id = $1 AND event_type = 'payload_redacted'",
                &[&terminal_payload.id],
            )
            .await
            .unwrap()
            .get::<_, i64>("count"),
        1
    );

    // Destructive retention and its immutable run record are one transaction:
    // an audit insert failure must leave the encrypted artifact untouched.
    client
        .execute(
            "UPDATE privacy_export_artifacts
             SET ciphertext = decode('01020304', 'hex'),
                 encryption_key_id = 'v1:rollback-test',
                 encryption_nonce = decode('010101010101010101010101', 'hex'),
                 plaintext_sha256 = decode(repeat('02', 32), 'hex'),
                 expires_at = now() - interval '1 day', purged_at = NULL
             WHERE request_id = $1",
            &[&export_two.id],
        )
        .await
        .unwrap();
    let retention_runs_before: i64 = client
        .query_one("SELECT COUNT(*)::BIGINT FROM privacy_retention_runs", &[])
        .await
        .unwrap()
        .get(0);
    client
        .batch_execute(
            "CREATE OR REPLACE FUNCTION privacy_test_reject_retention_audit()
             RETURNS TRIGGER AS $$
             BEGIN
                 RAISE EXCEPTION 'forced retention audit failure';
             END;
             $$ LANGUAGE plpgsql;
             CREATE TRIGGER zz_privacy_test_reject_retention_audit
             BEFORE INSERT ON privacy_retention_runs
             FOR EACH ROW EXECUTE FUNCTION privacy_test_reject_retention_audit();",
        )
        .await
        .unwrap();
    assert!(matches!(
        database.purge_privacy_retention(1).await,
        Err(PrivacyError::Database(_))
    ));
    let rollback_state = client
        .query_one(
            "SELECT ciphertext IS NOT NULL AS ciphertext_retained,
                    purged_at IS NULL AS not_purged,
                    (SELECT COUNT(*)::BIGINT FROM privacy_retention_runs) AS run_count
             FROM privacy_export_artifacts WHERE request_id = $1",
            &[&export_two.id],
        )
        .await
        .unwrap();
    assert!(rollback_state.get::<_, bool>("ciphertext_retained"));
    assert!(rollback_state.get::<_, bool>("not_purged"));
    assert_eq!(
        rollback_state.get::<_, i64>("run_count"),
        retention_runs_before
    );
    client
        .batch_execute(
            "DROP TRIGGER zz_privacy_test_reject_retention_audit ON privacy_retention_runs;
             DROP FUNCTION privacy_test_reject_retention_audit();",
        )
        .await
        .unwrap();
    expect_sql_rejected(
        &client,
        "DELETE FROM privacy_request_events WHERE id = (
            SELECT MIN(id) FROM privacy_request_events
         )",
    )
    .await;
}

struct HoldActors {
    subject: i32,
    admin_one: i32,
    admin_two: i32,
}

async fn seed_hold_actors(client: &Client) -> HoldActors {
    let rows = client
        .query(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES
                ('HoldSubject', 'hold-subject@example.test', '!test!', 1, FALSE),
                ('HoldAdminOne', 'hold-admin-one@example.test', '!test!', 1, TRUE),
                ('HoldAdminTwo', 'hold-admin-two@example.test', '!test!', 1, TRUE)
             RETURNING id",
            &[],
        )
        .await
        .unwrap();
    // Before step 138 the flag made an administrator, and that step converts it.
    // Since then only a role does.
    let has_roles: bool = client
        .query_one(
            "SELECT to_regclass('public.staff_role_grants') IS NOT NULL",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    if has_roles {
        for admin in [1, 2] {
            platform_testkit::grant_staff_role(client, rows[admin].get("id"), "superadmin").await;
        }
    }
    HoldActors {
        subject: rows[0].get("id"),
        admin_one: rows[1].get("id"),
        admin_two: rows[2].get("id"),
    }
}

async fn decide(
    database: &Database,
    request_id: i32,
    admin_user_id: i32,
    decision: PrivacyAdminDecision,
) -> Result<platform_db::PrivacyRequestRow, PrivacyError> {
    database
        .record_privacy_admin_decision(PrivacyAdminDecisionInput {
            universe_id: 1,
            request_id,
            admin_user_id,
            decision,
            reason_code: "hold_cycle_test".to_string(),
        })
        .await
}

async fn queue_approved_erasure(database: &Database, actors: &HoldActors, key: &str) -> i32 {
    let request = database
        .create_privacy_request(request_input(
            1,
            actors.subject,
            PrivacyRequestType::Erasure,
            key,
        ))
        .await
        .unwrap();
    for admin in [actors.admin_one, actors.admin_two] {
        decide(database, request.id, admin, PrivacyAdminDecision::Approve)
            .await
            .unwrap();
    }
    request.id
}

async fn subject_erased(client: &Client, user_id: i32) -> bool {
    client
        .query_one(
            "SELECT privacy_erased_at IS NOT NULL FROM users WHERE id = $1",
            &[&user_id],
        )
        .await
        .unwrap()
        .get(0)
}

/// PRV-2: the second hold by one admin used to be dropped by a unique key while
/// the call returned success, so a worker went on to erase the account.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_legal_hold_by_the_same_admin_stops_a_claimed_erasure() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let request_id = queue_approved_erasure(&database, &actors, "hold-cycle-erasure").await;
    let evidence_key = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();

    for cycle in 1..=3 {
        let claimed = database
            .claim_privacy_jobs("hold-cycle-worker", Some(1), 1, 30)
            .await
            .unwrap();
        assert_eq!(claimed.len(), 1, "cycle {cycle}: the erasure is claimable");

        let held = decide(
            &database,
            request_id,
            actors.admin_one,
            PrivacyAdminDecision::ApplyLegalHold,
        )
        .await
        .unwrap();
        assert!(held.legal_hold_active, "cycle {cycle}: the hold is active");
        assert_eq!(held.status, PrivacyRequestStatus::BlockedLegalHold);

        assert!(matches!(
            database
                .complete_privacy_erasure_job(claimed[0].id, "hold-cycle-worker", &evidence_key)
                .await,
            Err(PrivacyError::LeaseLost | PrivacyError::LegalHold)
        ));
        assert!(!subject_erased(&client, actors.subject).await);
        assert!(database
            .claim_privacy_jobs("hold-cycle-worker", Some(1), 1, 30)
            .await
            .unwrap()
            .is_empty());

        let released = decide(
            &database,
            request_id,
            actors.admin_one,
            PrivacyAdminDecision::ReleaseLegalHold,
        )
        .await
        .unwrap();
        assert!(!released.legal_hold_active);
        assert_eq!(released.status, PrivacyRequestStatus::Queued);
    }

    let holds: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM privacy_admin_decisions
             WHERE request_id = $1 AND decision = 'apply_legal_hold'",
            &[&request_id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(holds, 3, "every hold leaves its own evidence");
}

/// PRV-015: a decision that changes nothing is a conflict, not a success.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn decisions_that_change_nothing_are_conflicts() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let request = database
        .create_privacy_request(request_input(
            1,
            actors.subject,
            PrivacyRequestType::Erasure,
            "no-op-decisions",
        ))
        .await
        .unwrap();

    decide(
        &database,
        request.id,
        actors.admin_one,
        PrivacyAdminDecision::Approve,
    )
    .await
    .unwrap();
    assert!(matches!(
        decide(
            &database,
            request.id,
            actors.admin_one,
            PrivacyAdminDecision::Approve
        )
        .await,
        Err(PrivacyError::Conflict(_))
    ));
    assert!(matches!(
        decide(
            &database,
            request.id,
            actors.admin_one,
            PrivacyAdminDecision::ReleaseLegalHold
        )
        .await,
        Err(PrivacyError::Conflict(_))
    ));
    decide(
        &database,
        request.id,
        actors.admin_one,
        PrivacyAdminDecision::ApplyLegalHold,
    )
    .await
    .unwrap();
    for admin in [actors.admin_one, actors.admin_two] {
        assert!(matches!(
            decide(
                &database,
                request.id,
                admin,
                PrivacyAdminDecision::ApplyLegalHold
            )
            .await,
            Err(PrivacyError::LegalHold | PrivacyError::Conflict(_))
        ));
    }
}

/// PRV-014: a hold covers the account. One placed on another request of the
/// same player also stops an erasure that a worker has already claimed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hold_on_any_request_of_the_account_stops_a_claimed_erasure() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let evidence_key = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
    let correction = database
        .create_privacy_request(encrypted_request_input(actors.subject, "held-correction"))
        .await
        .unwrap();
    let erasure_id = queue_approved_erasure(&database, &actors, "account-hold-erasure").await;
    let claimed = database
        .claim_privacy_jobs("account-hold-worker", Some(1), 1, 60)
        .await
        .unwrap();
    assert_eq!(claimed[0].request_id, erasure_id);

    decide(
        &database,
        correction.id,
        actors.admin_one,
        PrivacyAdminDecision::ApplyLegalHold,
    )
    .await
    .unwrap();
    assert!(matches!(
        database
            .complete_privacy_erasure_job(claimed[0].id, "account-hold-worker", &evidence_key)
            .await,
        Err(PrivacyError::LegalHold)
    ));
    assert!(!subject_erased(&client, actors.subject).await);
}

/// Both orders of a hold and an erasure that meet at the account row, with the
/// real functions: whoever takes the lock first decides, and the other is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hold_and_an_erasure_racing_for_one_account_never_both_succeed() {
    for hold_first in [true, false] {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = db.database();
        let actors = seed_hold_actors(&client).await;
        let correction = database
            .create_privacy_request(encrypted_request_input(actors.subject, "raced-correction"))
            .await
            .unwrap();
        queue_approved_erasure(&database, &actors, "raced-erasure").await;
        let job_id = database
            .claim_privacy_jobs("race-worker", Some(1), 1, 60)
            .await
            .unwrap()[0]
            .id;

        let mut gate = db.client().await;
        let gate = gate.transaction().await.unwrap();
        gate.query_one(
            "SELECT id FROM users WHERE id = $1 FOR UPDATE",
            &[&actors.subject],
        )
        .await
        .unwrap();
        let hold = |database: Database| {
            tokio::spawn(async move {
                decide(
                    &database,
                    correction.id,
                    actors.admin_one,
                    PrivacyAdminDecision::ApplyLegalHold,
                )
                .await
            })
        };
        let erase = |database: Database| {
            tokio::spawn(async move {
                database
                    .complete_privacy_erasure_job(
                        job_id,
                        "race-worker",
                        &CommunicationEvidenceKey::new(vec![90; 32]).unwrap(),
                    )
                    .await
            })
        };
        let (held, erased) = if hold_first {
            let held = hold(database.clone());
            wait_for_account_lock(&client, 1).await;
            let erased = erase(database.clone());
            wait_for_account_lock(&client, 2).await;
            (held, erased)
        } else {
            let erased = erase(database.clone());
            wait_for_account_lock(&client, 1).await;
            let held = hold(database.clone());
            wait_for_account_lock(&client, 2).await;
            (held, erased)
        };
        gate.commit().await.unwrap();
        let (held, erased) = tokio::time::timeout(Duration::from_secs(20), async {
            (held.await.unwrap(), erased.await.unwrap())
        })
        .await
        .expect("hold and erasure must not deadlock");

        if hold_first {
            assert!(held.unwrap().legal_hold_active);
            assert!(matches!(erased, Err(PrivacyError::LegalHold)));
        } else {
            assert!(!erased.unwrap().already_completed);
            assert!(matches!(held, Err(PrivacyError::Conflict(_))), "{held:?}");
        }
        assert_eq!(subject_erased(&client, actors.subject).await, !hold_first);
    }
}

async fn wait_for_account_lock(client: &Client, waiting: i64) {
    for _ in 0..500 {
        let blocked: i64 = client
            .query_one(
                "SELECT COUNT(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'
                   AND (query LIKE '%FROM users%' OR query LIKE '%FROM gdpr_requests%')",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        if blocked >= waiting {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("{waiting} sessions did not reach the locks of the account");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restriction_is_released_by_another_admin_with_an_audit_trail() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let by_admin = |admin: i32| PrivacyRestrictionReleaseActor::Admin { user_id: admin };

    assert!(matches!(
        database
            .release_privacy_restriction(1, actors.subject, by_admin(actors.admin_one), "ticket")
            .await,
        Err(PrivacyError::Conflict("no restriction is active"))
    ));
    for round in ["first", "second"] {
        let request = database
            .create_privacy_request(request_input(
                1,
                actors.subject,
                PrivacyRequestType::Restriction,
                &format!("restriction-{round}"),
            ))
            .await
            .unwrap();
        let jobs = database
            .claim_privacy_jobs("restriction-worker", Some(1), 1, 30)
            .await
            .unwrap();
        database
            .complete_privacy_restriction_job(jobs[0].id, "restriction-worker")
            .await
            .unwrap();
        let state = database
            .privacy_restriction_state(1, actors.subject)
            .await
            .unwrap();
        assert!(state.active && state.release_allowed);
        assert!(state.restricted_at_unix.is_some());
        assert_eq!(state.events[0].request_id, Some(request.id));
        assert!(matches!(
            database
                .create_privacy_request(request_input(
                    1,
                    actors.subject,
                    PrivacyRequestType::Restriction,
                    &format!("restriction-{round}-again"),
                ))
                .await,
            Err(PrivacyError::Conflict("a restriction is already active"))
        ));

        // Neither the subject posing as an admin nor another tenant's id works.
        assert!(matches!(
            database
                .release_privacy_restriction(1, actors.subject, by_admin(actors.subject), "ticket")
                .await,
            Err(PrivacyError::Forbidden)
        ));
        assert!(database
            .release_privacy_restriction(2, actors.subject, by_admin(actors.admin_one), "ticket")
            .await
            .is_err());

        let released = database
            .release_privacy_restriction(1, actors.subject, by_admin(actors.admin_one), "ticket")
            .await
            .unwrap();
        assert!(!released.active);
        assert_eq!(released.restricted_at_unix, None);
        assert_eq!(released.events[0].action, "released");
        assert_eq!(released.events[0].actor_user_id, Some(actors.admin_one));
        assert_eq!(released.events[0].reason_code, "ticket");
    }
    assert_eq!(
        database
            .privacy_restriction_state(1, actors.subject)
            .await
            .unwrap()
            .events
            .len(),
        4
    );
    expect_sql_rejected(&client, "DELETE FROM privacy_restriction_events").await;

    // An erased account keeps its restriction for good.
    queue_approved_erasure(&database, &actors, "erase-restricted").await;
    let jobs = database
        .claim_privacy_jobs("restriction-worker", Some(1), 1, 30)
        .await
        .unwrap();
    database
        .complete_privacy_erasure_job(
            jobs[0].id,
            "restriction-worker",
            &CommunicationEvidenceKey::new(vec![90; 32]).unwrap(),
        )
        .await
        .unwrap();
    assert!(
        !database
            .privacy_restriction_state(1, actors.subject)
            .await
            .unwrap()
            .release_allowed
    );
    assert!(matches!(
        database
            .release_privacy_restriction(1, actors.subject, by_admin(actors.admin_one), "ticket")
            .await,
        Err(PrivacyError::Conflict(_))
    ));
}

async fn retained_for_months(client: &Client, request_id: i32, from: &str, months: i32) -> bool {
    client
        .query_one(
            &format!(
                "SELECT retention_until = {from} + make_interval(months => $2)
                 FROM gdpr_requests WHERE id = $1"
            ),
            &[&request_id, &months],
        )
        .await
        .unwrap()
        .get(0)
}

/// RET-001, RET-005: six months, from creation and then from closing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn evidence_of_new_requests_is_kept_for_the_configured_months() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let create = |key: &'static str| {
        let input = request_input(1, actors.subject, PrivacyRequestType::Erasure, key);
        let database = database.clone();
        async move { database.create_privacy_request(input).await.unwrap() }
    };

    let settings = database.privacy_retention_settings(1).await.unwrap();
    assert_eq!(settings.evidence_retention_months, 6);
    assert_eq!(settings.changed_by_admin_id, None);
    let first = create("retention-default").await;
    assert!(retained_for_months(&client, first.id, "requested_at", 6).await);

    for refused in [0, 7, 72] {
        assert!(matches!(
            database
                .set_privacy_evidence_retention(1, actors.admin_one, refused, None, "policy")
                .await,
            Err(PrivacyError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        database
            .set_privacy_evidence_retention(1, actors.subject, 3, None, "policy")
            .await,
        Err(PrivacyError::Forbidden)
    ));
    let changed = database
        .set_privacy_evidence_retention(1, actors.admin_one, 3, None, "policy")
        .await
        .unwrap();
    assert_eq!(changed.evidence_retention_months, 3);
    assert_eq!(changed.changed_by_admin_id, Some(actors.admin_one));
    assert!(matches!(
        database
            .set_privacy_evidence_retention(1, actors.admin_one, 3, None, "policy")
            .await,
        Err(PrivacyError::Conflict(_))
    ));

    // An earlier request keeps the period it was created with.
    database
        .cancel_privacy_request(1, actors.subject, first.id, "changed_mind")
        .await
        .unwrap();
    assert!(retained_for_months(&client, first.id, "cancelled_at", 6).await);
    let second = create("retention-changed").await;
    assert!(retained_for_months(&client, second.id, "requested_at", 3).await);
}

/// PRV-018: one month to answer without a setting, fixed when the request is made.
/// What is past it is marked and counted for the alert, until somebody answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_have_a_due_date_and_say_when_it_is_past() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let create = |request_type, key: &'static str| {
        let input = request_input(1, actors.subject, request_type, key);
        let database = database.clone();
        async move { database.create_privacy_request(input).await.unwrap() }
    };
    let queue = || async {
        database
            .list_privacy_requests_for_admin(platform_db::PrivacyAdminRequestFilter {
                universes: Some(vec![1]),
                request_type: None,
                status: None,
                user_id: None,
                before_request_id: None,
                limit: 10,
            })
            .await
            .unwrap()
    };
    let overdue = || async {
        database
            .operation_figures()
            .await
            .unwrap()
            .privacy_requests_overdue
    };
    let due_in = |id: i32, months: i32| {
        let client = &client;
        async move {
            client
                .query_one(
                    "SELECT due_at = requested_at + make_interval(months => $2)
                     FROM gdpr_requests WHERE id = $1",
                    &[&id, &months],
                )
                .await
                .unwrap()
                .get::<_, bool>(0)
        }
    };

    let settings = database.privacy_retention_settings(1).await.unwrap();
    assert_eq!(settings.request_due_months, 1);
    let first = create(PrivacyRequestType::Erasure, "due-by-default").await;
    assert!(due_in(first.id, 1).await);
    for refused in [0, 4] {
        assert!(matches!(
            database
                .set_privacy_evidence_retention(1, actors.admin_one, 6, Some(refused), "policy")
                .await,
            Err(PrivacyError::InvalidInput(_))
        ));
    }
    let changed = database
        .set_privacy_evidence_retention(1, actors.admin_one, 6, Some(2), "policy")
        .await
        .unwrap();
    assert_eq!(changed.request_due_months, 2);
    // Another change of the evidence alone does not take the limit back.
    let changed = database
        .set_privacy_evidence_retention(1, actors.admin_one, 3, None, "policy")
        .await
        .unwrap();
    assert_eq!(changed.request_due_months, 2);
    let second = create(PrivacyRequestType::Export, "due-by-setting").await;
    assert!(due_in(second.id, 2).await);
    assert!(due_in(first.id, 1).await, "a promised day does not move");

    assert_eq!(overdue().await, 0);
    assert!(queue().await.iter().all(|(_, due)| !due.overdue));
    client
        .execute(
            "UPDATE gdpr_requests SET due_at = now() - interval '1 minute' WHERE id = $1",
            &[&first.id],
        )
        .await
        .unwrap();
    assert_eq!(overdue().await, 1);
    for (request, due) in queue().await {
        assert_eq!(due.overdue, request.id == first.id);
    }
    let detail = database
        .privacy_request_detail_for_admin(1, first.id)
        .await
        .unwrap();
    assert!(detail.due.overdue);

    // On hold it waits for the court, not for the staff.
    decide(
        &database,
        first.id,
        actors.admin_one,
        PrivacyAdminDecision::ApplyLegalHold,
    )
    .await
    .unwrap();
    assert_eq!(overdue().await, 0);
    decide(
        &database,
        first.id,
        actors.admin_one,
        PrivacyAdminDecision::ReleaseLegalHold,
    )
    .await
    .unwrap();
    assert_eq!(overdue().await, 1);
    database
        .cancel_privacy_request(1, actors.subject, first.id, "changed_mind")
        .await
        .unwrap();
    assert_eq!(overdue().await, 0, "an answered request is not late");
}

/// Steps 117 and 118 on a database that already holds decisions and evidence.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_existing_database_keeps_its_evidence_and_can_hold_again() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(116).await;
    let client = db.client().await;
    let actors = seed_hold_actors(&client).await;
    let request_id: i32 = client
        .query_one(
            "INSERT INTO gdpr_requests (
                universe_id, user_id, request_type, status, idempotency_key,
                cooling_off_until, retention_until, legal_hold_active, legal_hold_at,
                legal_hold_by_admin_id, legal_hold_reason_code, status_before_legal_hold
             ) VALUES (1, $1, 'erasure', 'blocked_legal_hold', 'before-117', now(),
                now() + interval '6 years', TRUE, now(), $2, 'litigation', 'cooling_off')
             RETURNING id",
            &[&actors.subject, &actors.admin_one],
        )
        .await
        .unwrap()
        .get(0);
    // Two administrators could each have applied a hold already.
    client
        .execute(
            "INSERT INTO privacy_admin_decisions (
                request_id, universe_id, user_id, admin_user_id, decision, reason_code
             ) VALUES ($1, 1, $2, $3, 'apply_legal_hold', 'litigation'),
                      ($1, 1, $2, $4, 'release_legal_hold', 'litigation'),
                      ($1, 1, $2, $4, 'apply_legal_hold', 'litigation')",
            &[
                &request_id,
                &actors.subject,
                &actors.admin_one,
                &actors.admin_two,
            ],
        )
        .await
        .unwrap();
    let evidence = "SELECT retention_until::TEXT,
                (SELECT COUNT(*) FROM privacy_admin_decisions),
                (SELECT COUNT(*) FROM privacy_request_events)
         FROM gdpr_requests";
    let before = client.query_one(evidence, &[]).await.unwrap();
    db.migrate_through(118).await;
    let after = client.query_one(evidence, &[]).await.unwrap();
    assert_eq!(before.get::<_, String>(0), after.get::<_, String>(0));
    // Step 270: evidence from the time of six years also goes after six months,
    // and nothing else of it changes.
    db.migrate().await;
    let six_months: bool = client
        .query_one(
            "SELECT retention_until <= now() + interval '6 months'
                    AND retention_until > now() + interval '5 months' FROM gdpr_requests",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(six_months);
    let after = client.query_one(evidence, &[]).await.unwrap();
    let kept_until: String = after.get(0);
    assert_eq!(before.get::<_, i64>(1), after.get::<_, i64>(1));
    assert_eq!(before.get::<_, i64>(2), after.get::<_, i64>(2));

    let database = db.database();
    for decision in [
        PrivacyAdminDecision::ReleaseLegalHold,
        PrivacyAdminDecision::ApplyLegalHold,
        PrivacyAdminDecision::ReleaseLegalHold,
        PrivacyAdminDecision::ApplyLegalHold,
    ] {
        let row = decide(&database, request_id, actors.admin_two, decision)
            .await
            .unwrap();
        assert_eq!(
            row.legal_hold_active,
            decision == PrivacyAdminDecision::ApplyLegalHold
        );
    }
    let after = client.query_one(evidence, &[]).await.unwrap();
    assert_eq!(kept_until, after.get::<_, String>(0));
}

/// Two workers at the claim point. The first query pauses after it has read the
/// job as pending; a second worker claims it meanwhile. The paused worker must
/// then find nothing, whatever its older snapshot says.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_workers_never_claim_the_same_job() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    queue_approved_erasure(&database, &actors, "double-claim-erasure").await;
    // The claim asks this function about every erasure. Its first caller waits
    // for the gate; there is no hold in this test, so the answer is always no.
    client
        .batch_execute(
            "CREATE SEQUENCE claim_gate_calls;
             CREATE OR REPLACE FUNCTION privacy_subject_has_active_legal_hold(
                 target_universe_id BIGINT, target_user_id INTEGER
             ) RETURNS BOOLEAN LANGUAGE plpgsql VOLATILE AS $$
             BEGIN
                 IF nextval('claim_gate_calls') = 1 THEN
                     PERFORM pg_advisory_xact_lock(117118);
                 END IF;
                 RETURN FALSE;
             END $$;",
        )
        .await
        .unwrap();
    let mut gate = db.client().await;
    let gate = gate.transaction().await.unwrap();
    gate.execute("SELECT pg_advisory_xact_lock(117118)", &[])
        .await
        .unwrap();

    let paused = tokio::spawn({
        let database = database.clone();
        async move {
            database
                .claim_privacy_jobs("paused-worker", Some(1), 10, 60)
                .await
        }
    });
    wait_for_paused_claim(&client).await;
    let first = database
        .claim_privacy_jobs("quick-worker", Some(1), 10, 60)
        .await
        .unwrap();
    assert_eq!(first.len(), 1);
    gate.commit().await.unwrap();
    let second = tokio::time::timeout(Duration::from_secs(20), paused)
        .await
        .expect("the paused claim must finish")
        .unwrap()
        .unwrap();
    assert!(second.is_empty(), "the job was claimed twice");

    let job = client
        .query_one(
            "SELECT lease_owner, attempt_count FROM privacy_outbox WHERE id = $1",
            &[&first[0].id],
        )
        .await
        .unwrap();
    assert_eq!(job.get::<_, String>("lease_owner"), "quick-worker");
    assert_eq!(job.get::<_, i32>("attempt_count"), 1);
}

async fn wait_for_paused_claim(client: &Client) {
    for _ in 0..500 {
        let paused: bool = client
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM pg_stat_activity
                    WHERE datname = current_database() AND wait_event = 'advisory'
                      AND query LIKE '%WITH candidates AS%'
                 )",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        if paused {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("the claim did not reach the gate");
}

/// A worker whose lease ran out and was taken over can do nothing with the job:
/// not erase, not deliver an export, not put it back in the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_that_lost_its_lease_can_neither_erase_nor_deliver() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let evidence_key = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
    let erasure_id = queue_approved_erasure(&database, &actors, "lost-lease-erasure").await;
    let mut request_ids = vec![erasure_id];
    for (user_id, request_type, key) in [
        (
            actors.admin_one,
            PrivacyRequestType::Export,
            "lost-lease-export",
        ),
        (
            actors.admin_two,
            PrivacyRequestType::Restriction,
            "lost-lease-restriction",
        ),
    ] {
        request_ids.push(
            database
                .create_privacy_request(request_input(1, user_id, request_type, key))
                .await
                .unwrap()
                .id,
        );
    }
    let stale = database
        .claim_privacy_jobs("stale-worker", Some(1), 10, 60)
        .await
        .unwrap();
    assert_eq!(stale.len(), 3);
    let job_of = |request_id: i32| {
        stale
            .iter()
            .find(|job| job.request_id == request_id)
            .unwrap()
            .id
    };
    let (erasure, export, restriction) = (
        job_of(request_ids[0]),
        job_of(request_ids[1]),
        job_of(request_ids[2]),
    );
    client
        .execute(
            "UPDATE privacy_outbox SET lease_expires_at = now() - interval '1 second'
             WHERE lease_owner = 'stale-worker'",
            &[],
        )
        .await
        .unwrap();
    let taken = database
        .claim_privacy_jobs("new-worker", Some(1), 10, 60)
        .await
        .unwrap();
    assert_eq!(taken.len(), 3);

    assert!(matches!(
        database
            .complete_privacy_erasure_job(erasure, "stale-worker", &evidence_key)
            .await,
        Err(PrivacyError::LeaseLost)
    ));
    for (effect, job_id) in [
        (ClaimedEffect::Erasure, erasure),
        (ClaimedEffect::Export, export),
        (ClaimedEffect::Restriction, restriction),
    ] {
        assert!(matches!(
            complete_claimed_effect(&database, effect, job_id, "stale-worker").await,
            Err(PrivacyError::LeaseLost)
        ));
        assert!(matches!(
            database
                .fail_privacy_job(job_id, "stale-worker", "stale_worker", 0)
                .await,
            Err(PrivacyError::LeaseLost)
        ));
    }
    assert!(!subject_erased(&client, actors.subject).await);
    let untouched: bool = client
        .query_one(
            "SELECT (SELECT COUNT(*) FROM privacy_outbox
                     WHERE status = 'processing' AND lease_owner = 'new-worker') = 3
                AND NOT EXISTS (SELECT 1 FROM privacy_export_artifacts)
                AND NOT EXISTS (SELECT 1 FROM users WHERE privacy_restriction_active)",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(untouched, "the stale worker changed nothing");

    assert!(
        !database
            .complete_privacy_erasure_job(erasure, "new-worker", &evidence_key)
            .await
            .unwrap()
            .already_completed
    );
    assert!(
        complete_claimed_effect(&database, ClaimedEffect::Export, export, "new-worker")
            .await
            .unwrap()
    );
}

async fn seed_battle(client: &Client, attacker: i32, defender: i32) {
    client
        .execute(
            "INSERT INTO combat_reports (
                universe_id, attacker_id, defender_id, planet_galaxy, planet_system,
                planet_position, rounds, winner, attacker_losses, defender_losses,
                attacker_forces, defender_forces, attacker_technology,
                defender_technology, battle_seed
             ) VALUES (1, $1, $2, 1, 2, 3, '[{\"marker\": \"mixed-rounds\"}]', 'attacker',
                '{\"marker\": \"attacker-losses\"}', '{\"marker\": \"defender-losses\"}',
                '{\"marker\": \"attacker-forces\"}', '{\"marker\": \"defender-forces\"}',
                '{\"marker\": \"attacker-technology\"}',
                '{\"marker\": \"defender-technology\"}', '\\x01')",
            &[&attacker, &defender],
        )
        .await
        .unwrap();
}

async fn seed_espionage(client: &Client, spy: i32, target: i32, probes: i64) {
    client
        .execute(
            "INSERT INTO espionage_reports (
                universe_id, spy_id, target_owner_id, target_kind, target_galaxy,
                target_system, target_position, detail_level, probes_sent,
                counter_espionage_chance, resources
             ) VALUES (1, $1, $2, 'planet', 1, 2, 3, 'resources', $3, 0.25,
                '{\"marker\": \"target-resources\"}')",
            &[&spy, &target, &probes],
        )
        .await
        .unwrap();
}

/// Knowing the seed of a fleet in flight lets a player compute a battle before
/// it happens. The other fields are staff notes, lease data or facts about
/// other players.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_export_holds_no_server_only_fields_and_no_opponent_data() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    seed_battle(&client, actors.subject, actors.admin_one).await;
    seed_battle(&client, actors.admin_one, actors.subject).await;
    seed_battle(&client, actors.admin_one, actors.admin_two).await;
    seed_espionage(&client, actors.subject, actors.admin_one, 7).await;
    seed_espionage(&client, actors.admin_one, actors.subject, 9).await;
    let subject = actors.subject;
    let admin = actors.admin_one;
    client
        .batch_execute(&format!(
            "INSERT INTO player_blocks (user_id, blocked_user_id, reason)
             VALUES ({subject}, {admin}, 'own-block'), ({admin}, {subject}, 'block-by-other');
             INSERT INTO account_suspensions (user_id, reason, suspended_by, notes)
             VALUES ({subject}, 'shown-reason', {admin}, 'staff-suspension-note');
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position, admin_flags)
             VALUES ({subject}, 1, 'Exported', 1, 2, 3, ARRAY['staff-planet-flag']);
             ALTER TABLE fleets DISABLE TRIGGER USER;
             INSERT INTO fleets (
                user_id, universe_id, mission_type, origin_planet_id, target_galaxy,
                target_system, target_position, arrival_time, ships, status,
                resolution_seed, request_fingerprint, command_id, origin_galaxy,
                origin_system, origin_position, departed_at, unadjusted_arrives_at,
                arrives_at, returns_at, phase_due_at
             ) SELECT {subject}, 1, 'attack', id, 1, 2, 3, now(), '{{}}', 'legacy_unclassified',
                decode(repeat('ab', 32), 'hex'), decode(repeat('cd', 32), 'hex'),
                'export-fleet', 1, 2, 3, now(), now(), now(), now(), now()
               FROM planets WHERE user_id = {subject};
             ALTER TABLE fleets ENABLE TRIGGER USER;"
        ))
        .await
        .unwrap();

    let export = database
        .privacy_export_snapshot(1, actors.subject)
        .await
        .unwrap();
    for section in export.as_object().unwrap().values() {
        assert_export_field_denylist(section);
    }
    let text = export.to_string();
    assert_eq!(export["fleets"].as_array().unwrap().len(), 1);
    for leaked in [
        "resolution_seed",
        "request_fingerprint",
        "resolution_owner",
        "claim_attempt",
        "battle_seed",
        "counter_espionage_chance",
        "abababab",
        "cdcdcdcd",
        "staff-suspension-note",
        "staff-planet-flag",
        "block-by-other",
        "mixed-rounds",
        "target-resources",
    ] {
        assert!(!text.contains(leaked), "the export contains {leaked}");
    }
    assert!(text.contains("shown-reason") && text.contains("own-block"));

    let battles = export["combatReports"].as_array().unwrap();
    assert_eq!(battles.len(), 2);
    for (battle, own, other) in [
        (&battles[0], "attacker", "defender"),
        (&battles[1], "defender", "attacker"),
    ] {
        assert_eq!(battle["role"], own);
        assert_eq!(battle["forces"]["marker"], format!("{own}-forces"));
        assert_eq!(battle["losses"]["marker"], format!("{own}-losses"));
        assert_eq!(battle["technology"]["marker"], format!("{own}-technology"));
        let battle = battle.to_string();
        assert!(!battle.contains(&format!("{other}-")));
        assert!(!battle.contains("_id"));
    }
    // Being spied on is not shown to the target in the game either.
    let spied = export["espionageReports"].as_array().unwrap();
    assert_eq!(spied.len(), 1);
    assert_eq!(spied[0]["probes_sent"], 7);
}

/// The other side keeps what it has: a battle until everyone who fought is
/// erased, a spy report as long as the spy has an account.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_erasure_covers_battle_and_espionage_reports() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let evidence_key = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
    let opponent: i32 = client
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('HoldOpponent', 'hold-opponent@example.test', '!test!', 1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    seed_battle(&client, actors.subject, opponent).await;
    seed_espionage(&client, actors.subject, opponent, 1).await;
    seed_espionage(&client, opponent, actors.subject, 1).await;
    seed_espionage(&client, opponent, actors.admin_one, 1).await;

    for (user_id, key, battles_left, spying_left) in [
        (actors.subject, "report-erasure-one", 1_i64, 2_i64),
        (opponent, "report-erasure-two", 0, 0),
    ] {
        let parties = HoldActors {
            subject: user_id,
            ..actors
        };
        queue_approved_erasure(&database, &parties, key).await;
        let job = database
            .claim_privacy_jobs("report-worker", Some(1), 1, 60)
            .await
            .unwrap()[0]
            .id;
        database
            .complete_privacy_erasure_job(job, "report-worker", &evidence_key)
            .await
            .unwrap();
        let left = client
            .query_one(
                "SELECT (SELECT COUNT(*) FROM combat_reports),
                        (SELECT COUNT(*) FROM espionage_reports)",
                &[],
            )
            .await
            .unwrap();
        assert_eq!(left.get::<_, i64>(0), battles_left);
        assert_eq!(left.get::<_, i64>(1), spying_left);
    }
}

/// COS-002: nobody sees what an erased account wore, and a code that it used
/// does not become good again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn erasure_takes_cosmetics_and_matrix_progress() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_hold_actors(&client).await;
    let subject = actors.subject;
    client
        .batch_execute(&format!(
            "INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source, worn)
             VALUES ({subject}, 'matrix-badge', 'badge', 'promotion', TRUE);
             INSERT INTO matrix_progress (user_id, source, points) VALUES ({subject}, 'visit', 10);
             INSERT INTO matrix_claims (user_id, level) VALUES ({subject}, 1);
             INSERT INTO promotion_attempts (user_id) VALUES ({subject});
             INSERT INTO promotion_codes (code, kind, amount, starts_at, ends_at, max_uses)
             VALUES ('ONCE', 'dark_matter', 5, now(), now() + INTERVAL '1 day', 1);
             INSERT INTO shop_discount_uses (user_id, code_id, command_id, state)
             SELECT {subject}, id, 'command-1', 'used' FROM promotion_codes;"
        ))
        .await
        .unwrap();
    let worn = database
        .worn_cosmetics(actors.admin_one, &[subject])
        .await
        .unwrap();
    assert_eq!(worn.len(), 1);

    queue_approved_erasure(&database, &actors, "erasure-cosmetics").await;
    let claimed = database
        .claim_privacy_jobs("cosmetics-worker", Some(1), 1, 30)
        .await
        .unwrap();
    database
        .complete_privacy_erasure_job(
            claimed[0].id,
            "cosmetics-worker",
            &CommunicationEvidenceKey::new(vec![90; 32]).unwrap(),
        )
        .await
        .unwrap();
    assert!(subject_erased(&client, subject).await);
    assert!(database
        .worn_cosmetics(actors.admin_one, &[subject])
        .await
        .unwrap()
        .is_empty());
    for table in [
        "player_cosmetics",
        "matrix_progress",
        "matrix_claims",
        "promotion_attempts",
        "shop_discount_uses",
    ] {
        let left: i64 = client
            .query_one(
                &format!("SELECT COUNT(*) FROM {table} WHERE user_id = $1"),
                &[&subject],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(left, 0, "{table}");
    }
    let uses: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM shop_discount_uses WHERE state = 'used'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(uses, 1, "the code stays used up");
}
