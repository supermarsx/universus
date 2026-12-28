//! Messages, blocks and reports on the migrated schema (MSG-001 to MSG-008).

use std::collections::BTreeSet;

use game_messaging::{MessageKind, ReportReason};
use platform_db::{
    open_reported_message, player_has_blocked, AccountCreateInput, AllianceCircularInput,
    AllianceFoundInput, BlockArea, BlockScope, BlockTarget, CommunicationEvidenceKey, Database,
    MessageBox, MessageRow, MessageSendInput, MessageSendResult, MessagingError,
    PrivacyAdminDecision, PrivacyAdminDecisionInput, PrivacyRequestCreateInput, PrivacyRequestType,
    ReportedConversation,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

#[tokio::test]
async fn sender_corrections_keep_reported_versions_and_obey_blocks() {
    let world = World::new().await;
    let db = &world.database;
    let anna = world.player("Anna").await;
    let ben = world.player("Ben").await;
    let context = world.send(anna, "Ben", "k1").await;
    let id = world.send(anna, "Ben", "k2").await;
    let case = db
        .report_player_message(ben, id, ReportReason::Spam, None)
        .await
        .unwrap();
    let evidence = world.open_case(case).await.unwrap().messages;
    assert_eq!(evidence.len(), 2);
    assert!(matches!(
        db.edit_player_message(anna, id, "Hi", "https://example.com")
            .await,
        Err(MessagingError::Invalid(_))
    ));
    for message in [context, id] {
        db.edit_player_message(anna, message, "Correction", "New text")
            .await
            .unwrap();
    }
    assert_eq!(world.open_case(case).await.unwrap().messages, evidence);
    db.block_player(ben, BlockTarget::Id(anna), BlockScope::Messages, None)
        .await
        .unwrap();
    assert_eq!(
        db.edit_player_message(anna, id, "Again", "New text").await,
        Err(MessagingError::Undeliverable)
    );
    db.retract_player_message(anna, id).await.unwrap();
    assert_eq!(world.open_case(case).await.unwrap().messages, evidence);
    assert!(
        world
            .try_send(anna, "Ben", "k2", "text of k2")
            .await
            .unwrap()
            .already_sent
    );
    assert_eq!(world.ids(anna, MessageBox::Outbox).await, vec![context]);
    assert_eq!(world.ids(ben, MessageBox::Inbox).await, vec![context]);
    for event in ["message.edited", "message.retracted"] {
        assert_eq!(
            world
                .number(&format!(
                    "SELECT count(DISTINCT user_id) FROM live_events WHERE event_type='{event}'
            AND payload=jsonb_build_object('messageId',{id}) AND user_id IN ({anna},{ben})"
                ))
                .await,
            2
        );
    }
}

#[tokio::test]
async fn racing_report_and_correction_keep_one_complete_version() {
    let world = World::new().await;
    let db = &world.database;
    let anna = world.player("Anna").await;
    let ben = world.player("Ben").await;
    let id = world.send(anna, "Ben", "k1").await;
    let (report, edit) = tokio::join!(
        db.report_player_message(ben, id, ReportReason::Spam, None),
        db.edit_player_message(anna, id, "Second", "Second version")
    );
    edit.unwrap();
    let case = report.unwrap();
    let evidence = world.open_case(case).await.unwrap().messages;
    assert_eq!(evidence.len(), 1);
    let line = &evidence[0];
    assert!(matches!(
        (line.subject.as_str(), line.body.as_str()),
        ("Subject", "text of k1") | ("Second", "Second version")
    ));
    db.retract_player_message(anna, id).await.unwrap();
    assert_eq!(world.open_case(case).await.unwrap().messages, evidence);
}

struct World {
    db: TestDatabase,
    database: Database,
    client: Client,
}

impl World {
    async fn new() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        let client = db.client().await;
        Self {
            db,
            database,
            client,
        }
    }

    /// A player who may write to others.
    async fn player(&self, name: &str) -> i32 {
        let id = self.unverified_player(name).await;
        platform_testkit::verify_address(&self.client, id).await;
        id
    }

    async fn unverified_player(&self, name: &str) -> i32 {
        self.database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{name}@example.com"),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap()
            .id
            .parse()
            .unwrap()
    }

    async fn try_send(
        &self,
        from: i32,
        to: &str,
        key: &str,
        body: &str,
    ) -> Result<MessageSendResult, MessagingError> {
        self.database
            .send_player_message(from, &message(to, key, body))
            .await
    }

    async fn send(&self, from: i32, to: &str, key: &str) -> i32 {
        self.try_send(from, to, key, &format!("text of {key}"))
            .await
            .unwrap()
            .message_id
    }

    async fn list(&self, player: i32, message_box: MessageBox) -> Vec<MessageRow> {
        self.database
            .list_player_messages(player, message_box, None, None, 100)
            .await
            .unwrap()
    }

    async fn ids(&self, player: i32, message_box: MessageBox) -> Vec<i32> {
        self.list(player, message_box)
            .await
            .iter()
            .map(|message| message.id)
            .collect()
    }

    async fn number(&self, sql: &str) -> i64 {
        self.client.query_one(sql, &[]).await.unwrap().get(0)
    }

    async fn no_send_limit(&self) {
        self.client
            .execute(
                "UPDATE config_parameters SET current_value = '1000'
                 WHERE parameter_key = 'messages.per_minute'",
                &[],
            )
            .await
            .unwrap();
    }

    /// Moves a player to a second universe.
    async fn move_away(&self, player: i32) {
        self.client
            .batch_execute(&format!(
                "INSERT INTO universes (id, name, speed) VALUES (2, 'Other', 1);
                 SET session_replication_role = replica;
                 UPDATE users SET universe_id = 2 WHERE id = {player};
                 SET session_replication_role = DEFAULT;"
            ))
            .await
            .unwrap();
    }

    async fn open_case(&self, case: i64) -> Result<ReportedConversation, MessagingError> {
        let mut client = self.db.client().await;
        let transaction = client.transaction().await.unwrap();
        let conversation = open_reported_message(&transaction, case, 1).await?;
        transaction.commit().await.unwrap();
        Ok(conversation)
    }

    async fn erase(&self, player: i32) {
        let key = format!("messaging-erasure-{player}");
        let request = self
            .database
            .create_privacy_request(PrivacyRequestCreateInput {
                universe_id: 1,
                user_id: player,
                request_type: PrivacyRequestType::Erasure,
                idempotency_key: key,
                request_source: "integration_test".to_string(),
                requester_ip_digest: None,
                encrypted_payload: None,
                erasure_cooling_off_seconds: Some(0),
            })
            .await
            .unwrap();
        for admin in ["PrivacyOne", "PrivacyTwo"] {
            let admin_user_id = self
                .client
                .query_one(
                    "INSERT INTO users (username, email, password_hash, universe_id)
                     VALUES ($1::VARCHAR, $1::VARCHAR || '@example.com', '!test!', 1)
                     RETURNING id",
                    &[&admin],
                )
                .await
                .unwrap()
                .get(0);
            self.db.grant_staff_role(admin_user_id, "superadmin").await;
            self.database
                .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                    universe_id: 1,
                    request_id: request.id,
                    admin_user_id,
                    decision: PrivacyAdminDecision::Approve,
                    reason_code: "messaging_test".to_string(),
                })
                .await
                .unwrap();
        }
        let job = self
            .database
            .claim_privacy_jobs("messaging-worker", Some(1), 1, 60)
            .await
            .unwrap()[0]
            .id;
        let evidence = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
        self.database
            .complete_privacy_erasure_job(job, "messaging-worker", &evidence)
            .await
            .unwrap();
    }
}

