use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use app_privacy_worker::{
    ExportEncryptor, JobOutcome, OpsPublisher, PrivacyWorker, ProcessorSettings,
};
use platform_db::{
    CommunicationEvidenceKey, Database, PrivacyAdminDecision, PrivacyAdminDecisionInput,
    PrivacyError, PrivacyRequestCreateInput, PrivacyRequestType, ShardConnection, ShardRouter,
};
use platform_testkit::{TestDatabase, TestServer};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::sleep;
use tokio_postgres::Client;
use zeroize::Zeroizing;

const TEST_KEY: [u8; 32] = [0x5a; 32];

#[derive(Debug, Clone, Copy)]
struct Actors {
    export_subject: i32,
    correction_subject: i32,
    restriction_subject: i32,
    erasure_subject: i32,
    failure_subject: i32,
    tenant_two_subject: i32,
    admin_one: i32,
    admin_two: i32,
}

fn request(
    universe_id: i64,
    user_id: i32,
    request_type: PrivacyRequestType,
    idempotency_key: &str,
) -> PrivacyRequestCreateInput {
    PrivacyRequestCreateInput {
        universe_id,
        user_id,
        request_type,
        idempotency_key: idempotency_key.to_string(),
        request_source: "privacy_worker_postgres_test".to_string(),
        requester_ip_digest: None,
        encrypted_payload: None,
        erasure_cooling_off_seconds: Some(0),
    }
}

fn worker(
    database: Database,
    worker_id: &str,
    universe_id: Option<i64>,
    claim_limit: i64,
    lease_seconds: i64,
    max_plaintext_bytes: usize,
) -> PrivacyWorker {
    PrivacyWorker::new(
        database,
        ProcessorSettings {
            worker_id: worker_id.to_string(),
            universe_id,
            claim_limit,
            claim_timeout: Duration::from_secs(5),
            lease_seconds,
            job_timeout: Duration::from_secs((lease_seconds - 1) as u64),
            retry_delay_seconds: 0,
            export_expires_in_seconds: 3600,
            privacy_outbox_retention_days: 30,
        },
        ExportEncryptor::new(
            "v1:postgres-test".to_string(),
            Zeroizing::new(TEST_KEY),
            max_plaintext_bytes,
        )
        .unwrap(),
        CommunicationEvidenceKey::new(vec![0x33; 32]).unwrap(),
        OpsPublisher::disabled(),
    )
    .unwrap()
}

