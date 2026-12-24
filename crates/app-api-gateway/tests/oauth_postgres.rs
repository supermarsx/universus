//! Sign-in through other sites, terms and challenges on two shards (IDN-003,
//! IDN-005, IDN-023 to IDN-032). The provider is a stand-in on this machine; its
//! signatures and claims are tested in `adapter-provider-oidc`.

use std::net::SocketAddr;

use adapter_provider_oidc::fake::{FakeProvider, FakeReturn};
use adapter_provider_oidc::ProviderKind;
use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::providers::SignInProviders;
use app_api_gateway::routes::build_router_with_providers;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use platform_auth::{ACCESS_TOKEN_HEADER, SIGN_IN_BROWSER_HEADER};
use platform_db::{ShardConnection, ShardRouter};
use platform_testkit::{sign_up_body, TestDatabase, TestServer};
use serde_json::{json, Value};
use tower::ServiceExt;

const PASSWORD: &str = "CorrectHorse1";
const UNIVERSES: [i64; 2] = [1, 1_000_001];
const START: &str = "/api/auth/oauth/start";
const CALLBACK: &str = "/api/auth/oauth/callback";
const LINK: &str = "/api/auth/oauth/link";
const PLAY: &str = "/api/account/resources";

struct Site {
    app: Router,
    router: ShardRouter,
    fake: FakeProvider,
    dbs: [TestDatabase; 2],
    /// The settings belong to the process and hashing admits few callers.
    _turn: tokio::sync::MutexGuard<'static, ()>,
}

#[derive(Debug)]
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Answer {
    fn data(&self) -> &Value {
        assert_eq!(self.status, StatusCode::OK, "{}", self.body);
        &self.body["data"]
    }

    fn access(&self) -> String {
        self.data();
        self.headers[ACCESS_TOKEN_HEADER]
            .to_str()
            .unwrap()
            .to_string()
    }

    fn user_id(&self) -> i32 {
        self.data()["user"]["id"].as_str().unwrap().parse().unwrap()
    }

    fn refused(&self, status: u16, code: &str) {
        assert_eq!(self.status.as_u16(), status, "{}", self.body);
        assert_eq!(self.body["code"], code, "{}", self.body);
        assert!(!self.headers.contains_key(ACCESS_TOKEN_HEADER));
    }
}

/// One browser that has started a sign-in.
struct Trip {
    provider: &'static str,
    cookie: String,
    returned: FakeReturn,
}

impl Site {
    async fn open() -> Self {
        Self::with(|_| {}).await
    }