fn message<'a>(to: &'a str, key: &'a str, body: &'a str) -> MessageSendInput<'a> {
    MessageSendInput {
        command_id: key,
        recipient: to,
        subject: "Subject",
        body,
    }
}

async fn seed_battle(client: &Client, attacker: i32, defender: i32) -> i32 {
    client
        .query_one(
            "INSERT INTO combat_reports (
                universe_id, attacker_id, defender_id, planet_galaxy, planet_system,
                planet_position, rounds, winner, attacker_losses, defender_losses
             ) VALUES (1, $1, $2, 1, 2, 3, '[]', 'attacker', '{}', '{}') RETURNING id",
            &[&attacker, &defender],
        )
        .await
        .unwrap()
        .get(0)
}

async fn seed_espionage(client: &Client, spy: i32, target: i32) -> i32 {
    client
        .query_one(
            "INSERT INTO espionage_reports (
                universe_id, spy_id, target_owner_id, target_kind, target_galaxy,
                target_system, target_position, detail_level, probes_sent,
                counter_espionage_chance, resources
             ) VALUES (1, $1, $2, 'planet', 4, 5, 6, 'resources', 1, 0, '{\"metal\": 987654}')
             RETURNING id",
            &[&spy, &target],
        )
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
async fn msg_002_a_message_reaches_only_its_recipient_and_is_kept() {
    let world = World::new().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let id = world.send(anna, " bEN ", "k1").await;

    // A new pool, as after a restart.
    let database = world.db.database();
    let inbox = database
        .list_player_messages(ben, MessageBox::Inbox, None, None, 10)
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!((inbox[0].id, inbox[0].unread), (id, true));
    let sender = inbox[0].other.as_ref().unwrap();
    assert_eq!(
        (sender.user_id, sender.username.as_deref()),
        (anna, Some("Anna"))
    );
    assert_eq!(inbox[0].body, None, "a list has no texts");
    let outbox = world.list(anna, MessageBox::Outbox).await;
    assert_eq!((outbox[0].id, outbox[0].unread), (id, false));
    assert_eq!(outbox[0].other.as_ref().unwrap().user_id, ben);

    assert!(world.ids(anna, MessageBox::Inbox).await.is_empty());
    assert!(world.ids(ben, MessageBox::Outbox).await.is_empty());
    assert!(world.ids(eve, MessageBox::Inbox).await.is_empty());
    let not_found = MessagingError::NotFound("Message");
    assert_eq!(
        database.open_player_message(eve, id).await,
        Err(not_found.clone())
    );
    assert_eq!(
        database.delete_player_message(eve, id).await,
        Err(not_found.clone())
    );
    assert_eq!(
        database
            .report_player_message(eve, id, ReportReason::Spam, None)
            .await,
        Err(not_found.clone())
    );
    // The sender did not receive it, so cannot report it.
    assert_eq!(
        database
            .report_player_message(anna, id, ReportReason::Spam, None)
            .await,
        Err(not_found)
    );

    // The sender reading it does not mark it as read for the recipient.
    let own = database.open_player_message(anna, id).await.unwrap();
    assert_eq!(own.body.as_deref(), Some("text of k1"));
    let player = MessageKind::Player;
    assert_eq!(
        database.unread_player_messages(ben).await.unwrap(),
        [(player, 1)]
    );
    let opened = database.open_player_message(ben, id).await.unwrap();
    assert_eq!(opened.body.as_deref(), Some("text of k1"));
    assert!(database
        .unread_player_messages(ben)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn msg_002_a_retried_send_stores_one_message() {
    let world = World::new().await;
    let (anna, _) = (world.player("Anna").await, world.player("Ben").await);
    world.player("Carl").await;
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let database = world.database.clone();
        tasks.push(tokio::spawn(async move {
            database
                .send_player_message(anna, &message("Ben", "same", "hello"))
                .await
                .unwrap()
        }));
    }
    let (mut ids, mut first) = (BTreeSet::new(), 0);
    for task in tasks {
        let result = task.await.unwrap();
        ids.insert(result.message_id);
        first += usize::from(!result.already_sent);
    }
    assert_eq!((ids.len(), first), (1, 1));
    assert_eq!(world.number("SELECT COUNT(*) FROM messages").await, 1);

    for (to, body) in [("Ben", "other text"), ("Carl", "hello")] {
        assert_eq!(
            world.try_send(anna, to, "same", body).await,
            Err(MessagingError::IdempotencyConflict)
        );
    }
    // A retry is still answered after the sender has deleted the message.
    let id = *ids.first().unwrap();
    world
        .database
        .delete_player_message(anna, id)
        .await
        .unwrap();
    let again = world.try_send(anna, "ben", "same", "hello").await.unwrap();
    assert!(again.already_sent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sec_009_ten_messages_a_minute_also_when_sent_at_once() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let mut tasks = Vec::new();
    for number in 0..30 {
        let database = world.database.clone();
        tasks.push(tokio::spawn(async move {
            let key = format!("k{number}");
            database
                .send_player_message(anna, &message("Ben", &key, "hello"))
                .await
        }));
    }
    let mut stored = Vec::new();
    for task in tasks {
        match task.await.unwrap() {
            Ok(result) => stored.push(result.message_id),
            Err(MessagingError::RateLimited {
                retry_after_seconds,
            }) => assert!((1..=60).contains(&retry_after_seconds)),
            Err(error) => panic!("{error:?}"),
        }
    }
    assert_eq!(stored.len(), 10);
    assert_eq!(world.number("SELECT COUNT(*) FROM messages").await, 10);
    // Deleting does not make room, and others are not affected.
    world
        .database
        .delete_player_message(anna, stored[0])
        .await
        .unwrap();
    assert!(matches!(
        world.try_send(anna, "Ben", "next", "hello").await,
        Err(MessagingError::RateLimited { .. })
    ));
    world.send(ben, "Anna", "b1").await;
    world
        .client
        .execute(
            "UPDATE messages SET sent_at = sent_at - INTERVAL '61 seconds'",
            &[],
        )
        .await
        .unwrap();
    world.send(anna, "Ben", "later").await;
}

#[tokio::test]
async fn unreachable_recipients_all_get_the_same_answer() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let (blocker, erased, foreign) = (
        world.player("Blocker").await,
        world.player("Erased").await,
        world.player("Foreign").await,
    );
    world
        .database
        .block_player(blocker, BlockTarget::Id(anna), BlockScope::All, None)
        .await
        .unwrap();
    world.erase(erased).await;
    world.move_away(foreign).await;
    let pseudonym: String = world
        .client
        .query_one("SELECT username FROM users WHERE id = $1", &[&erased])
        .await
        .unwrap()
        .get(0);
    let names = ["Nobody", "Blocker", "Erased", &pseudonym, "Foreign", "a\0b"];
    for (number, name) in names.into_iter().enumerate() {
        assert_eq!(
            world
                .try_send(anna, name, &format!("k{number}"), "hello")
                .await,
            Err(MessagingError::Undeliverable),
            "{name}"
        );
    }
    assert!(matches!(
        world.try_send(anna, "anna", "self", "hello").await,
        Err(MessagingError::Invalid(_))
    ));
    assert_eq!(world.number("SELECT COUNT(*) FROM messages").await, 0);
}

#[tokio::test]
async fn msg_005_blocks() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let foreign = world.player("Foreign").await;
    world.move_away(foreign).await;
    let database = &world.database;
    let blocked = |owner, other, area| {
        let client = &world.client;
        async move {
            player_has_blocked(client, owner, other, area)
                .await
                .unwrap()
        }
    };
    let areas = [BlockArea::Messages, BlockArea::Chat, BlockArea::Invitations];
    for (scope, expected) in [
        (BlockScope::Chat, [false, true, false]),
        (BlockScope::Messages, [true, false, false]),
        (BlockScope::All, [true, true, true]),
    ] {
        let row = database
            .block_player(ben, BlockTarget::Username("ANNA"), scope, Some(" rude "))
            .await
            .unwrap();
        assert_eq!((row.blocked_user_id, row.username.as_str()), (anna, "Anna"));
        assert_eq!(row.reason.as_deref(), Some("rude"));
        for (area, expected) in areas.into_iter().zip(expected) {
            assert_eq!(
                blocked(ben, anna, area).await,
                expected,
                "{scope:?} {area:?}"
            );
            assert!(!blocked(anna, ben, area).await, "one direction only");
        }
    }
    assert_eq!(database.list_player_blocks(ben).await.unwrap().len(), 1);
    assert!(database.list_player_blocks(anna).await.unwrap().is_empty());
    assert_eq!(
        world.try_send(anna, "Ben", "a1", "hello").await,
        Err(MessagingError::Undeliverable)
    );
    assert_eq!(
        world.try_send(ben, "Anna", "b1", "hello").await,
        Err(MessagingError::BlockedByYou)
    );
    assert!(!database
        .unblock_player(anna, BlockTarget::Id(ben))
        .await
        .unwrap());
    assert!(database
        .unblock_player(ben, BlockTarget::Id(anna))
        .await
        .unwrap());
    world.send(anna, "Ben", "a1").await;

    let not_found = Err(MessagingError::NotFound("Player"));
    for target in [
        BlockTarget::Id(999_999),
        BlockTarget::Id(foreign),
        BlockTarget::Username("Foreign"),
        BlockTarget::Username("Nobody"),
    ] {
        let result = database
            .block_player(ben, target, BlockScope::All, None)
            .await;
        assert_eq!(result, not_found, "{target:?}");
    }
    assert!(matches!(
        database
            .block_player(ben, BlockTarget::Id(ben), BlockScope::All, None)
            .await,
        Err(MessagingError::Invalid(_))
    ));
}