async fn seed_actors(client: &Client) -> Actors {
    client
        .execute(
            "INSERT INTO universes (id, name, speed, registration_open)
             VALUES (2, 'Privacy Worker Tenant Two', 1, TRUE)
             ON CONFLICT (id) DO NOTHING",
            &[],
        )
        .await
        .unwrap();
    let rows = client
        .query(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES
                ('WorkerExportSubject', 'worker-export@example.test', '!test!', 1, FALSE),
                ('WorkerCorrectionSubject', 'worker-correction@example.test', '!test!', 1, FALSE),
                ('WorkerRestrictionSubject', 'worker-restrict@example.test', '!test!', 1, FALSE),
                ('WorkerErasureSubject', 'worker-erasure@example.test', '!test!', 1, FALSE),
                ('WorkerFailureSubject', 'worker-failure@example.test', '!test!', 1, FALSE),
                ('WorkerTenantTwoSubject', 'worker-tenant-two@example.test', '!test!', 2, FALSE),
                ('WorkerAdminOne', 'worker-admin-one@example.test', '!test!', 1, FALSE),
                ('WorkerAdminTwo', 'worker-admin-two@example.test', '!test!', 1, FALSE)
             RETURNING id, username",
            &[],
        )
        .await
        .unwrap();
    let id = |username: &str| {
        rows.iter()
            .find(|row| row.get::<_, String>("username") == username)
            .unwrap()
            .get::<_, i32>("id")
    };
    for admin in ["WorkerAdminOne", "WorkerAdminTwo"] {
        platform_testkit::grant_staff_role(client, id(admin), "superadmin").await;
    }
    Actors {
        export_subject: id("WorkerExportSubject"),
        correction_subject: id("WorkerCorrectionSubject"),
        restriction_subject: id("WorkerRestrictionSubject"),
        erasure_subject: id("WorkerErasureSubject"),
        failure_subject: id("WorkerFailureSubject"),
        tenant_two_subject: id("WorkerTenantTwoSubject"),
        admin_one: id("WorkerAdminOne"),
        admin_two: id("WorkerAdminTwo"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn privacy_worker_encrypts_recovers_and_dead_letters_without_cross_tenant_claims() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let actors = seed_actors(&client).await;
    let database = db.database();
    database.privacy_repository_ready().await.unwrap();

    // A subject-access export is authenticated and encrypted before the
    // repository transaction persists it. No plaintext account value is in
    // the artifact bytes.
    let export_request = database
        .create_privacy_request(request(
            1,
            actors.export_subject,
            PrivacyRequestType::Export,
            "worker-encrypted-export",
        ))
        .await
        .unwrap();
    let export_worker = worker(
        database.clone(),
        "export-worker",
        Some(1),
        4,
        30,
        1024 * 1024,
    );
    let export_report = export_worker.run_cycle().await.unwrap();
    assert_eq!(export_report.claimed, 1);
    assert_eq!(export_report.completed, 1);
    let artifact = client
        .query_one(
            "SELECT ciphertext, encryption_key_id, encryption_nonce,
                    plaintext_sha256, plaintext_size
             FROM privacy_export_artifacts
             WHERE request_id = $1 AND universe_id = 1 AND user_id = $2",
            &[&export_request.id, &actors.export_subject],
        )
        .await
        .unwrap();
    let ciphertext: Vec<u8> = artifact.get("ciphertext");
    let key_id: String = artifact.get("encryption_key_id");
    let nonce: Vec<u8> = artifact.get("encryption_nonce");
    let digest: Vec<u8> = artifact.get("plaintext_sha256");
    assert!(!ciphertext
        .windows("worker-export@example.test".len())
        .any(|window| window == b"worker-export@example.test"));
    let cipher = Aes256Gcm::new_from_slice(&TEST_KEY).unwrap();
    let plaintext = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ciphertext,
                aad: &ExportEncryptor::aad_for_key_id(&key_id),
            },
        )
        .unwrap();
    let snapshot: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
    assert_eq!(snapshot["profile"]["email"], "worker-export@example.test");
    assert_eq!(digest, Sha256::digest(&plaintext).as_slice());
    assert_eq!(
        artifact.get::<_, i64>("plaintext_size"),
        plaintext.len() as i64
    );
    let grant = database
        .issue_export_delivery(1, actors.export_subject, export_request.id, 600)
        .await
        .unwrap();
    let prepared = database
        .prepare_export_delivery(1, actors.export_subject, export_request.id, &grant.token)
        .await
        .unwrap();
    let wrong_key = ExportEncryptor::new(
        "v1:postgres-test".to_string(),
        Zeroizing::new([0x6b; 32]),
        1024 * 1024,
    )
    .unwrap();
    assert!(wrong_key.decrypt_export(&prepared).is_err());
    let retry = database
        .prepare_export_delivery(1, actors.export_subject, export_request.id, &grant.token)
        .await
        .expect("decrypt failure must not consume the one-time grant");
    ExportEncryptor::new(
        "v1:postgres-test".to_string(),
        Zeroizing::new(TEST_KEY),
        1024 * 1024,
    )
    .unwrap()
    .decrypt_export(&retry)
    .unwrap();
    let first = database.finalize_export_delivery(
        1,
        actors.export_subject,
        export_request.id,
        &grant.token,
    );
    let second = database.finalize_export_delivery(
        1,
        actors.export_subject,
        export_request.id,
        &grant.token,
    );
    let (first, second) = tokio::join!(first, second);
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);

    // Correction values are encrypted with subject-bound AAD before they are
    // persisted, then applied and redacted atomically by the worker.
    let correction_encryptor = ExportEncryptor::new(
        "v1:postgres-test".to_string(),
        Zeroizing::new(TEST_KEY),
        1024 * 1024,
    )
    .unwrap();
    let correction_values = serde_json::json!({
        "username": "WorkerCorrected",
        "email": "worker-corrected@example.test",
        "phoneNumber": "+441234567890"
    });
    let mut correction_input = request(
        1,
        actors.correction_subject,
        PrivacyRequestType::Correction,
        "worker-encrypted-correction",
    );
    correction_input.encrypted_payload = Some(
        correction_encryptor
            .prepare_correction_payload(1, actors.correction_subject, &correction_values)
            .unwrap(),
    );
    let correction_request = database
        .create_privacy_request(correction_input)
        .await
        .unwrap();
    database
        .record_privacy_admin_decision(PrivacyAdminDecisionInput {
            universe_id: 1,
            request_id: correction_request.id,
            admin_user_id: actors.admin_one,
            decision: PrivacyAdminDecision::Approve,
            reason_code: "worker_correction_approved".to_string(),
        })
        .await
        .unwrap();
    let correction_worker = worker(
        database.clone(),
        "correction-worker",
        Some(1),
        1,
        30,
        1024 * 1024,
    );
    let correction_report = correction_worker.run_cycle().await.unwrap();
    assert_eq!(correction_report.completed, 1);
    let corrected = client
        .query_one(
            "SELECT users.username, users.email, users.phone_number,
                    request.status, request.request_payload_ciphertext IS NULL AS payload_redacted,
                    execution.applied_fields
             FROM users
             JOIN gdpr_requests AS request
               ON request.universe_id = users.universe_id AND request.user_id = users.id
             JOIN privacy_correction_executions AS execution
               ON execution.request_id = request.id
             WHERE request.id = $1",
            &[&correction_request.id],
        )
        .await
        .unwrap();
    assert_eq!(corrected.get::<_, String>("username"), "WorkerCorrected");
    assert_eq!(
        corrected.get::<_, String>("email"),
        "worker-corrected@example.test"
    );
    assert_eq!(
        corrected
            .get::<_, Option<String>>("phone_number")
            .as_deref(),
        Some("+441234567890")
    );
    assert_eq!(corrected.get::<_, String>("status"), "completed");
    assert!(corrected.get::<_, bool>("payload_redacted"));
    assert_eq!(
        corrected.get::<_, Vec<String>>("applied_fields"),
        vec!["email", "phone_number", "username"]
    );

    // Concurrent workers use SKIP LOCKED leases; only one can apply the
    // restriction and increment the subject's authentication epoch.
    let restriction_request = database
        .create_privacy_request(request(
            1,
            actors.restriction_subject,
            PrivacyRequestType::Restriction,
            "worker-concurrent-restriction",
        ))
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO user_sessions (
                user_id, session_token, device_name, ip_address, status, expires_at
             ) VALUES ($1, 'restriction-session-secret', 'worker-test-device',
                       '192.0.2.44', 'active', now() + interval '1 day')",
            &[&actors.restriction_subject],
        )
        .await
        .unwrap();
    let worker_a = worker(
        database.clone(),
        "concurrent-worker-a",
        Some(1),
        1,
        30,
        1024 * 1024,
    );
    let worker_b = worker(
        database.clone(),
        "concurrent-worker-b",
        Some(1),
        1,
        30,
        1024 * 1024,
    );
    let (report_a, report_b) = tokio::join!(worker_a.run_cycle(), worker_b.run_cycle());
    let report_a = report_a.unwrap();
    let report_b = report_b.unwrap();
    assert_eq!(report_a.claimed + report_b.claimed, 1);
    assert_eq!(report_a.completed + report_b.completed, 1);
    let restriction_state = client
        .query_one(
            "SELECT users.auth_epoch, users.privacy_restriction_active,
                    sessions.status AS session_status,
                    (SELECT status FROM privacy_outbox WHERE request_id = $2) AS job_status
             FROM users
             JOIN user_sessions AS sessions ON sessions.user_id = users.id
             WHERE users.id = $1",
            &[&actors.restriction_subject, &restriction_request.id],
        )
        .await
        .unwrap();
    assert_eq!(restriction_state.get::<_, i64>("auth_epoch"), 1);
    assert!(restriction_state.get::<_, bool>("privacy_restriction_active"));
    assert_eq!(
        restriction_state.get::<_, String>("session_status"),
        "revoked"
    );
    assert_eq!(
        restriction_state.get::<_, String>("job_status"),
        "delivered"
    );

    // A process crash leaves a lease behind. Once it expires, another worker
    // recovers the same outbox row; the stale owner cannot commit side effects.
    client
        .execute(
            "INSERT INTO communication_contact_versions (
                universe_id, user_id, channel, version
             ) VALUES (1, $1, 'email', 1)
             ON CONFLICT (universe_id, user_id, channel) DO NOTHING",
            &[&actors.erasure_subject],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO communication_verified_contacts (
                universe_id, user_id, channel, destination_hmac,
                destination_masked, verification_method, expires_at,
                retention_until, version
             ) VALUES (
                1, $1, 'email', decode(repeat('ab', 32), 'hex'),
                'w***@example.test', 'worker_test', now() + interval '1 day',
                now() + interval '90 days', 1
             )",
            &[&actors.erasure_subject],
        )
        .await
        .unwrap();
    let erasure_request = database
        .create_privacy_request(request(
            1,
            actors.erasure_subject,
            PrivacyRequestType::Erasure,
            "worker-restart-erasure",
        ))
        .await
        .unwrap();
    for admin_user_id in [actors.admin_one, actors.admin_two] {
        database
            .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                universe_id: 1,
                request_id: erasure_request.id,
                admin_user_id,
                decision: PrivacyAdminDecision::Approve,
                reason_code: "worker_test_approval".to_string(),
            })
            .await
            .unwrap();
    }
    let crashed_claim = database
        .claim_privacy_jobs("crashed-worker", Some(1), 1, 1)
        .await
        .unwrap();
    assert_eq!(crashed_claim.len(), 1);
    sleep(Duration::from_secs(2)).await;
    let recovered = database
        .claim_privacy_jobs("restarted-worker", Some(1), 1, 30)
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, crashed_claim[0].id);
    assert_eq!(recovered[0].attempt_count, 2);
    assert!(matches!(
        database
            .complete_erasure_authorization_job(crashed_claim[0].id, "crashed-worker")
            .await,
        Err(PrivacyError::LeaseLost)
    ));
    let restarted_worker = worker(
        database.clone(),
        "restarted-worker",
        Some(1),
        1,
        30,
        1024 * 1024,
    );
    assert_eq!(
        restarted_worker
            .process_claimed_job(recovered[0].clone())
            .await,
        JobOutcome::Completed
    );
    let erasure_state = client
        .query_one(
            "SELECT users.privacy_erasure_pending, users.privacy_restriction_active,
                    users.privacy_erased_at IS NOT NULL AS privacy_erased,
                    users.email, users.phone_number, users.password_hash,
                    outbox.status, outbox.attempt_count,
                    NOT EXISTS (
                        SELECT 1 FROM communication_verified_contacts AS evidence
                        WHERE evidence.universe_id = users.universe_id
                          AND evidence.user_id = users.id
                    ) AS verified_contact_absent,
                    NOT EXISTS (
                        SELECT 1 FROM communication_contact_versions AS versions
                        WHERE versions.universe_id = users.universe_id
                          AND versions.user_id = users.id
                    ) AS contact_versions_absent
             FROM users
             JOIN privacy_outbox AS outbox ON outbox.user_id = users.id
             WHERE users.id = $1 AND outbox.request_id = $2",
            &[&actors.erasure_subject, &erasure_request.id],
        )
        .await
        .unwrap();
    assert!(!erasure_state.get::<_, bool>("privacy_erasure_pending"));
    assert!(erasure_state.get::<_, bool>("privacy_restriction_active"));
    assert!(erasure_state.get::<_, bool>("privacy_erased"));
    assert!(erasure_state
        .get::<_, String>("email")
        .ends_with("@privacy.invalid"));
    assert_eq!(erasure_state.get::<_, Option<String>>("phone_number"), None);
    assert_eq!(
        erasure_state.get::<_, String>("password_hash"),
        "!privacy-erased!"
    );
    assert_eq!(erasure_state.get::<_, String>("status"), "delivered");
    assert_eq!(erasure_state.get::<_, i32>("attempt_count"), 2);
    assert!(erasure_state.get::<_, bool>("verified_contact_absent"));
    assert!(erasure_state.get::<_, bool>("contact_versions_absent"));

    // A tenant-scoped worker ignores another universe. A deterministic export
    // size failure is retried and then dead-lettered using only a stable code.
    let failure_request = database
        .create_privacy_request(request(
            1,
            actors.failure_subject,
            PrivacyRequestType::Export,
            "worker-dead-letter-export",
        ))
        .await
        .unwrap();
    let tenant_two_request = database
        .create_privacy_request(request(
            2,
            actors.tenant_two_subject,
            PrivacyRequestType::Export,
            "worker-tenant-two-export",
        ))
        .await
        .unwrap();
    client
        .execute(
            "UPDATE privacy_outbox SET max_attempts = 2
             WHERE request_id = $1 AND universe_id = 1",
            &[&failure_request.id],
        )
        .await
        .unwrap();
    let failing_worker = worker(database.clone(), "failing-worker", Some(1), 4, 30, 16);
    let first_failure = failing_worker.run_cycle().await.unwrap();
    assert_eq!(first_failure.claimed, 1);
    assert_eq!(first_failure.failure_recorded, 1);
    let tenant_two_status: String = client
        .query_one(
            "SELECT status FROM privacy_outbox
             WHERE request_id = $1 AND universe_id = 2",
            &[&tenant_two_request.id],
        )
        .await
        .unwrap()
        .get("status");
    assert_eq!(tenant_two_status, "pending");
    let second_failure = failing_worker.run_cycle().await.unwrap();
    assert_eq!(second_failure.claimed, 1);
    assert_eq!(second_failure.failure_recorded, 1);
    let dead = client
        .query_one(
            "SELECT outbox.status, outbox.attempt_count, outbox.last_error_code,
                    request.status AS request_status,
                    NOT EXISTS (
                        SELECT 1 FROM privacy_export_artifacts
                        WHERE request_id = outbox.request_id
                    ) AS artifact_absent
             FROM privacy_outbox AS outbox
             JOIN gdpr_requests AS request ON request.id = outbox.request_id
             WHERE outbox.request_id = $1 AND outbox.universe_id = 1",
            &[&failure_request.id],
        )
        .await
        .unwrap();
    assert_eq!(dead.get::<_, String>("status"), "dead");
    assert_eq!(dead.get::<_, i32>("attempt_count"), 2);
    assert_eq!(dead.get::<_, String>("last_error_code"), "export_too_large");
    assert_eq!(dead.get::<_, String>("request_status"), "failed");
    assert!(dead.get::<_, bool>("artifact_absent"));

    let tenant_two_worker = worker(
        database.clone(),
        "tenant-two-worker",
        Some(2),
        1,
        30,
        1024 * 1024,
    );
    let tenant_two_report = tenant_two_worker.run_cycle().await.unwrap();
    assert_eq!(tenant_two_report.claimed, 1);
    assert_eq!(tenant_two_report.completed, 1);
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(*)::BIGINT FROM privacy_export_artifacts
                 WHERE request_id = $1 AND universe_id = 2 AND user_id = $2",
                &[&tenant_two_request.id, &actors.tenant_two_subject],
            )
            .await
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

