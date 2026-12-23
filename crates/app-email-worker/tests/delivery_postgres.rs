//! Who gets a message, when, and how often: email and SMS over local fakes.

mod support;

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use adapter_provider_email::EmailProvider;
use app_email_worker::EmailCarrier;
use app_sms_api::SmsCarrier;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, Mac};
use platform_auth::{refresh_token_digest, ActionTokenKey};
use platform_db::{
    notify, CommunicationActor, CommunicationEvidenceKey, NotificationInput,
    NotificationPreferenceChange, SmsSettings, StaffActor, COMMUNICATION_SCOPE_DISPATCH,
    COMMUNICATION_SCOPE_GLOBAL,
};
use platform_messages::{Carrier, Dispatcher, DispatcherSettings};
use serde_json::json;
use support::{turn, Behaviour, MailServer, Site, PASSWORD};

fn evidence_key() -> CommunicationEvidenceKey {
    CommunicationEvidenceKey::from_base64("dW5pdmVyc3VzLWxvY2FsLWV2aWRlbmNlLWtleS12MDE=").unwrap()
}

fn email_carrier(mail: &MailServer) -> Result<EmailCarrier, &'static str> {
    std::env::set_var("EMAIL_PROVIDER_URL", mail.url());
    std::env::set_var("EMAIL_FROM", "no-reply@universus.test");
    EmailCarrier::from_env()
}

fn dispatcher<C: Carrier>(
    site: &Site,
    carrier: Result<C, &'static str>,
    worker_id: &str,
    lease_seconds: i64,
) -> Arc<Dispatcher<C>> {
    Dispatcher::new(
        site.db.database(),
        carrier,
        Box::new(|| {
            CommunicationActor::authenticated_global_service(
                "service:mailer",
                [COMMUNICATION_SCOPE_DISPATCH, COMMUNICATION_SCOPE_GLOBAL],
            )
            .map_err(|_| "refused")
        }),
        evidence_key(),
        DispatcherSettings {
            universe_ids: None,
            worker_id: worker_id.into(),
            concurrency: 8,
            lease_seconds,
            poll_interval: Duration::from_millis(50),
            retry_base_seconds: 1,
        },
    )
}

async fn verified(site: &Site, name: &str) -> i32 {
    let id = site.register(name).await;
    site.sql
        .execute(
            "UPDATE users SET email_verified = TRUE WHERE id = $1",
            &[&id],
        )
        .await
        .unwrap();
    // The welcome message is not what these tests are about.
    site.sql
        .execute(
            "UPDATE communication_outbox SET state = 'suppressed', terminal_at = now(),
                    last_reason_code = 'test' WHERE user_id = $1",
            &[&id],
        )
        .await
        .unwrap();
    id
}

fn attack(user_id: i32) -> NotificationInput<'static> {
    NotificationInput {
        metadata: Some(json!({
            "event": "fleet-1",
            "target": {"kind": "planet", "galaxy": 1, "system": 2, "position": 3},
            "arrivesAt": 4_000_000_000_i64,
        })),
        ..NotificationInput::new(user_id, "under_attack", "Attack", "A fleet approaches")
    }
}

async fn switch(site: &Site, user_id: i32, type_name: &str, email: bool, sms: bool) {
    site.db
        .database()
        .update_notification_preference(
            user_id,
            type_name,
            NotificationPreferenceChange {
                email: Some(email),
                sms: Some(sms),
                ..NotificationPreferenceChange::default()
            },
        )
        .await
        .unwrap();
}