#[tokio::test]
async fn msg_004_deleting_hides_a_message_from_one_side() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let (one, two) = (
        world.send(anna, "Ben", "k1").await,
        world.send(anna, "Ben", "k2").await,
    );
    let database = &world.database;
    database.delete_player_message(anna, one).await.unwrap();
    database.delete_player_message(ben, two).await.unwrap();
    assert_eq!(world.ids(anna, MessageBox::Outbox).await, [two]);
    assert_eq!(world.ids(ben, MessageBox::Inbox).await, [one]);
    let not_found = MessagingError::NotFound("Message");
    for (player, id) in [(anna, one), (ben, two)] {
        assert_eq!(
            database.open_player_message(player, id).await,
            Err(not_found.clone())
        );
        assert_eq!(
            database.delete_player_message(player, id).await,
            Err(not_found.clone())
        );
    }
    let kept = database.open_player_message(ben, one).await.unwrap();
    assert_eq!(kept.body.as_deref(), Some("text of k1"));
}

#[tokio::test]
async fn msg_003_pages_groups_and_reading() {
    let world = World::new().await;
    world.no_send_limit().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let mut sent = Vec::new();
    for number in 0..7 {
        sent.push(world.send(anna, "Ben", &format!("k{number}")).await);
    }
    seed_battle(&world.client, anna, ben).await;
    sent.reverse();
    let database = &world.database;
    let (mut seen, mut before) = (Vec::new(), None);
    loop {
        let page = database
            .list_player_messages(ben, MessageBox::Inbox, Some(MessageKind::Player), before, 3)
            .await
            .unwrap();
        let Some(last) = page.last() else { break };
        before = Some(last.id);
        seen.extend(page.iter().map(|message| message.id));
    }
    assert_eq!(seen, sent);
    let changed = database
        .mark_player_messages_read(ben, Some(MessageKind::Player), sent[2])
        .await
        .unwrap();
    assert_eq!(changed, 5);
    assert_eq!(
        database.unread_player_messages(ben).await.unwrap(),
        [(MessageKind::Player, 2), (MessageKind::Battle, 1)]
    );
}