/// A hold placed after the claim, on another request of the same player, stops
/// the worker; the erasure waits and runs once the hold is released.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claimed_erasure_waits_for_the_release_of_an_account_hold() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actors = seed_actors(&client).await;
    let decide = |request_id: i32, admin_user_id: i32, decision: PrivacyAdminDecision| {
        let database = database.clone();
        async move {
            database
                .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                    universe_id: 1,
                    request_id,
                    admin_user_id,
                    decision,
                    reason_code: "worker_hold_test".to_string(),
                })
                .await
                .unwrap()
        }
    };
    let erasure = database
        .create_privacy_request(request(
            1,
            actors.erasure_subject,
            PrivacyRequestType::Erasure,
            "worker-held-erasure",
        ))
        .await
        .unwrap();
    for admin in [actors.admin_one, actors.admin_two] {
        decide(erasure.id, admin, PrivacyAdminDecision::Approve).await;
    }
    let claimed = database
        .claim_privacy_jobs("held-worker", Some(1), 1, 60)
        .await
        .unwrap();
    let export = database
        .create_privacy_request(request(
            1,
            actors.erasure_subject,
            PrivacyRequestType::Export,
            "worker-held-export",
        ))
        .await
        .unwrap();
    decide(
        export.id,
        actors.admin_one,
        PrivacyAdminDecision::ApplyLegalHold,
    )
    .await;

    let held_worker = worker(
        database.clone(),
        "held-worker",
        Some(1),
        10,
        60,
        1024 * 1024,
    );
    assert_eq!(
        held_worker.process_claimed_job(claimed[0].clone()).await,
        JobOutcome::FailureRecorded {
            error_code: "legal_hold_active"
        }
    );
    let erased = "SELECT privacy_erased_at IS NOT NULL FROM users WHERE id = $1";
    let is_erased = |row: tokio_postgres::Row| row.get::<_, bool>(0);
    assert!(!is_erased(
        client
            .query_one(erased, &[&actors.erasure_subject])
            .await
            .unwrap()
    ));
    // Waiting must not use up the attempts of the job.
    for _ in 0..3 {
        assert_eq!(held_worker.run_cycle().await.unwrap().claimed, 0);
    }

    decide(
        export.id,
        actors.admin_one,
        PrivacyAdminDecision::ReleaseLegalHold,
    )
    .await;
    assert_eq!(held_worker.run_cycle().await.unwrap().failure_recorded, 0);
    held_worker.run_cycle().await.unwrap();
    assert!(is_erased(
        client
            .query_one(erased, &[&actors.erasure_subject])
            .await
            .unwrap()
    ));
}

