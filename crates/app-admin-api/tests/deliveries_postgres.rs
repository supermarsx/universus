//! DLV-009: staff see and requeue messages that failed for good.

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use platform_db::{AccountCreateInput, AuthSessionCreateInput, CommunicationEvidenceKey, Database};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;
use tower::ServiceExt;

const LIST: &str = "/api/admin/deliveries/dead";

struct Site {
    db: TestDatabase,
    database: Database,
    sql: Client,
    app: Router,
}

impl Site {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        let key = CommunicationEvidenceKey::new(vec![7; 32]).unwrap();
        Self {
            sql: db.client().await,
            app: app_admin_api::build_router(
                AppState::new(database.clone()).with_evidence_key(Some(key)),
            ),
            database,
            db,
        }
    }

    async fn staff(&self, name: &str, role: &str) -> (i32, String) {
        let account = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{name}@example.test"),
                password_hash: "!test!".to_string(),
            })
            .await
            .unwrap();
        let id: i32 = account.id.parse().unwrap();
        self.db.grant_staff_role(id, role).await;
        let session = platform_auth::generate_secure_id();
        let issue = self
            .database
            .create_auth_session(AuthSessionCreateInput {
                account_id: account.id,
                session_id: session.clone(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
                refresh_expiry_seconds: 86_400,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![1; 32],
            })
            .await
            .unwrap();
        self.db.open_staff_session(&session).await;
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            "player",
            Some(issue.principal.universe_id),
            &session,
            issue.principal.auth_epoch,
        )
        .unwrap();
        (id, token)
    }

    /// A message to `user` that failed for good.
    async fn dead(&self, user: i32, channel: &str) -> i64 {
        self.sql
            .query_one(
                "INSERT INTO communication_outbox (
                    universe_id, user_id, channel, category, template_key, payload_identity,
                    idempotency_key, destination_masked, state, attempts, terminal_at,
                    last_reason_code
                 ) VALUES (1, $1, $2::TEXT, 'gameplay_digest', 'notice',
                           'game_event:' || gen_random_uuid(), 'k' || gen_random_uuid(),
                           's***@example.test', 'dead', 5, now(), 'provider_rejected')
                 RETURNING id",
                &[&user, &channel],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let response = self
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn requeue(&self, token: &str, id: i64) -> (StatusCode, Value) {
        let body = json!({"universeId": 1, "reason": "The provider works again"});
        self.send("POST", &format!("{LIST}/{id}/requeue"), token, body)
            .await
    }
}

fn ids(answer: &Value) -> Vec<i64> {
    answer["data"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["id"].as_i64().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_see_dead_messages_and_queue_each_again_once() {
    let site = Site::open().await;
    let (boss, token) = site.staff("Boss", "superadmin").await;
    let (_, helper) = site.staff("Helper", "mod").await;
    let mail = site.dead(boss, "email").await;
    let text = site.dead(boss, "sms").await;

    let (status, all) = site.send("GET", LIST, &token, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(ids(&all), [text, mail]);
    let shown = &all["data"]["messages"][1];
    assert_eq!(shown["channel"], "email");
    assert_eq!(shown["failure"], "provider_rejected");
    assert_eq!(shown["requeuedBefore"], false);
    let (_, texts) = site
        .send("GET", &format!("{LIST}?channel=sms"), &token, Value::Null)
        .await;
    assert_eq!(ids(&texts), [text]);
    let older = format!("{LIST}?beforeId={text}&limit=1");
    let (_, page) = site.send("GET", &older, &token, Value::Null).await;
    assert_eq!(ids(&page), [mail]);
    for wrong in ["channel=pigeon", "limit=0", "limit=101"] {
        let path = format!("{LIST}?{wrong}");
        let (status, _) = site.send("GET", &path, &token, Value::Null).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
    }

    assert_eq!(site.requeue(&helper, mail).await.0, StatusCode::FORBIDDEN);
    let (status, answer) = site.requeue(&token, mail).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(site.requeue(&token, mail).await.0, StatusCode::CONFLICT);
    // It fails again, and that was its second chance.
    site.sql
        .execute(
            "UPDATE communication_outbox SET state = 'dead', terminal_at = now() WHERE id = $1",
            &[&mail],
        )
        .await
        .unwrap();
    let (status, answer) = site.requeue(&token, mail).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(answer["error"], "message_requeued_before");
    let nothing = json!({"universeId": 1, "reason": " "});
    let path = format!("{LIST}/{text}/requeue");
    let (status, _) = site.send("POST", &path, &token, nothing).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // An old proof is not enough for a change.
    site.sql
        .batch_execute("UPDATE auth_sessions SET authenticated_at = now() - interval '1 hour'")
        .await
        .unwrap();
    let (status, answer) = site.requeue(&token, text).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(answer["error"], "step_up_required");

    let log: Vec<String> = site
        .sql
        .query(
            "SELECT log::TEXT FROM staff_audit_log AS log ORDER BY id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let done = log
        .iter()
        .filter(|entry| entry.contains("communication.requeue") && entry.contains("done"))
        .count();
    assert_eq!(done, 1, "{log:#?}");
    for private in ["example.test", "s***"] {
        assert!(!all.to_string().contains(private), "{private}");
        assert!(!log.concat().contains(private), "{private}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_key_nothing_is_queued_again() {
    let site = Site::open().await;
    let (boss, token) = site.staff("Boss", "superadmin").await;
    let mail = site.dead(boss, "email").await;
    let app = app_admin_api::build_router(AppState::new(site.database.clone()));
    let site = Site { app, ..site };
    assert_eq!(
        site.requeue(&token, mail).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (_, all) = site.send("GET", LIST, &token, Value::Null).await;
    assert_eq!(ids(&all), [mail]);
}