#[tokio::test]
async fn reports_are_in_the_inbox_by_reference() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let battle = seed_battle(&world.client, anna, ben).await;
    let spying = seed_espionage(&world.client, anna, ben).await;
    let database = &world.database;

    let inbox = world.list(anna, MessageBox::Inbox).await;
    let kinds = inbox.iter().map(|row| row.kind).collect::<Vec<_>>();
    assert_eq!(kinds, [MessageKind::Espionage, MessageKind::Battle]);
    let report = inbox[0].report.as_ref().unwrap();
    assert_eq!(
        (report.report_id, report.galaxy, report.position),
        (spying, 4, 6)
    );
    assert_eq!(report.role, None);
    let report = inbox[1].report.as_ref().unwrap();
    assert_eq!(report.report_id, battle);
    assert_eq!(report.role.as_deref(), Some("attacker"));

    // The target of the espionage does not learn of the report.
    let inbox = world.list(ben, MessageBox::Inbox).await;
    assert_eq!(inbox.len(), 1);
    let report = inbox[0].report.as_ref().unwrap();
    assert_eq!(report.role.as_deref(), Some("defender"));
    assert_eq!(inbox[0].other, None);
    assert!(database
        .combat_report_for_user(&ben.to_string(), 1, &report.report_id.to_string())
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM messages WHERE subject || content <> ''")
            .await,
        0,
        "nothing of a report is copied"
    );

    // Deleting the entry leaves the report; deleting the report removes entries.
    database
        .delete_player_message(ben, inbox[0].id)
        .await
        .unwrap();
    assert!(world.ids(ben, MessageBox::Inbox).await.is_empty());
    assert_eq!(world.number("SELECT COUNT(*) FROM combat_reports").await, 1);
    assert!(matches!(
        database
            .report_player_message(
                anna,
                world.ids(anna, MessageBox::Inbox).await[0],
                ReportReason::Spam,
                None
            )
            .await,
        Err(MessagingError::Invalid(_))
    ));
    world
        .client
        .batch_execute("DELETE FROM combat_reports; DELETE FROM espionage_reports")
        .await
        .unwrap();
    assert_eq!(world.number("SELECT COUNT(*) FROM messages").await, 0);
}