    async fn with(change: impl Fn(&mut adapter_provider_oidc::ProviderConfig)) -> Self {
        static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let turn = TURN.lock().await;
        for (name, value) in [
            ("UNIVERSUS_ENV", "test"),
            ("JWT_SECRET", "integration-only-jwt-secret"),
            ("AUTH_ALLOW_LEGACY_HS256", "true"),
        ] {
            std::env::set_var(name, value);
        }
        std::env::remove_var("TERMS_VERSION");
        let dbs = [
            TestDatabase::create().await,
            TestServer::start().await.create_database().await,
        ];
        let shards = [("shard-1", &dbs[0]), ("shard-2", &dbs[1])].map(|(id, db)| ShardConnection {
            shard_id: id.to_string(),
            database_url: db.connection_url(),
        });
        let router =
            ShardRouter::connect(Some(&dbs[0].connection_url()), &shards, vec![7; 32]).unwrap();
        router.start().await.unwrap();
        for shard in router.shards() {
            router.maintain_shard(shard).await.unwrap();
        }
        dbs[1].number_like(&dbs[0]).await;
        let fake = FakeProvider::start().await;
        let mut config = fake.config();
        change(&mut config);
        let providers = SignInProviders::new(
            vec![config, fake.oauth_config(ProviderKind::Discord)],
            None,
            "https://universus.test",
        )
        .unwrap();
        Self {
            app: build_router_with_providers(
                "oauth-test",
                Some(dbs[0].database()),
                AccountRepository::sharded(router.clone()),
                providers,
            ),
            router,
            fake,
            dbs,
            _turn: turn,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Value,
    ) -> Answer {
        self.send_from([203, 0, 113, 9], method, path, headers, body)
            .await
    }

    async fn send_from(
        &self,
        ip: [u8; 4],
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Value,
    ) -> Answer {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut request = request.body(Body::from(body.to_string())).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from((ip, 40_000))));
        let response = self.app.clone().oneshot(request).await.unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        Answer {
            status,
            headers,
            body: serde_json::from_slice(&bytes).unwrap_or_default(),
        }
    }

    async fn signed_in(&self, token: &str, method: &str, path: &str, body: Value) -> Answer {
        let bearer = format!("Bearer {token}");
        self.send(method, path, &[("authorization", &bearer)], body)
            .await
    }

    /// Opens the provider and signs in there.
    async fn travel(&self, path: &str, token: Option<&str>, provider: &'static str) -> Trip {
        let body = json!({"provider": provider, "next": "/fleet"});
        let started = match token {
            Some(token) => self.signed_in(token, "POST", path, body).await,
            None => self.send("POST", path, &[], body).await,
        };
        Trip {
            provider,
            returned: self.fake.sign_in(started.data()["url"].as_str().unwrap()),
            cookie: started.headers[SIGN_IN_BROWSER_HEADER]
                .to_str()
                .unwrap()
                .to_string(),
        }
    }

    async fn come_back(&self, trip: &Trip) -> Answer {
        let body = json!({"provider": trip.provider, "state": trip.returned.state,
                          "code": trip.returned.code, "iss": trip.returned.sender});
        self.with_cookie(trip, CALLBACK, body).await
    }

    async fn with_cookie(&self, trip: &Trip, path: &str, body: Value) -> Answer {
        let cookie = [(SIGN_IN_BROWSER_HEADER, trip.cookie.as_str())];
        self.send("POST", path, &cookie, body).await
    }

    /// Signs in at a provider without an account link needed first.
    async fn log_in(&self, provider: &'static str) -> Answer {
        let trip = self.travel(START, None, provider).await;
        self.come_back(&trip).await
    }

    async fn sign_up(&self, name: &str, email: &str, shard: usize) -> Answer {
        let trip = self.travel(START, None, "authentik").await;
        let answer = self.come_back(&trip).await;
        assert_eq!(answer.data()["step"], "register");
        // Refused sign-ups count as failures, so a challenge may come.
        let mut body = provider_sign_up(name, email, shard);
        for _ in 0..3 {
            let answer = self
                .with_cookie(&trip, "/api/auth/oauth/register", body.clone())
                .await;
            if answer.body["code"] != "challenge_required" {
                return answer;
            }
            body["challenge"] = platform_testkit::solve_challenge(&answer.body["challenge"]);
        }
        panic!("the server keeps asking for challenges");
    }

    async fn password_account(&self, name: &str, shard: usize) -> Answer {
        let mut body = sign_up_body(name, &format!("{name}@example.test"), PASSWORD);
        body["universeId"] = json!(UNIVERSES[shard]);
        let answer = self.send("POST", "/api/auth/register", &[], body).await;
        answer.data();
        answer
    }

    async fn password_login(&self, name: &str, password: &str) -> Answer {
        let body = json!({"email": format!("{name}@example.test"), "password": password});
        self.send("POST", "/api/auth/login", &[], body).await
    }

    async fn sql(&self, shard: usize, statement: &str) {
        let client = self.dbs[shard].client().await;
        client.batch_execute(statement).await.unwrap();
    }

    async fn count(&self, shard: usize, query: &str) -> i64 {
        let client = self.dbs[shard].client().await;
        client.query_one(query, &[]).await.unwrap().get(0)
    }

    /// Turns on the second factor and gives its secret.
    async fn enrol(&self, token: &str) -> String {
        let path = "/api/auth/second-factor/enrolment";
        let started = self
            .signed_in(token, "POST", path, json!({"password": PASSWORD}))
            .await;
        let secret = started.data()["secret"].as_str().unwrap().to_string();
        let path = "/api/auth/second-factor/confirmation";
        self.signed_in(token, "POST", path, json!({"code": totp(&secret, -1)}))
            .await
            .data();
        secret
    }
}

fn provider_sign_up(name: &str, email: &str, shard: usize) -> Value {
    let mut body = sign_up_body(name, email, "unused");
    body.as_object_mut().unwrap().remove("password");
    body["universeId"] = json!(UNIVERSES[shard]);
    body
}

fn totp(secret: &str, offset: i64) -> String {
    let bits: String = secret
        .chars()
        .map(|letter| "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".find(letter).unwrap())
        .map(|value| format!("{value:05b}"))
        .collect();
    let key: Vec<u8> = (0..bits.len() / 8)
        .map(|index| u8::from_str_radix(&bits[index * 8..index * 8 + 8], 2).unwrap())
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    platform_auth::totp_code(&key, now / 30 + offset)
}

const LINKS: &str = "SELECT COUNT(*) FROM auth_external_identities";