/// A stopped server, which goes on also if the test fails. Otherwise the removal
/// of its database would wait forever.
struct Paused<'a>(&'a TestDatabase);

impl<'a> Paused<'a> {
    fn new(db: &'a TestDatabase) -> Self {
        docker("pause", db);
        Self(db)
    }
}

impl Drop for Paused<'_> {
    fn drop(&mut self) {
        docker("unpause", self.0);
    }
}

fn docker(action: &str, db: &TestDatabase) {
    let output = std::process::Command::new("docker")
        .args([action, db.server().container_name()])
        .output()
        .expect("docker");
    assert!(output.status.success(), "docker {action}");
}

/// PRV-010 on two shards. A shard keeps the names of people elsewhere who did
/// something on it. Those go with the account, also if the shard was stopped
/// while it was erased.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_erased_name_goes_from_the_other_shards_as_well() {
    let here = TestDatabase::create().await;
    let there = TestServer::start().await.create_database().await;
    let connection = |shard_id: &str, db: &TestDatabase| ShardConnection {
        shard_id: shard_id.to_string(),
        database_url: db.connection_url(),
    };
    let router = ShardRouter::connect(
        Some(&here.connection_url()),
        &[connection("shard-1", &here), connection("shard-2", &there)],
        vec![7; 32],
    )
    .unwrap();
    router.start().await.unwrap();
    let client = here.client().await;
    let actors = seed_actors(&client).await;
    let elsewhere = there.client().await;
    let (erased, stays) = (actors.erasure_subject, actors.export_subject);
    for (id, name) in [
        (erased, "WorkerErasureSubject"),
        (stays, "WorkerExportSubject"),
    ] {
        elsewhere
            .execute("SELECT person_elsewhere($1, $2)", &[&id, &name])
            .await
            .unwrap();
    }
    for shard in router.shards() {
        router.maintain_shard(shard).await.unwrap();
    }
    let known = |id: i32| {
        let elsewhere = &elsewhere;
        async move {
            elsewhere
                .query_one("SELECT username FROM users WHERE id = $1", &[&id])
                .await
                .unwrap()
                .get::<_, String>(0)
        }
    };
    assert_eq!(known(erased).await, "WorkerErasureSubject");

    let stopped = Paused::new(&there);
    let database = here.database();
    let request = database
        .create_privacy_request(request(
            1,
            erased,
            PrivacyRequestType::Erasure,
            "two-shards-erasure",
        ))
        .await
        .unwrap();
    for admin_user_id in [actors.admin_one, actors.admin_two] {
        database
            .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                universe_id: 1,
                request_id: request.id,
                admin_user_id,
                decision: PrivacyAdminDecision::Approve,
                reason_code: "two_shards".to_string(),
            })
            .await
            .unwrap();
    }
    let worker = worker(database, "two-shards", None, 4, 30, 1024 * 1024);
    let gone = "SELECT privacy_erased_at IS NOT NULL FROM users WHERE id = $1";
    let mut rounds = 0;
    while !client
        .query_one(gone, &[&erased])
        .await
        .unwrap()
        .get::<_, bool>(0)
    {
        rounds += 1;
        assert!(rounds < 20, "the account is not erased");
        worker.run_cycle().await.unwrap();
    }
    // The first shard is not held up by the other one.
    let [first, second] = router.shards() else {
        unreachable!()
    };
    router.maintain_shard(first).await.unwrap();
    assert!(router.maintain_shard(second).await.is_err());
    drop(stopped);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while router.maintain_shard(second).await.is_err() {
        assert!(tokio::time::Instant::now() < deadline, "it answers again");
        sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(known(erased).await, format!("account {erased}"));
    // Who still has an account keeps the name.
    assert_eq!(known(stays).await, "WorkerExportSubject");
    let listed = "SELECT COUNT(*) FROM directory_accounts
                  WHERE username_normalized = 'workererasuresubject'";
    assert_eq!(
        client
            .query_one(listed, &[])
            .await
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}

struct Program(std::process::Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Compose starts the gateway once this worker is healthy, and the gateway is what
/// sets up the directory. Until then nobody has an account, so the worker is ready.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_first_start_with_two_shards_does_not_wait_for_a_gateway() {
    let directory = TestServer::start().await.create_database().await;
    let shards = [TestDatabase::create().await, TestDatabase::create().await];
    let address = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        free.local_addr().unwrap().to_string()
    };
    let key = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(TEST_KEY)
    };
    let program = |argument: Option<&str>| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_app-privacy-worker"));
        command
            .args(argument)
            .env("DATABASE_URL", shards[0].connection_url())
            .env("DIRECTORY_DATABASE_URL", directory.connection_url())
            .env(
                "SHARD_DATABASES",
                format!("shard-2={}", shards[1].connection_url()),
            )
            .env("PRIVACY_WORKER_ID", "first-start")
            .env("PRIVACY_WORKER_HEALTH_ADDR", &address)
            .env("PRIVACY_WORKER_POLL_INTERVAL_MS", "100")
            .env("PRIVACY_EXPORT_KEY_ID", "v1:test-key")
            .env("PRIVACY_EXPORT_KEY_BASE64", &key)
            .env("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64", &key)
            .env("RUST_LOG", "warn")
            .env_remove("PRIVACY_EXPORT_KEYRING_JSON")
            .env_remove("PRIVACY_WORKER_RUN_ONCE")
            .env_remove("REALTIME_GATEWAY_URL");
        command
    };
    let healthy = || program(Some("healthcheck")).status().unwrap().success();
    let becomes = |expected: bool| async move {
        for _ in 0..150 {
            if healthy() == expected {
                return true;
            }
            sleep(Duration::from_millis(100)).await;
        }
        false
    };
    let mut worker = Program(program(None).spawn().unwrap());
    sleep(Duration::from_secs(1)).await;
    assert!(worker.0.try_wait().unwrap().is_none(), "it stopped");
    assert!(becomes(true).await, "not ready before the first gateway");
    {
        // An answer is needed for that: without one nobody knows if there are accounts.
        let _stopped = Paused::new(&directory);
        assert!(becomes(false).await, "ready without a directory");
    }
    assert!(becomes(true).await, "not ready after the directory is back");

    let connection = |shard_id: &str, db: &TestDatabase| ShardConnection {
        shard_id: shard_id.to_string(),
        database_url: db.connection_url(),
    };
    ShardRouter::connect(
        Some(&directory.connection_url()),
        &[
            connection("shard-1", &shards[0]),
            connection("shard-2", &shards[1]),
        ],
        vec![7; 32],
    )
    .unwrap()
    .start()
    .await
    .unwrap();
    // From now on it is ready because of its work.
    sleep(Duration::from_secs(3)).await;
    assert!(becomes(true).await, "not ready after the first gateway");
    for db in &shards {
        let client = db.client().await;
        let seen =
            "SELECT EXISTS (SELECT 1 FROM worker_heartbeats WHERE service = 'app-privacy-worker')";
        assert!(client.query_one(seen, &[]).await.unwrap().get::<_, bool>(0));
    }
}