#[tokio::test]
async fn msg_006_moderators_see_the_reported_message_and_five_before_it() {
    let world = World::new().await;
    world.no_send_limit().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let mut talk = Vec::new();
    for number in 0..8 {
        let key = format!("k{number}");
        talk.push(if number % 2 == 0 {
            world.send(anna, "Ben", &key).await
        } else {
            world.send(ben, "Anna", &key).await
        });
        // Others' messages in between are never part of it.
        world.send(eve, "Ben", &key).await;
        world.send(anna, "Eve", &format!("e{number}")).await;
    }
    // The sender hiding a message does not take it out of the context.
    world
        .database
        .delete_player_message(anna, talk[4])
        .await
        .unwrap();
    let database = &world.database;
    assert_eq!(
        world.open_case(1).await,
        Err(MessagingError::NotFound("Case"))
    );
    let case = database
        .report_player_message(ben, talk[6], ReportReason::Insult, Some("please look"))
        .await
        .unwrap();
    let conversation = world.open_case(case).await.unwrap();
    assert_eq!(conversation.accused_id, Some(anna));
    let shown = conversation
        .messages
        .iter()
        .map(|line| (line.message_id, line.is_context))
        .collect::<Vec<_>>();
    let expected = (1..=6)
        .map(|number| (talk[number], number != 6))
        .collect::<Vec<_>>();
    assert_eq!(shown, expected);
    assert_eq!(conversation.messages[5].body, "text of k6");
    let opened = "SELECT COUNT(*) FROM moderation_case_openings WHERE opened_by = 1";
    assert_eq!(world.number(opened).await, 1);

    // Again: the same case, nothing more is shown.
    let again = database
        .report_player_message(ben, talk[6], ReportReason::Spam, None)
        .await
        .unwrap();
    assert_eq!(again, case);
    assert_eq!(
        world.open_case(case).await.unwrap().messages,
        conversation.messages
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM moderation_reports")
            .await,
        1
    );
}