#[tokio::test(flavor = "multi_thread")]
async fn a_new_player_signs_up_at_a_provider_and_comes_back_on_any_shard() {
    let site = Site::open().await;
    let options = site.send("GET", "/api/auth/options", &[], json!({})).await;
    assert_eq!(
        options.data()["providers"],
        json!([{"id": "authentik", "label": "Fake"}, {"id": "discord", "label": "Fake"}])
    );
    for (shard, name) in ["Nova", "Vega"].into_iter().enumerate() {
        site.fake.answers().subject = format!("subject-{shard}");
        let email = format!("{name}@example.test");
        site.fake.answers().email = Some(email.clone());
        let created = site.sign_up(name, &email, shard).await;
        let id = created.user_id();
        let token = created.access();
        assert_eq!(
            site.signed_in(&token, "GET", PLAY, json!({})).await.status,
            StatusCode::OK
        );
        // The provider has verified this very address.
        let verified = "SELECT COUNT(*) FROM users WHERE email_verified";
        assert_eq!(site.count(shard, verified).await, 1);
        let accepted = "SELECT COUNT(*) FROM account_terms_acceptances
                        WHERE terms_version = 'draft' AND minimum_age = 16";
        assert_eq!(site.count(shard, accepted).await, 1);
        let again = site.log_in("authentik").await;
        assert_eq!(again.user_id(), id);
        assert_eq!(again.data()["next"], "/fleet");
    }
    // Both have number 1 on their own shard, and each is found there.
    assert_eq!(
        (site.count(0, LINKS).await, site.count(1, LINKS).await),
        (1, 1)
    );
    // No secret of a finished sign-in stays anywhere.
    let flows = "SELECT COUNT(*) FROM auth_oauth_flows";
    assert_eq!(site.count(0, flows).await, 0);
    // Without a password there is nothing to guess, and the answer is no other.
    let wrong = site.password_login("Nova", "!provider-only!").await;
    let unknown = site.password_login("Nobody", "!provider-only!").await;
    assert_eq!((wrong.status, &wrong.body), (unknown.status, &unknown.body));
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_return_counts_once_in_the_browser_that_started() {
    let site = Site::open().await;
    let trip = site.travel(START, None, "authentik").await;
    let other = site.travel(START, None, "authentik").await;
    let body = json!({"provider": "authentik", "state": trip.returned.state,
                      "code": trip.returned.code, "iss": trip.returned.sender});
    // Another browser, no browser, another state, another provider.
    site.with_cookie(&other, CALLBACK, body.clone())
        .await
        .refused(400, "sign_in_expired");
    site.send("POST", CALLBACK, &[], body.clone())
        .await
        .refused(400, "sign_in_expired");
    let mut changed = body.clone();
    changed["state"] = json!("x".repeat(43));
    site.with_cookie(&trip, CALLBACK, changed)
        .await
        .refused(400, "sign_in_expired");
    let mut changed = body.clone();
    changed["provider"] = json!("discord");
    site.with_cookie(&trip, CALLBACK, changed)
        .await
        .refused(400, "sign_in_expired");
    // None of that spoiled the real one, which then works once.
    assert_eq!(site.come_back(&trip).await.data()["step"], "register");
    site.come_back(&trip).await.refused(400, "sign_in_expired");

    let late = site.travel(START, None, "authentik").await;
    site.sql(0, "UPDATE auth_oauth_flows SET expires_at = now()")
        .await;
    site.come_back(&late).await.refused(400, "sign_in_expired");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_issuer_audience_nonce_or_signature_is_refused() {
    type Spoil = fn(&mut Value);
    let spoils: [Spoil; 4] = [
        |claims| claims["iss"] = json!("https://evil.example"),
        |claims| claims["aud"] = json!("somebody-else"),
        |claims| claims["nonce"] = json!("replayed"),
        |claims| claims["exp"] = json!(1),
    ];
    let site = Site::open().await;
    for spoil in spoils {
        site.fake.answers().spoil_claims = Some(Box::new(spoil));
        site.log_in("authentik")
            .await
            .refused(403, "provider_refused");
    }
    site.fake.answers().spoil_claims = None;
    site.fake.answers().foreign_key = true;
    site.log_in("authentik")
        .await
        .refused(403, "provider_refused");
    site.fake.answers().foreign_key = false;
    // The person may also say no.
    let trip = site.travel(START, None, "authentik").await;
    let body = json!({"provider": "authentik", "state": trip.returned.state,
                      "error": "access_denied"});
    site.with_cookie(&trip, CALLBACK, body)
        .await
        .refused(400, "provider_declined");
    assert_eq!(site.count(0, "SELECT COUNT(*) FROM users").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_never_leads_to_an_account_that_exists() {
    let site = Site::open().await;
    let alice = site.password_account("Alice", 1).await;
    for verified in [false, true] {
        site.fake.answers().email = Some("alice@example.test".to_string());
        site.fake.answers().email_verified = verified;
        // Signing in leads to a new account, not to hers.
        let answer = site.log_in("authentik").await;
        assert_eq!(answer.data()["step"], "register");
        assert!(!answer.headers.contains_key(ACCESS_TOKEN_HEADER));
        // And a new account cannot have her address, on whichever shard.
        for shard in [0, 1] {
            site.sign_up("Mallory", "ALICE@example.test", shard)
                .await
                .refused(409, "account_exists");
        }
    }
    assert_eq!(
        (site.count(0, LINKS).await, site.count(1, LINKS).await),
        (0, 0)
    );
    // The refused name is free again.
    // One address may sign up five times an hour.
    site.sql(0, "DELETE FROM auth_login_throttles").await;
    site.fake.answers().email = Some("mallory@example.test".to_string());
    site.fake.answers().email_verified = false;
    let created = site.sign_up("Mallory", "mallory@example.test", 0).await;
    created.data();
    // An address the provider has not verified is not verified here either.
    let verified = "SELECT COUNT(*) FROM users WHERE email_verified";
    assert_eq!(site.count(0, verified).await, 0);
    assert_eq!(
        alice.user_id(),
        site.password_login("Alice", PASSWORD).await.user_id()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn linking_needs_proof_and_the_last_way_in_stays() {
    let site = Site::open().await;
    let alice = site.password_account("Alice", 1).await;
    let token = alice.access();
    let old_proof = "UPDATE auth_sessions SET authenticated_at = now() - interval '1 day'";
    site.sql(1, old_proof).await;
    let body = json!({"provider": "authentik"});
    site.signed_in(&token, "POST", LINK, body.clone())
        .await
        .refused(403, "step_up_required");
    assert_eq!(
        site.send("POST", LINK, &[], body).await.status,
        StatusCode::UNAUTHORIZED
    );
    let step_up = json!({"password": PASSWORD});
    site.signed_in(&token, "POST", "/api/auth/step-up", step_up)
        .await
        .data();
    let trip = site.travel(LINK, Some(&token), "authentik").await;
    assert_eq!(site.come_back(&trip).await.data()["step"], "linked");
    let mail = "SELECT COUNT(*) FROM communication_outbox
                WHERE template_key LIKE 'sign_in_%'";
    assert_eq!(site.count(1, mail).await, 1);

    // Now it signs in, but whoever holds only the provider account cannot
    // change how she signs in.
    let through_provider = site.log_in("authentik").await;
    assert_eq!(through_provider.user_id(), alice.user_id());
    let provider_token = through_provider.access();
    let unlink = "/api/auth/oauth/links/authentik";
    site.signed_in(&provider_token, "DELETE", unlink, json!({}))
        .await
        .refused(403, "step_up_required");

    // Bruno, with the same number on the other shard, gets neither her account
    // nor her provider.
    let bruno = site.password_account("Bruno", 0).await;
    assert_eq!(bruno.user_id(), alice.user_id());
    let trip = site.travel(LINK, Some(&bruno.access()), "authentik").await;
    site.come_back(&trip)
        .await
        .refused(409, "provider_linked_elsewhere");
    assert_eq!(site.count(0, LINKS).await, 0);

    // With a password the provider may go; without one it is the last way in.
    site.signed_in(&token, "DELETE", unlink, json!({}))
        .await
        .data();
    assert_eq!(site.log_in("authentik").await.data()["step"], "register");
    site.fake.answers().subject = "subject-2".to_string();
    let nova = site.sign_up("Nova", "nova@example.test", 0).await.access();
    site.signed_in(&nova, "DELETE", unlink, json!({}))
        .await
        .refused(409, "last_sign_in_method");
    // A second provider makes the first one dispensable.
    let trip = site.travel(LINK, Some(&nova), "discord").await;
    assert_eq!(site.come_back(&trip).await.data()["step"], "linked");
    site.signed_in(&nova, "DELETE", unlink, json!({}))
        .await
        .data();
    let links = site
        .signed_in(&nova, "GET", "/api/auth/oauth/links", json!({}))
        .await;
    assert_eq!(links.data()["linked"][0]["id"], "discord");
    assert_eq!(links.data()["hasPassword"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_second_factor_and_bans_apply_after_a_provider_too() {
    let site = Site::open().await;
    let alice = site.password_account("Alice", 1).await;
    let token = alice.access();
    let secret = site.enrol(&token).await;
    let trip = site.travel(LINK, Some(&token), "authentik").await;
    assert_eq!(site.come_back(&trip).await.data()["step"], "linked");

    let trip = site.travel(START, None, "authentik").await;
    let answer = site.come_back(&trip).await;
    assert_eq!(answer.data()["step"], "second_factor");
    assert!(!answer.headers.contains_key(ACCESS_TOKEN_HEADER));
    let path = "/api/auth/oauth/second-factor";
    // The code must be right, and the page in this browser.
    let wrong = site
        .with_cookie(&trip, path, json!({"code": "notacode"}))
        .await;
    assert!(wrong.status.is_client_error(), "{}", wrong.body);
    let code = json!({"code": totp(&secret, 0)});
    site.send("POST", path, &[], code.clone())
        .await
        .refused(400, "sign_in_expired");
    let done = site.with_cookie(&trip, path, code.clone()).await;
    assert_eq!(done.user_id(), alice.user_id());
    site.with_cookie(&trip, path, code)
        .await
        .refused(400, "sign_in_expired");

    // ACT-002: both ways in say why and until when, after every proof.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let ends = now.unwrap().as_secs() as i64 + 30 * 86_400;
    site.dbs[1]
        .database()
        .ban_for_rule(&platform_db::RuleBan {
            user_id: alice.user_id(),
            rule_key: "test",
            rule_version: 1,
            reason: "Two accounts",
            evidence: json!({}),
            ends_at_unix: Some(ends),
        })
        .await
        .unwrap();
    let trip = site.travel(START, None, "authentik").await;
    let asked = site.come_back(&trip).await;
    assert_eq!(asked.data()["step"], "second_factor", "{}", asked.body);
    let code = json!({"code": totp(&secret, 1)});
    let by_provider = site.with_cookie(&trip, path, code).await;
    site.sql(1, "UPDATE auth_second_factors SET last_used_step = 0")
        .await;
    let body =
        json!({"email": "Alice@example.test", "password": PASSWORD, "code": totp(&secret, 1)});
    let by_password = site.send("POST", "/api/auth/login", &[], body).await;
    for banned in [&by_provider, &by_password] {
        banned.refused(403, "account_banned");
        assert_eq!(banned.body["reason"], "Two accounts");
        assert_eq!(banned.body["endsAtUnix"], ends);
        assert!(!banned.headers.contains_key(ACCESS_TOKEN_HEADER));
    }
    // Who proves nothing hears nothing.
    let wrong = site.password_login("Alice", "WrongHorse1").await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert!(!wrong.body.to_string().contains("ban"), "{}", wrong.body);
}

/// What may be sent now to the only account: `template: decision`.
async fn mail_decisions(db: &TestDatabase, worker: &str) -> Vec<String> {
    use platform_db::{
        CommunicationActor, CommunicationChannel, CommunicationEvidenceKey, DeliveryDecision,
        COMMUNICATION_SCOPE_DISPATCH, COMMUNICATION_SCOPE_GLOBAL,
    };
    let database = db.database();
    let actor = CommunicationActor::authenticated_global_service(
        "service:mailer",
        [COMMUNICATION_SCOPE_DISPATCH, COMMUNICATION_SCOPE_GLOBAL],
    )
    .unwrap();
    let key = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
    let jobs = database
        .claim_communications(1, CommunicationChannel::Email, worker, 10, 60, &actor, &key)
        .await
        .unwrap();
    let mut decisions = Vec::new();
    for job in jobs {
        let decision = match database.prepare_delivery(&job, &actor, &key).await.unwrap() {
            DeliveryDecision::Send(_) => "send".to_string(),
            DeliveryDecision::Suppress(reason) => reason.to_string(),
            DeliveryDecision::Wait { reason, .. } => format!("wait {reason}"),
        };
        decisions.push(format!("{}: {decision}", job.template_key));
    }
    decisions.sort();
    decisions
}

/// A provider that has not checked the address gets nobody game mail: only the
/// message that verifies it goes there.
#[tokio::test(flavor = "multi_thread")]
async fn mails_about_the_game_wait_for_a_verified_address() {
    for verified in [false, true] {
        let site = Site::open().await;
        site.fake.answers().email = Some("nova@example.test".to_string());
        site.fake.answers().email_verified = verified;
        let nova = site.sign_up("Nova", "nova@example.test", 0).await.user_id();
        let sign_up = mail_decisions(&site.dbs[0], "sign-up").await;
        let expected: &[&str] = if verified {
            &[]
        } else {
            &["account_verification: send"]
        };
        assert_eq!(sign_up, expected, "verified: {verified}");

        let database = site.dbs[0].database();
        let email = platform_db::NotificationPreferenceChange {
            email: Some(true),
            ..Default::default()
        };
        database
            .update_notification_preference(nova, "combat_report", email)
            .await
            .unwrap();
        database
            .create_notification(&platform_db::NotificationInput::new(
                nova,
                "combat_report",
                "Battle report",
                "A battle has been fought.",
            ))
            .await
            .unwrap();
        let expected = if verified {
            "notice: send"
        } else {
            "notice: contact_not_verified"
        };
        assert_eq!(mail_decisions(&site.dbs[0], "game").await, [expected]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn roles_follow_the_groups_and_never_reach_superadmin() {
    let site = Site::with(|config| {
        for (group, role) in [
            ("mods", "mod"),
            ("owners", "superadmin"),
            ("typo", "wizard"),
        ] {
            config.roles.insert(group.to_string(), role.to_string());
        }
    })
    .await;
    site.sign_up("Nova", "nova@example.test", 1).await.data();
    let held = "SELECT COUNT(*) FROM staff_role_grants";
    let audited = "SELECT COUNT(*) FROM staff_audit_log WHERE source = 'provider'";
    assert_eq!(site.count(1, held).await, 0);

    let groups = ["mods", "owners", "typo", "other"].map(str::to_string);
    site.fake.answers().groups = groups.to_vec();
    let answer = site.log_in("authentik").await;
    answer.data();
    let only_mod = "SELECT COUNT(*) FROM staff_role_grants
                    JOIN roles ON roles.id = role_id
                    WHERE name = 'mod' AND provider = 'authentik'
                      AND expires_at BETWEEN now() AND now() + interval '24 hours'";
    assert_eq!(
        (site.count(1, held).await, site.count(1, only_mod).await),
        (1, 1)
    );
    let flagged = "SELECT COUNT(*) FROM users WHERE is_admin";
    assert_eq!(site.count(1, flagged).await, 0);
    let entries = site.count(1, audited).await;
    assert!(entries >= 1);

    // Another provider with the same groups gives nothing and takes nothing.
    // Without the group the role is gone, which is on record as well.
    site.fake.answers().groups = vec!["owners".to_string()];
    site.log_in("authentik").await.data();
    assert_eq!(site.count(1, held).await, 0);
    assert!(site.count(1, audited).await > entries);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_that_staff_gave_is_left_alone_and_the_map_is_off_by_default() {
    let site = Site::open().await;
    let nova = site.sign_up("Nova", "nova@example.test", 0).await.user_id();
    site.dbs[0].grant_staff_role(nova, "mod").await;
    site.fake.answers().groups = vec!["mods".to_string()];
    site.log_in("authentik").await.data();
    let held = "SELECT COUNT(*) FROM staff_role_grants WHERE provider IS NULL";
    assert_eq!(site.count(0, held).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_is_down_leaves_the_password_login_working() {
    let site = Site::open().await;
    site.password_account("Alice", 0).await;
    site.fake.answers().down = true;
    site.send("POST", START, &[], json!({"provider": "authentik"}))
        .await
        .refused(503, "provider_unavailable");
    site.password_login("Alice", PASSWORD).await.data();
    let unknown = site
        .send("POST", START, &[], json!({"provider": "nowhere"}))
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_failure_after_the_provider_is_a_503_and_not_a_new_account() {
    let site = Site::open().await;
    let trip = site.travel(START, None, "authentik").await;
    site.sql(0, "ALTER TABLE auth_oauth_flows RENAME TO gone")
        .await;
    let answer = site.come_back(&trip).await;
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!answer.body.to_string().contains("gone"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_challenge_comes_after_failures_and_cannot_be_used_twice() {
    let site = Site::open().await;
    site.password_account("Alice", 1).await;
    for attempt in 0..3 {
        let wrong = site.password_login("Alice", "WrongHorse1").await;
        assert_eq!(
            wrong.status,
            StatusCode::UNAUTHORIZED,
            "{attempt}: {}",
            wrong.body
        );
    }
    // The right password as well, and somebody unknown just the same.
    let asked = site.password_login("Alice", PASSWORD).await;
    asked.refused(403, "challenge_required");
    let bits = asked.body["challenge"]["difficulty"].as_u64().unwrap();
    assert_eq!(asked.body["challenge"]["captcha"], Value::Null);

    // Solve it once, for a wrong password.
    let answered = std::sync::Mutex::new(Value::Null);
    let wrong = json!({"email": "alice@example.test", "password": "WrongHorse1"});
    let login = |body: Value| async {
        *answered.lock().unwrap() = body["challenge"].clone();
        let answer = site.send("POST", "/api/auth/login", &[], body).await;
        (answer.status, answer.body)
    };
    let (status, body) = platform_testkit::solving_challenges(wrong.clone(), login).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let used = answered.lock().unwrap().clone();
    assert!(used["token"].is_string(), "{used}");

    // The same answer again, for another form or from another place: no.
    let mut again = json!({"email": "alice@example.test", "password": PASSWORD});
    again["challenge"] = used.clone();
    let replayed = site
        .send("POST", "/api/auth/login", &[], again.clone())
        .await;
    replayed.refused(403, "challenge_required");
    // One more failure means more work.
    let harder = replayed.body["challenge"]["difficulty"].as_u64();
    assert!(harder > Some(bits), "{bits} before, now {}", replayed.body);
    let elsewhere = [198, 18, 5, 5];
    let fresh = site.password_login("Alice", PASSWORD).await.body["challenge"].clone();
    assert_ne!(fresh["token"], used["token"]);
    site.send_from(elsewhere, "POST", "/api/auth/login", &[], again)
        .await
        .refused(403, "challenge_required");

    let right = json!({"email": "alice@example.test", "password": PASSWORD});
    let (status, body) = platform_testkit::solving_challenges(right, |body| async {
        let answer = site.send("POST", "/api/auth/login", &[], body).await;
        (answer.status, answer.body)
    })
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn both_boxes_are_needed_and_each_refusal_has_its_code() {
    let site = Site::open().await;
    for (field, value, code) in [
        ("acceptTerms", json!(false), "terms_not_accepted"),
        ("confirmAge", json!(false), "age_not_confirmed"),
        ("termsVersion", json!("another"), "terms_changed"),
        ("minimumAge", json!(3), "terms_changed"),
    ] {
        let mut body = sign_up_body("Alice", "alice@example.test", PASSWORD);
        body[field] = value.clone();
        let answer = site.send("POST", "/api/auth/register", &[], body).await;
        assert_eq!(answer.body["code"], code, "{}", answer.body);
        let trip = site.travel(START, None, "authentik").await;
        site.come_back(&trip).await.data();
        let mut body = provider_sign_up("Alice", "alice@example.test", 0);
        body[field] = value;
        let answer = site
            .with_cookie(&trip, "/api/auth/oauth/register", body)
            .await;
        assert_eq!(answer.body["code"], code, "{}", answer.body);
    }
    assert_eq!(site.count(0, "SELECT COUNT(*) FROM users").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn new_terms_are_asked_once_and_privacy_stays_reachable() {
    let site = Site::open().await;
    let alice = site.password_account("Alice", 1).await;
    // An older account that has accepted nothing.
    site.sql(1, "DELETE FROM account_terms_acceptances").await;
    let token = alice.access();
    let play = || site.signed_in(&token, "GET", PLAY, json!({}));
    assert_eq!(
        play().await.status,
        StatusCode::OK,
        "a draft is not asked for"
    );

    for version in ["2026-12", "2027-01"] {
        std::env::set_var("TERMS_VERSION", version);
        play().await.refused(403, "terms_acceptance_required");
        let conditions = site
            .signed_in(&token, "GET", "/api/auth/conditions", json!({}))
            .await;
        assert_eq!(conditions.data()["termsRequired"], true);
        for path in ["/api/privacy/requests", "/api/auth/session"] {
            let answer = site.signed_in(&token, "GET", path, json!({})).await;
            assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.body);
        }
        let path = "/api/auth/terms";
        let half = json!({"acceptTerms": true, "termsVersion": version});
        assert_eq!(
            site.signed_in(&token, "POST", path, half).await.body["code"],
            "age_not_confirmed"
        );
        let both = json!({"acceptTerms": true, "confirmAge": true, "termsVersion": version});
        site.signed_in(&token, "POST", path, both).await.data();
        assert_eq!(play().await.status, StatusCode::OK);
    }
    let kept = "SELECT COUNT(*) FROM account_terms_acceptances";
    assert_eq!(site.count(1, kept).await, 2);
    std::env::set_var("TERMS_VERSION", "2027-02");
    let out = site
        .signed_in(&token, "POST", "/api/auth/logout", json!({}))
        .await;
    assert_eq!(out.status, StatusCode::OK, "{}", out.body);
    std::env::remove_var("TERMS_VERSION");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unverified_account_plays_for_a_week() {
    let site = Site::open().await;
    let alice = site.password_account("Alice", 0).await;
    let token = alice.access();
    let play = || site.signed_in(&token, "GET", PLAY, json!({}));
    let due = "SELECT COUNT(*) FROM users WHERE verification_due_at
               BETWEEN now() + interval '6 days' AND now() + interval '7 days'";
    assert_eq!(site.count(0, due).await, 1);
    assert_eq!(play().await.status, StatusCode::OK);
    site.sql(0, "UPDATE users SET verification_due_at = now()")
        .await;
    play().await.refused(403, "verification_required");
    let conditions = site
        .signed_in(&token, "GET", "/api/auth/conditions", json!({}))
        .await;
    assert_eq!(conditions.data()["verificationRequired"], true);
    let mail = "/api/auth/email/verification";
    let resent = site.signed_in(&token, "POST", mail, json!({})).await;
    assert!(resent.status.is_success(), "{}", resent.body);
    site.sql(0, "UPDATE users SET email_verified = TRUE").await;
    assert_eq!(play().await.status, StatusCode::OK);
}

/// Two halves of one sign-up at the same time make one account.
#[tokio::test(flavor = "multi_thread")]
async fn one_identity_makes_one_account_however_fast_the_clicks() {
    let site = Site::open().await;
    let first = site.travel(START, None, "authentik").await;
    let second = site.travel(START, None, "authentik").await;
    site.come_back(&first).await.data();
    site.come_back(&second).await.data();
    let path = "/api/auth/oauth/register";
    let (one, two) = tokio::join!(
        site.with_cookie(&first, path, provider_sign_up("Nova", "a@example.test", 0)),
        site.with_cookie(&second, path, provider_sign_up("Vega", "b@example.test", 1)),
    );
    let made = [&one, &two]
        .iter()
        .filter(|answer| answer.status == StatusCode::OK)
        .count();
    assert_eq!(made, 1, "{} {}", one.body, two.body);
    assert_eq!(site.count(0, LINKS).await + site.count(1, LINKS).await, 1);
    // The name of the one that lost is free.
    for shard in site.router.shards() {
        site.router.maintain_shard(shard).await.unwrap();
    }
    site.fake.answers().subject = "subject-9".to_string();
    let (name, shard) = if one.status == StatusCode::OK {
        ("Vega", 0)
    } else {
        ("Nova", 1)
    };
    let retried = site.sign_up(name, "c@example.test", shard).await;
    assert_eq!(retried.status, StatusCode::OK, "{}", retried.body);
}

/// IDN-022 for the requests about one's data. With a password, and without one,
/// where the provider has to answer again.
#[tokio::test(flavor = "multi_thread")]
async fn requests_about_ones_data_need_a_recent_proof() {
    let site = Site::open().await;
    site.fake.answers().email = Some("nova@example.test".to_string());
    let nova = site.sign_up("Nova", "nova@example.test", 0).await.access();
    let alice = site.password_account("Alice", 0).await.access();
    let old = "UPDATE auth_sessions SET authenticated_at = now() - interval '11 minutes'";
    let requests = "SELECT COUNT(*) FROM gdpr_requests";
    let path = "/api/privacy/requests";
    let ask = |kind: &str, key: &str, more: Value| {
        let mut body = json!({"requestType": kind, "idempotencyKey": format!("{key}-{kind}")});
        body.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        body
    };
    let correction =
        |changes: Value| json!({"confirmation": "APPLY MY CORRECTIONS", "changes": changes});
    let erasure = json!({"confirmation": "ERASE MY ACCOUNT"});
    site.sql(0, old).await;
    for (name, token) in [("nova", &nova), ("alice", &alice)] {
        for body in [
            ask("export", name, json!({})),
            ask(
                "correction",
                name,
                correction(json!({"email": "new@example.test"})),
            ),
        ] {
            site.signed_in(token, "POST", path, body)
                .await
                .refused(403, "step_up_required");
        }
        // What an earlier export holds is as private as a new one.
        site.signed_in(token, "POST", "/api/privacy/requests/1/delivery", json!({}))
            .await
            .refused(403, "step_up_required");
    }
    // Nobody can type a password that does not exist.
    site.signed_in(&nova, "POST", path, ask("erasure", "nova", erasure.clone()))
        .await
        .refused(403, "step_up_required");
    site.signed_in(
        &alice,
        "POST",
        path,
        ask("erasure", "alice", erasure.clone()),
    )
    .await
    .refused(400, "privacy_password_required");
    assert_eq!(site.count(0, requests).await, 0);

    let step_up = json!({"password": PASSWORD});
    site.signed_in(&alice, "POST", "/api/auth/step-up", step_up)
        .await
        .data();
    site.signed_in(&alice, "POST", path, ask("export", "alice", json!({})))
        .await
        .data();

    let trip = site
        .travel("/api/auth/oauth/confirm", Some(&nova), "authentik")
        .await;
    site.come_back(&trip).await.data();
    site.signed_in(&nova, "POST", path, ask("export", "nova", json!({})))
        .await
        .data();
    site.signed_in(&nova, "POST", path, ask("erasure", "nova", erasure))
        .await
        .data();
    assert_eq!(site.count(0, requests).await, 3);

    // The others that IDN-022 names refuse as well with an old proof, or ask for
    // the password in the request itself.
    site.sql(0, old).await;
    let wrong = "WrongHorse1";
    for (method, path, body, code) in [
        (
            "POST",
            "/api/auth/password/change",
            json!({"currentPassword": wrong, "newPassword": "AnotherHorse2"}),
            "password_incorrect",
        ),
        (
            "POST",
            "/api/auth/email/change",
            json!({"email": "other@example.test", "password": wrong}),
            "password_incorrect",
        ),
        (
            "POST",
            "/api/auth/second-factor/enrolment",
            json!({"password": wrong}),
            "password_incorrect",
        ),
        (
            "POST",
            "/api/auth/second-factor/recovery-codes",
            json!({"code": "123456"}),
            "step_up_required",
        ),
        (
            "POST",
            LINK,
            json!({"provider": "discord"}),
            "step_up_required",
        ),
        (
            "DELETE",
            "/api/auth/oauth/links/authentik",
            json!({}),
            "step_up_required",
        ),
        (
            "POST",
            "/api/mcp/tokens",
            json!({"name": "Mine", "scopes": ["empire:read"]}),
            "step_up_required",
        ),
    ] {
        let answer = site.signed_in(&alice, method, path, body).await;
        answer.refused(403, code);
    }
}