/// PRV-006: an export that is too large for one file comes in several, and
/// together they have everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_export_comes_in_files_that_are_complete_together() {
    const LIMIT: usize = 64 * 1024;
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let subject = seed_actors(&client).await.export_subject;
    client
        .execute(
            "INSERT INTO notifications (user_id, notification_type_id, title, message)
             SELECT $1, (SELECT min(id) FROM notification_types), 'Notice',
                    'Text ' || number || repeat(' words', 30)
             FROM generate_series(1, 1000) AS number",
            &[&subject],
        )
        .await
        .unwrap();
    let export = database
        .create_privacy_request(request(1, subject, PrivacyRequestType::Export, "in-files"))
        .await
        .unwrap();
    let report = worker(database.clone(), "export-files", Some(1), 4, 30, LIMIT)
        .run_cycle()
        .await
        .unwrap();
    assert_eq!(report.completed, 1);

    let grant = database
        .issue_export_delivery(1, subject, export.id, 600)
        .await
        .unwrap();
    let files = grant.parts.len() as i32;
    assert!(files > 3, "{files}");
    assert_eq!(grant.parts, (1..=files).collect::<Vec<_>>());
    let reader = ExportEncryptor::new(
        "v1:postgres-test".to_string(),
        Zeroizing::new(TEST_KEY),
        LIMIT,
    )
    .unwrap();
    let mut notices = Vec::new();
    for part in 1..=files {
        let file = database
            .prepare_export_part(1, subject, export.id, part, &grant.token)
            .await
            .unwrap();
        let plain = reader.decrypt_export(&file).unwrap();
        assert!(plain.len() <= LIMIT);
        let file: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(file["file"], part);
        assert_eq!(file["files"], files);
        if part == 1 {
            assert_eq!(file["profile"]["email"], "worker-export@example.test");
        }
        for notice in file["notifications"].as_array().into_iter().flatten() {
            notices.push(notice["message"].as_str().unwrap().to_string());
        }
        database
            .finalize_export_part(1, subject, export.id, part, &grant.token)
            .await
            .unwrap();
        assert!(matches!(
            database
                .finalize_export_part(1, subject, export.id, part, &grant.token)
                .await,
            Err(PrivacyError::DeliveryDenied)
        ));
    }
    notices.sort();
    notices.dedup();
    assert_eq!(notices.len(), 1000);
    assert!(matches!(
        database
            .prepare_export_part(1, subject, export.id, files + 1, &grant.token)
            .await,
        Err(PrivacyError::DeliveryDenied)
    ));
}