#[tokio::test]
async fn msg_007_report_world_captures_visible_names_only_for_the_current_owner() {
    let world = World::new().await;
    let owner = world.player("Artemis").await;
    let reporter = world.player("Giotto").await;
    let wrong = world.player("Athena").await;
    let row = world
        .client
        .query_one(
            "SELECT galaxy::int,system::int,position::int,name FROM planets WHERE user_id=$1",
            &[&owner],
        )
        .await
        .unwrap();
    let at = [row.get(0), row.get(1), row.get(2)];
    let report = |player| {
        world
            .database
            .report_world_name(reporter, player, at, ReportReason::Insult, None)
    };
    assert!(report(wrong).await.is_err());
    let case = report(owner).await.unwrap();
    assert_eq!(case, report(owner).await.unwrap());
    let evidence = world
        .client
        .query_one(
            "SELECT reported_text FROM moderation_reports WHERE case_id=$1",
            &[&case],
        )
        .await
        .unwrap();
    assert!(evidence.get::<_, String>(0).contains(row.get::<_, &str>(3)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn msg_007_names_alliances_and_circulars() {
    let world = World::new().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let database = &world.database;
    let planet: i32 = world
        .client
        .query_one(
            "UPDATE planets SET crystal = 1000000 WHERE user_id = $1 RETURNING id",
            &[&anna],
        )
        .await
        .unwrap()
        .get(0);
    let alliance = database
        .found_alliance(
            anna,
            &AllianceFoundInput {
                name: "Bad words".to_string(),
                tag: "BAD".to_string(),
                description: String::new(),
                planet_id: planet,
            },
        )
        .await
        .unwrap();
    for player in [ben, eve] {
        let application = database
            .apply_to_alliance(player, alliance, "")
            .await
            .unwrap();
        database
            .answer_alliance_application(anna, application, true)
            .await
            .unwrap();
    }
    database
        .send_alliance_circular(
            anna,
            &AllianceCircularInput {
                command_id: "c1".to_string(),
                subject: "Orders".to_string(),
                text: "Obey".to_string(),
            },
        )
        .await
        .unwrap();
    let mut cases = BTreeSet::new();
    for player in [ben, eve] {
        let inbox = world.list(player, MessageBox::Inbox).await;
        assert_eq!(inbox[0].kind, MessageKind::Alliance);
        assert_eq!(inbox[0].alliance_tag.as_deref(), Some("BAD"));
        cases.insert(
            database
                .report_player_message(player, inbox[0].id, ReportReason::Other, None)
                .await
                .unwrap(),
        );
    }
    assert_eq!(cases.len(), 1, "one circular is one item");
    // The sender's outbox does not list a circular once per member.
    assert!(world.ids(anna, MessageBox::Outbox).await.is_empty());
    let conversation = world.open_case(*cases.first().unwrap()).await.unwrap();
    assert_eq!(conversation.messages.len(), 1);
    assert_eq!(conversation.messages[0].body, "Obey");

    let text = database
        .report_alliance_text(ben, alliance, ReportReason::Insult, None)
        .await
        .unwrap();
    assert_eq!(
        world.open_case(text).await,
        Err(MessagingError::NotFound("Case")),
        "only cases about messages open messages"
    );
    world
        .client
        .execute("UPDATE users SET bio='Bad words' WHERE id=$1", &[&anna])
        .await
        .unwrap();
    for kind in [
        platform_db::ReportedKind::PlayerBio,
        platform_db::ReportedKind::PlayerProfile,
    ] {
        assert!(database
            .report_profile(anna, anna, kind, ReportReason::Insult, None)
            .await
            .is_err());
        let case = database
            .report_profile(ben, anna, kind, ReportReason::Insult, None)
            .await
            .unwrap();
        assert_eq!(
            case,
            database
                .report_profile(ben, anna, kind, ReportReason::Insult, None)
                .await
                .unwrap()
        );
        let records = world
            .client
            .query(
                "SELECT reported_text FROM moderation_reports WHERE case_id=$1",
                &[&case],
            )
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].get::<_, String>(0).contains("Bad words"));
    }
    let name = database
        .report_player_name(ben, anna, ReportReason::Insult, None)
        .await
        .unwrap();
    world
        .client
        .execute(
            "UPDATE moderation_cases SET status = 'closed', closed_at = now()",
            &[],
        )
        .await
        .unwrap();
    let open = "SELECT COUNT(*) FROM moderation_cases WHERE status = 'open'";
    let same = |player| database.report_player_name(player, anna, ReportReason::Insult, None);
    assert_eq!(same(ben).await.unwrap(), name);
    assert_eq!(world.number(open).await, 0, "nothing new was reported");
    assert_eq!(same(eve).await.unwrap(), name);
    assert_eq!(world.number(open).await, 1);

    world
        .client
        .execute(
            "UPDATE moderation_cases SET closed_at = NULL, status = 'open'",
            &[],
        )
        .await
        .unwrap();
    world.erase(anna).await;
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM moderation_reports WHERE reported_text LIKE '%Anna%' OR reported_text LIKE '%Bad words%'")
            .await,
        0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_erased_account_leaves_only_what_others_received() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let id = world.send(anna, "Ben", "k1").await;
    world.send(ben, "Anna", "k1").await;
    let database = &world.database;
    let case = database
        .report_player_message(ben, id, ReportReason::Insult, Some("Anna is rude"))
        .await
        .unwrap();
    for (owner, other) in [(anna, ben), (ben, anna)] {
        database
            .block_player(owner, BlockTarget::Id(other), BlockScope::Chat, Some("x"))
            .await
            .unwrap();
    }
    world.erase(anna).await;
    assert_eq!(world.number("SELECT COUNT(*) FROM player_blocks").await, 0);
    // What she wrote stays with him, without her name; what he wrote to her is gone.
    assert_eq!(world.ids(ben, MessageBox::Inbox).await, [id]);
    assert!(world.ids(ben, MessageBox::Outbox).await.is_empty());
    assert_eq!(world.number("SELECT COUNT(*) FROM messages").await, 1);
    let kept = database.open_player_message(ben, id).await.unwrap();
    assert_eq!(kept.other.unwrap().username, None);
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM moderation_reports WHERE note IS NOT NULL")
            .await,
        0
    );
    let opened = world.open_case(case).await.unwrap();
    assert_eq!(opened.messages.len(), 1);
    assert!(!format!("{opened:?}").contains("Anna"), "{opened:?}");
}