/// `state:reason` of every message to a player, oldest first, without those
/// that `verified` ended.
async fn states(site: &Site, user_id: i32) -> Vec<String> {
    site.sql
        .query(
            "SELECT state || ':' || COALESCE(last_reason_code, '') FROM communication_outbox
             WHERE user_id = $1 AND last_reason_code IS DISTINCT FROM 'test' ORDER BY id",
            &[&user_id],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

async fn due_now(site: &Site) {
    site.sql
        .execute(
            "UPDATE communication_outbox SET available_at = now() WHERE state = 'retry'",
            &[],
        )
        .await
        .unwrap();
}

async fn forgot(site: &Site, email: &str) {
    site.forget_attempts().await;
    let (status, _) = site
        .post("/api/auth/password/forgot", json!({ "email": email }))
        .await;
    assert_eq!(status, 202);
}

#[tokio::test(flavor = "multi_thread")]
async fn notices_need_consent_and_one_click_ends_them_but_not_security_mail() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let user_id = verified(&site, "Alice").await;
    let address = "alice@example.test";
    let database = site.db.database();
    site.sql
        .execute(
            "UPDATE planets SET name = '<b>Base & more', galaxy = 1, system = 2, position = 3
             WHERE user_id = $1",
            &[&user_id],
        )
        .await
        .unwrap();

    // Without consent nothing is queued.
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    assert!(states(&site, user_id).await.is_empty());

    switch(&site, user_id, "under_attack", true, false).await;
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    email.run_once().await;
    let notice = mail.wait(address, 1).await;
    assert_eq!(notice.subject(), "A hostile fleet is approaching");
    assert!(notice.text.contains("<b>Base & more [1:2:3]"));
    assert!(notice.html.contains("&lt;b&gt;Base &amp; more [1:2:3]"));
    assert_eq!(
        notice.headers["list-unsubscribe-post"],
        "List-Unsubscribe=One-Click"
    );
    let link = notice.headers["list-unsubscribe"]
        .trim_matches(['<', '>'])
        .to_string();
    assert!(link.starts_with(&site.url), "{link}");

    // Opening the link changes nothing; mail scanners do that.
    let page = site.http.get(&link).send().await.unwrap();
    assert_eq!(page.status(), 200);
    let page = page.text().await.unwrap();
    assert!(page.contains("<form method=\"post\""), "{page}");
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    email.run_once().await;
    assert_eq!(mail.mails_to(address).len(), 2);

    // A changed token does nothing, and a session does not help.
    let forged = link.replace("shard-1.", "shard-1.1");
    let session = site.login(address, PASSWORD).await.unwrap();
    let refused = site
        .http
        .post(&forged)
        .header("cookie", format!("universus_token={session}"))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);

    // As a mail program does it: no login, no origin. Twice is harmless.
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    for _ in 0..2 {
        let done = site
            .http
            .post(&link)
            .header("content-type", "application/x-www-form-urlencoded")
            .body("List-Unsubscribe=One-Click")
            .send()
            .await
            .unwrap();
        assert_eq!(done.status(), 200);
    }
    // The one that was already waiting is not sent either.
    email.run_once().await;
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    email.run_once().await;
    assert_eq!(mail.mails_to(address).len(), 2);
    assert_eq!(
        states(&site, user_id).await,
        ["sent:", "sent:", "suppressed:consent_missing"],
        "the settings now say that emails are off"
    );

    // Security messages still go out.
    forgot(&site, address).await;
    email.run_once().await;
    let reset = mail.wait(address, 3).await;
    assert!(!reset.headers.contains_key("list-unsubscribe"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receipt_needs_no_consent_but_other_purchase_notices_do() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let user_id = verified(&site, "Alice").await;
    let database = site.db.database();
    let receipt = NotificationInput {
        metadata: Some(
            json!({"order": "A-1", "item": "500 Dark Matter", "amount": "4.99",
                              "currency": "EUR", "paidAt": 0}),
        ),
        ..NotificationInput::new(user_id, "purchase_receipt", "Receipt", "Paid")
    };
    database.create_notification(&receipt).await.unwrap();
    let notice = NotificationInput::new(user_id, "purchase_notice", "Refund", "Refunded");
    database.create_notification(&notice).await.unwrap();
    email.run_once().await;
    let mails = mail.mails_to("alice@example.test");
    assert_eq!(mails.len(), 1);
    let text = &mails[0].text;
    assert!(
        text.contains("4.99\u{a0}EUR") && text.contains("500 Dark Matter"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_message_is_announced_without_its_text() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let alice = verified(&site, "Alice").await;
    let bobby = verified(&site, "Bobby").await;
    switch(&site, bobby, "private_message", true, false).await;
    site.db
        .database()
        .send_player_message(
            alice,
            &platform_db::MessageSendInput {
                command_id: "send-0001",
                recipient: "Bobby",
                subject: "Secret plan",
                body: "We attack at dawn",
            },
        )
        .await
        .unwrap();
    email.run_once().await;
    let notice = mail.wait("bobby@example.test", 1).await;
    assert!(
        notice.text.contains("Alice wrote to you."),
        "{}",
        notice.text
    );
    assert!(!notice.text.contains("dawn") && !notice.text.contains("Secret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_notices_becomes_one_message() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let user_id = verified(&site, "Alice").await;
    switch(&site, user_id, "under_attack", true, false).await;
    let database = site.db.database();
    for _ in 0..12 {
        database
            .create_notification(&attack(user_id))
            .await
            .unwrap();
    }
    for _ in 0..3 {
        email.run_once().await;
        due_now(&site).await;
    }
    let mails = mail.mails_to("alice@example.test");
    assert_eq!(mails.len(), 1, "{:?}", states(&site, user_id).await);
    assert_eq!(mails[0].subject(), "12 new notifications");
    // The next one waits until the minute is over.
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    email.run_once().await;
    assert_eq!(
        states(&site, user_id).await.last().unwrap(),
        "retry:grouping"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_provider_holds_up_nobody_else() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let slow = verified(&site, "Slow").await;
    verified(&site, "Quick").await;
    mail.set(
        "slow@example.test",
        Some(Behaviour::Slow(Duration::from_secs(6))),
    );
    switch(&site, slow, "combat_report", true, false).await;
    for _ in 0..9 {
        site.db
            .database()
            .create_notification(&NotificationInput::new(
                slow,
                "combat_report",
                "Report",
                "x",
            ))
            .await
            .unwrap();
    }
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(Arc::clone(&email).run(stopped));
    // The slots for such messages are now taken by the slow one.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let started = Instant::now();
    forgot(&site, "quick@example.test").await;
    mail.wait("quick@example.test", 1).await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(mail.mails_to("slow@example.test").is_empty());
    // Stopping waits for the messages on their way, so none is sent twice.
    stop.send(true).unwrap();
    running.await.unwrap();
    assert_eq!(
        states(&site, slow)
            .await
            .iter()
            .filter(|state| *state == "sent:")
            .count(),
        6
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_are_retried_and_an_unknown_address_gets_nothing_more() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let user_id = verified(&site, "Alice").await;
    let address = "alice@example.test";

    // Refused for the moment: tried again, and the attempt counts.
    mail.set(address, Some(Behaviour::Refuse("451 4.3.0 later")));
    forgot(&site, address).await;
    email.run_once().await;
    assert_eq!(states(&site, user_id).await, ["retry:provider_deferred"]);
    assert_eq!(email.report().state, "failing");
    assert_eq!(
        site.count("SELECT attempts::BIGINT FROM communication_outbox WHERE state = 'retry'")
            .await,
        1
    );

    // Taken, but the answer is lost: sent again with the same Message-ID. SMTP
    // offers nothing better.
    mail.set(address, Some(Behaviour::TakeAndVanish));
    due_now(&site).await;
    email.run_once().await;
    mail.set(address, None);
    due_now(&site).await;
    email.run_once().await;
    let mails = mail.mails_to(address);
    assert_eq!(mails.len(), 2);
    assert_eq!(
        mails[0].headers["message-id"],
        mails[1].headers["message-id"]
    );
    assert_eq!(states(&site, user_id).await, ["sent:"]);
    assert_eq!(email.report().state, "ready");

    // Refused for good: this message ends, and the address is blocked.
    mail.set(address, Some(Behaviour::Refuse("550 5.1.1 no such user")));
    forgot(&site, address).await;
    email.run_once().await;
    mail.set(address, None);
    forgot(&site, address).await;
    email.run_once().await;
    assert_eq!(
        states(&site, user_id).await[1..],
        ["dead:address_unknown", "suppressed:address_blocked"]
    );
    assert_eq!(mail.mails_to(address).len(), 2);

    // Staff can lift the block, with a reason, and it is recorded.
    let staff = staff(&site).await;
    let database = site.db.database();
    let lift = |reason: &'static str| {
        let (database, staff) = (database.clone(), staff.clone());
        async move {
            database
                .clear_email_block(&staff, 1, user_id, reason, &evidence_key())
                .await
        }
    };
    lift("The mailbox works again").await.unwrap();
    assert!(lift("again").await.is_err());
    forgot(&site, address).await;
    email.run_once().await;
    assert_eq!(mail.mails_to(address).len(), 3);
}

async fn staff(site: &Site) -> StaffActor {
    let id = site.register("Warden").await;
    site.db.grant_staff_role(id, "superadmin").await;
    site.login("warden@example.test", PASSWORD).await.unwrap();
    let session: String = site
        .sql
        .query_one(
            "SELECT session_id::TEXT FROM auth_sessions WHERE user_id = $1
             ORDER BY created_at DESC LIMIT 1",
            &[&id],
        )
        .await
        .unwrap()
        .get(0);
    site.db.open_staff_session(&session).await;
    StaffActor::session(id, &session, None)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_message_is_queued_again_once_and_dead_links_are_not_sent() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let user_id = verified(&site, "Alice").await;
    let address = "alice@example.test";
    let staff = staff(&site).await;
    let database = site.db.database();

    mail.set(address, Some(Behaviour::Refuse("554 5.6.0 not today")));
    forgot(&site, address).await;
    email.run_once().await;
    assert_eq!(states(&site, user_id).await, ["dead:provider_rejected"]);
    let message = site
        .count("SELECT id FROM communication_outbox WHERE state = 'dead'")
        .await;
    let requeue =
        || database.requeue_dead_communication(&staff, 1, message, "Provider repaired", KEY.get());
    requeue().await.unwrap();
    assert!(requeue().await.is_err(), "not dead any more");
    email.run_once().await;
    assert_eq!(states(&site, user_id).await, ["dead:provider_rejected"]);
    assert!(requeue().await.is_err(), "once only");
    assert_eq!(
        site.count(
            "SELECT COUNT(*) FROM communication_outbox_events WHERE event_type = 'requeued'"
        )
        .await,
        1
    );
    let audited = "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'communication.requeue'";
    assert!(site.count(audited).await >= 1);

    // A link that is no longer valid, or almost, is not worth a message.
    mail.set(address, None);
    for change in [
        "expires_at = now() + interval '5 seconds'",
        "revoked_at = now()",
    ] {
        forgot(&site, address).await;
        site.sql
            .batch_execute(&format!(
                "UPDATE auth_action_tokens SET {change} WHERE consumed_at IS NULL"
            ))
            .await
            .unwrap();
        email.run_once().await;
        assert_eq!(
            states(&site, user_id).await.last().unwrap(),
            "suppressed:link_not_usable"
        );
    }
    assert!(mail.mails_to(address).is_empty());
}

static KEY: Key = Key(std::sync::OnceLock::new());
struct Key(std::sync::OnceLock<CommunicationEvidenceKey>);
impl Key {
    fn get(&self) -> &CommunicationEvidenceKey {
        self.0.get_or_init(evidence_key)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_services_and_a_crash_do_not_send_twice() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let first = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let second = dispatcher(&site, email_carrier(&mail), "worker-2", 30);
    for index in 0..12 {
        verified(&site, &format!("Player{index}")).await;
        forgot(&site, &format!("player{index}@example.test")).await;
    }
    tokio::join!(first.run_once(), second.run_once());
    assert_eq!(mail.mails.lock().unwrap().len(), 12);
    for index in 0..12 {
        assert_eq!(
            mail.mails_to(&format!("player{index}@example.test")).len(),
            1
        );
    }

    // Claimed by a service that then died before it sent anything: another one
    // takes over when the lease ends, and no attempt was used up.
    forgot(&site, "player0@example.test").await;
    site.sql
        .batch_execute(
            "UPDATE communication_outbox SET state = 'leased', lease_owner = 'worker-gone',
                    lease_until = now() - interval '1 second' WHERE state = 'pending'",
        )
        .await
        .unwrap();
    first.run_once().await;
    assert_eq!(mail.mails_to("player0@example.test").len(), 2);
    assert_eq!(
        site.count("SELECT MAX(attempts)::BIGINT FROM communication_outbox")
            .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_provider_the_channel_is_off_and_says_so() {
    let _turn = turn().await;
    let site = Site::open().await;
    std::env::remove_var("EMAIL_PROVIDER_URL");
    std::env::remove_var("SMS_PROVIDER_URL");
    assert!(EmailProvider::from_env().unwrap().is_none());
    let email = dispatcher(&site, EmailCarrier::from_env(), "worker-1", 30);
    let sms = dispatcher(&site, SmsCarrier::from_env(), "worker-2", 30);
    let user_id = site.register("Alice").await;
    assert_eq!(email.run_once().await, 0);
    email.upkeep().await;
    sms.upkeep().await;
    // The message stays, and is sent if a provider comes in time.
    assert_eq!(states(&site, user_id).await, ["pending:"]);
    let statuses = site
        .db
        .database()
        .communication_channel_statuses()
        .await
        .unwrap();
    assert_eq!(statuses.len(), 2);
    for status in statuses {
        assert_eq!(status.state, "off");
        assert_eq!(status.reason.as_deref(), Some("provider_not_configured"));
        assert!(status.current);
    }
    site.sql
        .batch_execute(
            "UPDATE communication_outbox SET created_at = now() - interval '4 days',
                    expires_at = now() - interval '1 day'",
        )
        .await
        .unwrap();
    email.upkeep().await;
    assert_eq!(states(&site, user_id).await, ["suppressed:message_expired"]);
    // Players cannot enter a number while SMS is off.
    let session = site.login("alice@example.test", PASSWORD).await.unwrap();
    let (status, body) = site
        .call(
            "POST",
            "/api/account/phone",
            Some(&session),
            json!({"number": "+351 912 345 678"}),
        )
        .await;
    assert_eq!((status, &body["code"]), (409, &json!("sms_off")), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn trouble_with_the_outbox_never_costs_the_notification() {
    let _turn = turn().await;
    let site = Site::open().await;
    let user_id = verified(&site, "Alice").await;
    switch(&site, user_id, "under_attack", true, false).await;
    site.sql
        .batch_execute("ALTER TABLE communication_outbox RENAME TO communication_outbox_away")
        .await
        .unwrap();
    let mut client = site.db.client().await;
    let transaction = client.transaction().await.unwrap();
    notify(&transaction, &attack(user_id)).await.unwrap();
    transaction
        .execute(
            "UPDATE users SET language = 'fr-FR' WHERE id = $1",
            &[&user_id],
        )
        .await
        .expect("the transaction of the battle goes on");
    transaction.commit().await.unwrap();
    assert_eq!(site.count("SELECT COUNT(*) FROM notifications").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn simultaneous_battles_do_not_wait_for_each_other_in_a_ring() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mut players = Vec::new();
    for name in ["Alice", "Bobby"] {
        let id = verified(&site, name).await;
        switch(&site, id, "under_attack", true, false).await;
        players.push(id);
    }
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let mut battles = Vec::new();
    // Each notifies both, in opposite order, and is inside at the same time.
    for order in [[players[0], players[1]], [players[1], players[0]]] {
        let mut client = site.db.client().await;
        let barrier = Arc::clone(&barrier);
        battles.push(tokio::spawn(async move {
            let transaction = client.transaction().await.unwrap();
            notify(&transaction, &attack(order[0])).await.unwrap();
            barrier.wait().await;
            notify(&transaction, &attack(order[1])).await.unwrap();
            transaction.commit().await.unwrap();
        }));
    }
    for battle in battles {
        tokio::time::timeout(Duration::from_secs(10), battle)
            .await
            .expect("no deadlock")
            .unwrap();
    }
    assert_eq!(
        site.count("SELECT COUNT(*) FROM communication_outbox WHERE state = 'pending'")
            .await,
        4
    );
}

/// Takes the forms of Twilio and answers with a status.
struct SmsServer {
    url: String,
    forms: Arc<Mutex<Vec<String>>>,
    status: Arc<Mutex<&'static str>>,
}

impl SmsServer {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            forms: Arc::default(),
            status: Arc::new(Mutex::new("201 Created")),
        };
        let (forms, status) = (Arc::clone(&server.forms), Arc::clone(&server.status));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut chunk = [0; 2048];
                let body = loop {
                    let read = stream.read(&mut chunk).unwrap_or(0);
                    request.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&request).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        assert!(read > 0);
                        continue;
                    };
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .map(|length| length.parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break body.to_string();
                    }
                };
                let status = *status.lock().unwrap();
                let mut forms = forms.lock().unwrap();
                forms.push(body);
                let answer = format!("{{\"sid\":\"SM{:06}\"}}", forms.len());
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        });
        server
    }

    fn sent(&self) -> Vec<String> {
        self.forms.lock().unwrap().clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sms_needs_a_verified_number_and_stays_within_its_limits() {
    let _turn = turn().await;
    let site = Site::open().await;
    let provider = SmsServer::start();
    for (name, value) in [
        ("SMS_PROVIDER_URL", provider.url.as_str()),
        ("SMS_PROVIDER_BEARER_TOKEN", "account-token-of-the-test"),
        ("SMS_ACCOUNT_SID", "ACtest0001"),
        ("SMS_FROM", "+12065550100"),
        ("SMS_WEBHOOK_SECRET", "account-token-of-the-test"),
    ] {
        std::env::set_var(name, value);
    }
    let sms = dispatcher(&site, SmsCarrier::from_env(), "sms-1", 30);
    sms.upkeep().await;
    let user_id = verified(&site, "Alice").await;
    let session = site.login("alice@example.test", PASSWORD).await.unwrap();
    let call = |method: &'static str, path: &'static str, body| {
        site.call(method, path, Some(&session), body)
    };
    let number = json!({"number": "+351 912 345 678"});

    // Off until staff switch it on, and then only for the countries they chose.
    let (status, body) = call("POST", "/api/account/phone", number.clone()).await;
    assert_eq!((status, &body["code"]), (409, &json!("sms_off")));
    let staff = staff(&site).await;
    let database = site.db.database();
    let settings = |player_daily_micros| SmsSettings {
        enabled: true,
        part_price_micros: 100_000,
        player_daily_micros,
        player_monthly_micros: 3_000_000,
        total_daily_micros: 10_000_000,
        total_monthly_micros: 100_000_000,
        allowed_prefixes: vec!["+351".into()],
    };
    database
        .set_sms_settings(&staff, &settings(300_000), "Launch in Portugal")
        .await
        .unwrap();
    let foreign = json!({"number": "+12065550123"});
    let (status, _) = call("POST", "/api/account/phone", foreign).await;
    assert_eq!(status, 422);

    // The right code verifies the number; five wrong ones end the request.
    let (status, body) = call("POST", "/api/account/phone", number.clone()).await;
    assert_eq!(status, 202, "{body}");
    sms.run_once().await;
    let code_in = |form: &str| {
        form.split(|letter: char| !letter.is_ascii_digit())
            .find(|word| word.len() == 6)
            .unwrap()
            .to_string()
    };
    let first = provider.sent().remove(0);
    assert!(first.starts_with("To=%2B351912345678&From=%2B12065550100&Body="));
    let code = code_in(first.split_once("Body=").unwrap().1);
    assert!(!site.dump().await.contains(&code), "code in the database");
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..5 {
        let (status, body) =
            call("POST", "/api/account/phone/verify", json!({"code": wrong})).await;
        assert_eq!((status, &body["code"]), (422, &json!("code_wrong")));
    }
    let (status, _) = call("POST", "/api/account/phone/verify", json!({ "code": code })).await;
    assert_eq!(status, 409, "too many wrong codes");
    let (status, _) = call("POST", "/api/account/phone", number.clone()).await;
    assert_eq!(status, 202);
    sms.run_once().await;
    let second = provider.sent().remove(1);
    let code = code_in(second.split_once("Body=").unwrap().1);
    let (status, body) = call("POST", "/api/account/phone/verify", json!({ "code": code })).await;
    assert_eq!(status, 200, "{body}");
    let (_, body) = call("GET", "/api/account/phone", json!(null)).await;
    assert!(!body.to_string().contains("912345678"), "{body}");
    assert_eq!(body["data"]["consent"], true);

    // An attack warning, but only for a type that is switched on, and only
    // until the player's limit for the day: two codes and one warning.
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    sms.run_once().await;
    assert_eq!(provider.sent().len(), 2);
    switch(&site, user_id, "under_attack", false, true).await;
    for _ in 0..2 {
        database
            .create_notification(&attack(user_id))
            .await
            .unwrap();
    }
    sms.run_once().await;
    assert_eq!(provider.sent().len(), 3);
    assert_eq!(
        site.count(
            "SELECT COUNT(*) FROM communication_outbox
             WHERE last_reason_code = 'sms_player_daily_limit'"
        )
        .await,
        1
    );

    // An SMS whose result is unknown is not sent again; one that surely was
    // refused costs nothing.
    database
        .set_sms_settings(&staff, &settings(2_000_000), "More for the test")
        .await
        .unwrap();
    let spent = "SELECT COUNT(*) FROM communication_sms_spend";
    *provider.status.lock().unwrap() = "500 Oops";
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    sms.run_once().await;
    due_now(&site).await;
    sms.run_once().await;
    assert_eq!((provider.sent().len(), site.count(spent).await), (4, 4));
    *provider.status.lock().unwrap() = "429 Too Many Requests";
    database
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    sms.run_once().await;
    assert_eq!((provider.sent().len(), site.count(spent).await), (5, 4));
    *provider.status.lock().unwrap() = "201 Created";

    // STOP, signed by the provider, ends everything to that number.
    let form = [("Body", "Stop"), ("From", "+351912345678")];
    let url = format!("{}/game-api/api/webhooks/sms", site.url);
    let mut mac = <Hmac<sha1::Sha1>>::new_from_slice(b"account-token-of-the-test").unwrap();
    mac.update(format!("{url}BodyStopFrom+351912345678").as_bytes());
    let signature = STANDARD.encode(mac.finalize().into_bytes());
    for (signature, expected) in [("AAAA", 403), (signature.as_str(), 200)] {
        let answer = site
            .http
            .post(&url)
            .header("x-twilio-signature", signature)
            .form(&form)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), expected);
    }
    due_now(&site).await;
    sms.run_once().await;
    assert_eq!(provider.sent().len(), 5);
    let (_, body) = call("GET", "/api/account/phone", json!(null)).await;
    assert_eq!(body["data"]["consent"], false);
    let (status, _) = call("DELETE", "/api/account/phone", json!(null)).await;
    assert_eq!(status, 200);
    let dump = site.dump().await;
    assert!(!dump.contains("+351912345678"), "number remains");
    std::env::remove_var("SMS_WEBHOOK_SECRET");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_complaint_stops_notices_but_not_security_mail() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let user_id = verified(&site, "Alice").await;
    switch(&site, user_id, "under_attack", true, false).await;
    let url = format!("{}/game-api/api/webhooks/email", site.url);
    let body = json!({"kind": "complaint", "email": "Alice@example.test"}).to_string();
    let report = |signature: String| {
        site.http
            .post(&url)
            .header("x-universus-signature", signature)
            .body(body.clone())
            .send()
    };
    // Without a secret there is no such route.
    std::env::remove_var("EMAIL_WEBHOOK_SECRET");
    assert_eq!(report(String::new()).await.unwrap().status(), 404);
    std::env::set_var("EMAIL_WEBHOOK_SECRET", "a-secret-of-the-test");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let sign = |secret: &[u8]| {
        let mut mac = <Hmac<sha2::Sha256>>::new_from_slice(secret).unwrap();
        mac.update(format!("{now}.{body}").as_bytes());
        let hex: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("t={now},v1={hex}")
    };
    assert_eq!(report(sign(b"another")).await.unwrap().status(), 403);
    assert_eq!(
        report(sign(b"a-secret-of-the-test"))
            .await
            .unwrap()
            .status(),
        204
    );
    site.db
        .database()
        .create_notification(&attack(user_id))
        .await
        .unwrap();
    forgot(&site, "alice@example.test").await;
    email.run_once().await;
    assert_eq!(
        states(&site, user_id).await,
        ["suppressed:address_blocked", "sent:"]
    );
    assert_eq!(mail.mails_to("alice@example.test").len(), 1);
    std::env::remove_var("EMAIL_WEBHOOK_SECRET");
}

#[test]
fn the_sms_service_cannot_make_link_tokens() {
    let links = ActionTokenKey::new(vec![1; 32]).unwrap();
    let codes = ActionTokenKey::new(vec![2; 32]).unwrap();
    let seed = links.generate("password_reset");
    let forged = codes.token("password_reset", &seed.event_id);
    assert_ne!(refresh_token_digest(&forged).to_vec(), seed.token_digest);
}

/// IDN-005: one notice and one email before the seven days are over.
#[tokio::test(flavor = "multi_thread")]
async fn an_unverified_player_is_warned_once_before_the_limit() {
    let _turn = turn().await;
    let site = Site::open().await;
    let mail = MailServer::start().await;
    let email = dispatcher(&site, email_carrier(&mail), "worker-1", 30);
    let database = site.db.database();
    // Told; too early; verified; too late; and verified after the warning.
    let mut ids = Vec::new();
    for (name, due) in [
        ("Soon", "47 hours"),
        ("Early", "49 hours"),
        ("Done", "1 hour"),
        ("Late", "-1 hour"),
        ("Between", "1 hour"),
    ] {
        let id = verified(&site, name).await;
        if name != "Done" {
            site.sql
                .execute(
                    "UPDATE users SET email_verified = FALSE WHERE id = $1",
                    &[&id],
                )
                .await
                .unwrap();
        }
        // Shortly before the next minute: rounding up would tell another one.
        site.sql
            .execute(
                "UPDATE users SET verification_due_at =
                    date_trunc('minute', now() + $2::TEXT::INTERVAL) + INTERVAL '59.7 seconds'
                 WHERE id = $1",
                &[&id, &due],
            )
            .await
            .unwrap();
        ids.push(id);
    }
    // Two schedulers at once, and again later.
    let (first, second) = tokio::join!(
        database.warn_unverified_accounts(2, 100),
        database.warn_unverified_accounts(2, 100)
    );
    assert_eq!(first.unwrap() + second.unwrap(), 2);
    assert_eq!(database.warn_unverified_accounts(2, 100).await, Ok(0));
    platform_testkit::verify_address(&site.sql, ids[4]).await;
    email.run_once().await;

    let warning = mail.wait("soon@example.test", 1).await;
    assert_eq!(warning.subject(), "Confirm your email address soon");
    // The mail writes the time as its language does, the server in its own way.
    let limit = site
        .sql
        .query_one(
            "SELECT to_char(due, 'FMMonth FMDD, YYYY, HH24:MI') || ' UTC',
                    to_char(due, 'YYYY-MM-DD HH24:MI') || ' UTC'
             FROM (SELECT verification_due_at AT TIME ZONE 'UTC' AS due
                   FROM users WHERE id = $1) AS player",
            &[&ids[0]],
        )
        .await
        .unwrap();
    let (in_mail, due): (String, String) = (limit.get(0), limit.get(1));
    assert!(warning.text.contains(&in_mail), "{}", warning.text);
    assert_eq!(
        warning.link(&site.url),
        format!("{}/account/email", site.url)
    );
    assert!(!warning.headers.contains_key("list-unsubscribe"));
    let mut notices = Vec::new();
    for id in &ids {
        let rows = site
            .sql
            .query(
                "SELECT to_char(to_timestamp((metadata->>'dueAt')::BIGINT) AT TIME ZONE 'UTC',
                                'YYYY-MM-DD HH24:MI') || ' UTC', metadata->>'event'
                 FROM notifications AS entry
                 JOIN notification_types AS types ON types.id = entry.notification_type_id
                 WHERE user_id = $1 AND type_name = 'verification_reminder'",
                &[id],
            )
            .await
            .unwrap();
        notices.push(rows.len());
        if *id == ids[0] {
            assert_eq!(rows[0].get::<_, String>(0), due);
            assert_eq!(rows[0].get::<_, String>(1), "verification_reminder");
        }
    }
    assert_eq!(notices, [1, 0, 0, 0, 1]);
    assert_eq!(states(&site, ids[0]).await, ["sent:"]);
    for id in &ids[1..4] {
        assert!(states(&site, *id).await.is_empty());
    }
    assert_eq!(states(&site, ids[4]).await, ["suppressed:already_verified"]);
    assert_eq!(mail.mails.lock().unwrap().len(), 1);

    // Another address, verified anew, has a limit and a warning of its own.
    for change in [
        "email_verified = TRUE",
        "email_verified = FALSE",
        "verification_due_at = now() + interval '1 hour'",
    ] {
        site.sql
            .execute(
                &format!("UPDATE users SET {change} WHERE id = $1"),
                &[&ids[0]],
            )
            .await
            .unwrap();
    }
    assert_eq!(database.warn_unverified_accounts(2, 100).await, Ok(1));
}