/// RET-006: the worker deletes old records on its own once staff allow it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_worker_deletes_old_records_after_the_approval() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let subject = seed_actors(&client).await.export_subject;
    client
        .execute(
            "INSERT INTO notifications (user_id, notification_type_id, title, message, created_at)
             SELECT $1, (SELECT min(id) FROM notification_types), 'Old', 'Old',
                    now() - INTERVAL '7 months'
             FROM generate_series(1, 500)",
            &[&subject],
        )
        .await
        .unwrap();
    let left = || async {
        client
            .query_one("SELECT count(*) FROM notifications", &[])
            .await
            .unwrap()
            .get::<_, i64>(0)
    };
    let first = worker(database.clone(), "cleaner", None, 4, 30, 1024 * 1024);
    first.run_cycle().await.unwrap();
    assert_eq!(left().await, 500, "nobody has allowed it yet");
    client
        .execute(
            "INSERT INTO retention_approvals (reason, counted) VALUES ('test', '{}')",
            &[],
        )
        .await
        .unwrap();
    // A new one, because the first now waits a minute before it looks again.
    let second = worker(database.clone(), "cleaner-two", None, 4, 30, 1024 * 1024);
    for _ in 0..20 {
        second.run_cycle().await.unwrap();
        if left().await == 0 {
            return;
        }
    }
    // Not yet reached, or given up for today: the tables that are closed tell.
    let closed: Vec<String> = client
        .query(
            "SELECT rule || ' ' || COALESCE(last_error, 'done') FROM retention_run_counts
             WHERE finished_at IS NOT NULL ORDER BY finished_at",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    panic!(
        "{} old records are still there; closed tables: {closed:?}",
        left().await
    );
}