#[tokio::test]
async fn reports_have_a_limit() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let mut others = Vec::new();
    for number in 0..21 {
        others.push(world.player(&format!("Other{number}")).await);
    }
    let report = |player| {
        world
            .database
            .report_player_name(anna, player, ReportReason::Insult, None)
    };
    for player in &others[..20] {
        report(*player).await.unwrap();
    }
    report(others[0]).await.unwrap();
    assert!(matches!(
        report(others[20]).await,
        Err(MessagingError::RateLimited { .. })
    ));
    assert_eq!(
        world.number("SELECT COUNT(*) FROM moderation_cases").await,
        20
    );
}

#[tokio::test]
async fn an_existing_database_gets_its_reports_into_the_inbox() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(132).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash)
             VALUES (101, 'Anna', 'a@example.com', 'x'), (102, 'Ben', 'b@example.com', 'x');
             INSERT INTO messages (from_user_id, to_user_id, subject, content, message_type,
                                   is_read, created_at)
             VALUES (101, 102, 'Old', 'Old text', 'player_message', NULL, '2026-03-01 12:00:00'),
                    (NULL, 102, 'Notice', 'Old notice', NULL, FALSE, NULL);
             INSERT INTO player_blocks (user_id, blocked_user_id) VALUES (101, 101);",
        )
        .await
        .unwrap();
    let battle = seed_battle(&client, 101, 102).await;
    seed_espionage(&client, 101, 102).await;
    client
        .execute(
            "INSERT INTO messages (to_user_id, subject, content, message_type, combat_report_id)
             VALUES (101, 'Battle', 'Old text', 'combat_report', $1)",
            &[&battle],
        )
        .await
        .unwrap();
    db.migrate().await;
    let database = db.database();
    let kinds = |rows: Vec<MessageRow>| rows.iter().map(|row| row.kind).collect::<Vec<_>>();
    let list = |player| database.list_player_messages(player, MessageBox::Inbox, None, None, 10);
    // The message about the battle was written after the espionage. That the step
    // gave the espionage the higher number says nothing about the time.
    let rows = list(101).await.unwrap();
    assert!(rows[0].sent_at >= rows[1].sent_at);
    assert_eq!(kinds(rows), [MessageKind::Battle, MessageKind::Espionage]);
    let rows = list(102).await.unwrap();
    assert_eq!(rows[2].sent_at, "2026-03-01T12:00:00Z");
    // The notice had no time, so it got that of the step, after the battle.
    assert!(rows[2].unread && !rows[1].unread);
    assert_eq!(
        kinds(rows),
        [
            MessageKind::System,
            MessageKind::Battle,
            MessageKind::Player
        ]
    );
    let indexes = client
        .query_one(
            "SELECT COUNT(*) FROM pg_indexes
             WHERE tablename = 'purchases' AND indexname = 'idx_shop_purchases_status'",
            &[],
        )
        .await
        .unwrap()
        .get::<_, i64>(0);
    assert_eq!(indexes, 1);
}

#[tokio::test]
async fn msg_005_a_block_for_everything_refuses_alliance_invitations() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let database = &world.database;
    let planet: i32 = world
        .client
        .query_one(
            "UPDATE planets SET crystal = 1000000 WHERE user_id = $1 RETURNING id",
            &[&anna],
        )
        .await
        .unwrap()
        .get(0);
    let input = AllianceFoundInput {
        name: "Name".to_string(),
        tag: "TAG".to_string(),
        description: String::new(),
        planet_id: planet,
    };
    database.found_alliance(anna, &input).await.unwrap();
    let block = |scope| database.block_player(ben, BlockTarget::Id(anna), scope, None);
    block(BlockScope::Chat).await.unwrap();
    let id = database.invite_to_alliance(anna, "Ben").await.unwrap();
    database
        .withdraw_alliance_invitation(anna, id)
        .await
        .unwrap();
    block(BlockScope::All).await.unwrap();
    let blocked = database.invite_to_alliance(anna, "Ben").await;
    assert!(blocked.is_err());
    assert_eq!(blocked, database.invite_to_alliance(anna, "Nobody").await);
}

#[tokio::test]
async fn an_export_does_not_tell_what_the_other_side_did_with_a_message() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let id = world.send(anna, "Ben", "sender-key").await;
    let database = &world.database;
    database.open_player_message(ben, id).await.unwrap();
    database.delete_player_message(ben, id).await.unwrap();
    database.delete_player_message(anna, id).await.unwrap();
    for (player, shown, hidden) in [
        (
            anna,
            "sender_deleted_at",
            ["recipient_deleted_at", "is_read"],
        ),
        (
            ben,
            "recipient_deleted_at",
            ["sender_deleted_at", "sender-key"],
        ),
    ] {
        let export = database.privacy_export_snapshot(1, player).await.unwrap();
        let text = export["messages"].to_string();
        assert!(text.contains(shown), "{text}");
        for hidden in hidden {
            assert!(!text.contains(&format!("\"{hidden}\"")), "{hidden}: {text}");
        }
    }
}

#[tokio::test]
async fn an_unverified_player_reads_but_does_not_write() {
    let world = World::new().await;
    let anna = world.unverified_player("Anna").await;
    let ben = world.player("Ben").await;
    assert_eq!(
        world.try_send(anna, "Ben", "key-1", "Hello").await,
        Err(MessagingError::EmailUnverified)
    );
    world.send(ben, "Anna", "key-2").await;
    platform_testkit::verify_address(&world.client, anna).await;
    world.try_send(anna, "Ben", "key-1", "Hello").await.unwrap();
}
