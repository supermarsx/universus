//! Chat, mutes and the chat log on the migrated schema (CHT-001 to CHT-010).

use std::collections::BTreeSet;

use game_messaging::ReportReason;
use platform_db::{
    active_chat_mutes, delete_chat_line, lift_chat_mute, open_reported_chat_line, search_chat_log,
    set_chat_mute, AccountCreateInput, AllianceFoundInput, BlockScope, BlockTarget,
    ChatChannelKind, ChatError, ChatLogSearch, ChatPage, Database,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

struct World {
    db: TestDatabase,
    database: Database,
    client: Client,
}

impl World {
    async fn new() -> Self {
        let db = TestDatabase::create().await;
        Self {
            database: db.database(),
            client: db.client().await,
            db,
        }
    }

    /// Registered, with a confirmed email address.
    async fn player(&self, name: &str) -> i32 {
        let id = self.unverified_player(name).await;
        self.client
            .execute(
                "UPDATE users SET email_verified = TRUE WHERE id = $1",
                &[&id],
            )
            .await
            .unwrap();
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

    async fn channel(&self, player: i32, kind: ChatChannelKind) -> Option<i32> {
        self.database
            .chat_channels(player)
            .await
            .unwrap()
            .into_iter()
            .find(|channel| channel.kind == kind)
            .map(|channel| channel.id)
    }

    async fn found_alliance(&self, founder: i32, tag: &str) -> i32 {
        self.client
            .execute(
                "UPDATE planets SET metal = 10000000, crystal = 10000000, deuterium = 10000000
                 WHERE user_id = $1",
                &[&founder],
            )
            .await
            .unwrap();
        let planet_id = self
            .client
            .query_one("SELECT id FROM planets WHERE user_id = $1", &[&founder])
            .await
            .unwrap()
            .get(0);
        self.database
            .found_alliance(
                founder,
                &AllianceFoundInput {
                    name: format!("The {tag}"),
                    tag: tag.to_string(),
                    description: String::new(),
                    planet_id,
                },
            )
            .await
            .unwrap();
        self.channel(founder, ChatChannelKind::Alliance)
            .await
            .expect("a new alliance has a channel")
    }

    async fn join(&self, founder: i32, name: &str, player: i32) {
        let invitation = self
            .database
            .invite_to_alliance(founder, name)
            .await
            .unwrap();
        self.database
            .answer_alliance_invitation(player, invitation, true)
            .await
            .unwrap();
    }

    async fn no_pause(&self) {
        self.client
            .execute("UPDATE chat_channels SET rate_limit_seconds = 0", &[])
            .await
            .unwrap();
    }

    async fn send(&self, player: i32, channel: i32, text: &str) -> Result<i64, ChatError> {
        self.database
            .send_chat_line(
                player,
                channel,
                &text.replace(|letter: char| !letter.is_ascii_alphanumeric(), "_"),
                text,
            )
            .await
            .map(|sent| sent.line.id)
    }

    async fn texts(&self, player: i32, channel: i32) -> Vec<String> {
        self.database
            .chat_history(player, channel, ChatPage::Latest, None)
            .await
            .unwrap()
            .lines
            .into_iter()
            .map(|line| line.text)
            .collect()
    }

    async fn mute(&self, player: i32, channel: Option<i32>, reason: &str, until: Option<i64>) {
        let mut client = self.db.client().await;
        let transaction = client.transaction().await.unwrap();
        set_chat_mute(&transaction, player, channel, reason, None, until)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
    }

    async fn now(&self) -> i64 {
        self.client
            .query_one("SELECT EXTRACT(EPOCH FROM now())::BIGINT", &[])
            .await
            .unwrap()
            .get(0)
    }

    async fn setting(&self, key: &str, value: &str) -> Result<u64, tokio_postgres::Error> {
        self.client
            .execute(
                "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
                &[&key, &value],
            )
            .await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn helpbot_is_private_help_only_and_uses_a_rolling_account_quota() {
    let world = World::new().await;
    let db = &world.database;
    let anna = world.player("Anna").await;
    let help = world.channel(anna, ChatChannelKind::Help).await.unwrap();
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let ask = || db.admit_helpbot(anna, help, "  What is a moon?  ");
    assert_eq!(db.helpbot_limit(anna).await.unwrap(), None);
    assert_eq!(ask().await, Err(ChatError::ChannelNotFound));
    world
        .setting("gameplay.helpbot_enabled", "true")
        .await
        .unwrap();
    assert_eq!(db.helpbot_limit(anna).await.unwrap(), Some(350));
    world.client.batch_execute("UPDATE universes SET game_settings=game_settings ||
        '{\"gameplay.helpbot_questions_per_hour\":\"2\",\"gameplay.helpbot_max_chars\":\"50\"}'::jsonb WHERE id=1").await.unwrap();
    assert_eq!(db.helpbot_limit(anna).await.unwrap(), Some(50));
    assert_eq!(
        db.admit_helpbot(anna, global, "Question?").await,
        Err(ChatError::ChannelNotFound)
    );
    for bad in [
        "",
        "line\nbreak",
        "mail@example.test",
        "＠handle",
        "https://example.test",
        "call +44 (0) 1234 567890",
        &"é".repeat(51),
    ] {
        assert!(
            matches!(
                db.admit_helpbot(anna, help, bad).await,
                Err(ChatError::Invalid(_))
            ),
            "{bad}"
        );
    }
    let unverified = world.unverified_player("Other").await;
    assert_eq!(
        db.admit_helpbot(unverified, help, "Question?").await,
        Err(ChatError::EmailUnverified)
    );
    world
        .setting("chat.blocked_words", r#"{"en-US":["dreck"]}"#)
        .await
        .unwrap();
    world.setting("chat.filter_action", "hide").await.unwrap();
    assert_eq!(
        db.admit_helpbot(anna, help, "dreck").await,
        Err(ChatError::BlockedWord)
    );
    world
        .setting("access.chat_min_age_hours", "1")
        .await
        .unwrap();
    assert!(matches!(ask().await, Err(ChatError::AccountTooNew(_))));
    world
        .setting("access.chat_min_age_hours", "0")
        .await
        .unwrap();
    let (a, b) = tokio::join!(ask(), ask());
    let results = [a, b];
    assert_eq!(
        results
            .iter()
            .filter(|x| matches!(x,Ok(line) if line=="What is a moon?"))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|x| matches!(x, Err(ChatError::RateLimited { .. })))
            .count(),
        1
    );
    world.client.execute("UPDATE users SET helpbot_requests=ARRAY[helpbot_requests[1]-3601,helpbot_requests[1]-30] WHERE id=$1",&[&anna]).await.unwrap();
    assert_eq!(ask().await.unwrap(), "What is a moon?");
    assert!(matches!(
        ask().await,
        Err(ChatError::RateLimited {
            retry_after_seconds: 3500..=3600
        })
    ));
    assert!(world.texts(anna, help).await.is_empty());
    world.mute(anna, Some(help), "test", None).await;
    assert!(matches!(ask().await, Err(ChatError::Muted(_))));
    world
        .client
        .execute("UPDATE users SET is_banned=true WHERE id=$1", &[&anna])
        .await
        .unwrap();
    assert_eq!(ask().await, Err(ChatError::Restricted));
}

#[tokio::test(flavor = "multi_thread")]
async fn cht_001_lines_are_stored_paged_and_sent_once() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    assert_eq!(world.channel(anna, ChatChannelKind::Alliance).await, None);
    world.no_pause().await;

    let first = world
        .database
        .send_chat_line(anna, global, "one", " <b>hi</b> ")
        .await
        .unwrap();
    assert_eq!(first.line.text, "<b>hi</b>");
    assert_eq!(first.line.author, "Anna");
    assert!(!first.already_sent);
    let again = world
        .database
        .send_chat_line(anna, global, "one", " <b>hi</b> ")
        .await
        .unwrap();
    assert!(again.already_sent);
    assert_eq!(again.line, first.line);
    assert_eq!(
        world
            .database
            .send_chat_line(anna, global, "one", "other")
            .await,
        Err(ChatError::IdempotencyConflict)
    );

    for number in 0..5 {
        world
            .send(anna, global, &format!("n{number}"))
            .await
            .unwrap();
    }
    // A restart, and another player.
    let database = world.db.database();
    let page = |page| database.chat_history(ben, global, page, Some(2));
    let latest = page(ChatPage::Latest).await.unwrap();
    assert_eq!(latest.lines[0].text, "n3");
    assert_eq!(latest.lines[1].text, "n4");
    assert!(latest.has_more);
    let older = page(ChatPage::Before(latest.lines[0].id)).await.unwrap();
    assert_eq!(older.lines[1].text, "n2");
    let missed = page(ChatPage::After(first.line.id)).await.unwrap();
    assert_eq!(missed.lines[0].text, "n0");
    assert!(missed.has_more);
    let end = page(ChatPage::After(latest.lines[0].id)).await.unwrap();
    assert_eq!((end.lines.len(), end.has_more), (1, false));

    for bad in ["", "a\nb", "a\u{202E}b", &"x".repeat(501)] {
        assert!(matches!(
            world
                .database
                .send_chat_line(anna, global, "bad", bad)
                .await,
            Err(ChatError::Invalid(_))
        ));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cht_002_simultaneous_lines_keep_the_pause_and_the_order() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();

    let tasks = (0..20).map(|number| {
        let database = world.database.clone();
        tokio::spawn(async move {
            database
                .send_chat_line(anna, global, &format!("k{number}"), "at once")
                .await
        })
    });
    let mut stored = 0;
    for task in tasks.collect::<Vec<_>>() {
        match task.await.unwrap() {
            Ok(_) => stored += 1,
            Err(ChatError::RateLimited {
                retry_after_seconds,
            }) => assert!((1..=3).contains(&retry_after_seconds)),
            Err(error) => panic!("{error:?}"),
        }
    }
    assert_eq!(stored, 1);

    let ben = world.player("Ben").await;
    let retries = (0..20).map(|_| {
        let database = world.database.clone();
        tokio::spawn(async move { database.send_chat_line(ben, global, "same", "once").await })
    });
    let mut ids = BTreeSet::new();
    for task in retries.collect::<Vec<_>>() {
        ids.insert(task.await.unwrap().unwrap().line.id);
    }
    assert_eq!(ids.len(), 1);
}

/// CHT-009: whoever asks for the lines after the last one they have never misses
/// one that was stored at the same moment.
#[tokio::test(flavor = "multi_thread")]
async fn lines_appear_in_the_order_of_their_ids() {
    let world = World::new().await;
    let mut writers = Vec::new();
    for number in 0..6 {
        writers.push(world.player(&format!("Writer{number}")).await);
    }
    let global = world
        .channel(writers[0], ChatChannelKind::Global)
        .await
        .unwrap();
    world.no_pause().await;
    let tasks = writers
        .iter()
        .map(|writer| {
            let (writer, database) = (*writer, world.database.clone());
            tokio::spawn(async move {
                for number in 0..20 {
                    database
                        .send_chat_line(writer, global, &format!("k{number}"), "text")
                        .await
                        .unwrap();
                }
            })
        })
        .collect::<Vec<_>>();
    let mut seen = 0;
    let mut last = 0;
    let mut finished = false;
    loop {
        let page = world
            .database
            .chat_history(writers[0], global, ChatPage::After(last), Some(100))
            .await
            .unwrap();
        seen += page.lines.len();
        last = page.lines.last().map_or(last, |line| line.id);
        if finished && page.lines.is_empty() {
            break;
        }
        finished = tasks.iter().all(tokio::task::JoinHandle::is_finished);
    }
    assert_eq!(seen, 120);
}

#[tokio::test(flavor = "multi_thread")]
async fn cht_004_alliance_chat_is_for_members_only() {
    let world = World::new().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let channel = world.found_alliance(anna, "AAA").await;
    let other = world.found_alliance(eve, "EEE").await;
    assert_ne!(channel, other);
    world.no_pause().await;
    world.send(anna, channel, "secret plan").await.unwrap();
    for outsider in [ben, eve] {
        assert_eq!(
            world.send(outsider, channel, "let me in").await,
            Err(ChatError::ChannelNotFound)
        );
        assert_eq!(
            world
                .database
                .chat_history(outsider, channel, ChatPage::Latest, None)
                .await,
            Err(ChatError::ChannelNotFound)
        );
    }
    world.join(anna, "Ben", ben).await;
    assert_eq!(world.texts(ben, channel).await, ["secret plan"]);
    let public = world.channel(ben, ChatChannelKind::Global).await.unwrap();
    for command in ["/resources", "/SUPPORT", "/reinforce", "/coords"] {
        let request = format!("{command} [1:2:3]");
        assert!(matches!(
            world.send(ben, public, &request).await,
            Err(ChatError::Invalid(_))
        ));
        world.send(ben, channel, &request).await.unwrap();
    }
    let line = world.send(ben, channel, "hello").await.unwrap();

    world
        .database
        .kick_alliance_member(anna, ben)
        .await
        .unwrap();
    assert_eq!(
        world.send(ben, channel, "/resources [1:2:3]").await,
        Err(ChatError::ChannelNotFound),
        "retrying a previously successful command must recheck membership"
    );
    assert_eq!(
        world.send(ben, channel, "still here").await,
        Err(ChatError::ChannelNotFound)
    );
    assert!(matches!(
        world
            .database
            .chat_history(ben, channel, ChatPage::Latest, None)
            .await,
        Err(ChatError::ChannelNotFound)
    ));
    assert_eq!(
        world
            .database
            .report_chat_line(ben, line, ReportReason::Insult, None)
            .await,
        Err(ChatError::LineNotFound)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn universes_have_channels_of_their_own() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO universes (id, name, speed) VALUES (2, 'Other', 1);
             SET session_replication_role = replica;
             UPDATE users SET universe_id = 2 WHERE id = {ben};
             SET session_replication_role = DEFAULT;"
        ))
        .await
        .unwrap();
    let here = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let there = world.channel(ben, ChatChannelKind::Global).await.unwrap();
    assert_ne!(here, there);
    assert_eq!(world.database.chat_channels(ben).await.unwrap().len(), 3);
    world.send(anna, here, "here").await.unwrap();
    assert_eq!(
        world.send(ben, here, "there").await,
        Err(ChatError::ChannelNotFound)
    );
    assert!(world.texts(ben, there).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cht_006_a_muted_player_reads_but_does_not_send() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let trade = world.channel(anna, ChatChannelKind::Trade).await.unwrap();
    world.no_pause().await;
    world.send(anna, global, "before").await.unwrap();

    let until = world.now().await + 3_600;
    world
        .mute(anna, Some(global), "too loud", Some(until))
        .await;
    match world.send(anna, global, "muted").await {
        Err(ChatError::Muted(mute)) => {
            assert_eq!(mute.reason, "too loud");
            assert_eq!(mute.expires_at_unix, Some(until));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(world.texts(anna, global).await, ["before"]);
    world.send(anna, trade, "elsewhere").await.unwrap();

    // Everywhere and for good; a second one takes the place of the first.
    world.mute(anna, None, "first", Some(until)).await;
    world.mute(anna, None, "second", None).await;
    let mutes = active_chat_mutes(&world.client, anna).await.unwrap();
    assert_eq!(mutes.len(), 2);
    assert_eq!(
        (mutes[0].reason.as_str(), mutes[0].expires_at_unix),
        ("second", None)
    );
    assert!(matches!(
        world.send(anna, trade, "nowhere").await,
        Err(ChatError::Muted(_))
    ));
    let channels = world.database.chat_channels(anna).await.unwrap();
    assert!(channels.iter().all(|channel| channel.mute.is_some()));

    let mut client = world.db.client().await;
    let transaction = client.transaction().await.unwrap();
    let lifted = lift_chat_mute(&transaction, anna, None).await.unwrap();
    assert_eq!(lifted.unwrap().reason, "second");
    assert_eq!(
        lift_chat_mute(&transaction, anna, None).await.unwrap(),
        None
    );
    transaction.commit().await.unwrap();
    world.send(anna, trade, "again").await.unwrap();

    // CHT-007: it ends by itself, without the clean-up.
    let ended = world.now().await - 1;
    world.mute(anna, Some(global), "over", Some(ended)).await;
    world.send(anna, global, "after").await.unwrap();
    assert_eq!(
        world
            .database
            .cleanup_expired_chat_restrictions(ended + 1)
            .await,
        Ok(1)
    );
}

/// A mute that is being set while the player sends: either order, but a line
/// never follows the mute.
#[tokio::test(flavor = "multi_thread")]
async fn a_line_waits_for_a_mute_in_progress() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let mut staff = world.db.client().await;
    let transaction = staff.transaction().await.unwrap();
    set_chat_mute(&transaction, anna, None, "stop", None, None)
        .await
        .unwrap();
    let database = world.database.clone();
    let sending =
        tokio::spawn(async move { database.send_chat_line(anna, global, "k", "quick").await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!sending.is_finished());
    transaction.commit().await.unwrap();
    assert!(matches!(sending.await.unwrap(), Err(ChatError::Muted(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn scoped_chat_filters_apply_per_sender_to_lines_and_helpbot() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let ben = world.player("Ben").await;
    let db = &world.database;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO universes (id, name, speed) VALUES (2, 'Other', 1);
         SET session_replication_role = replica;
         UPDATE users SET universe_id = 2 WHERE id = {ben};
         SET session_replication_role = DEFAULT;"
        ))
        .await
        .unwrap();
    world.no_pause().await;
    let here = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let there = world.channel(ben, ChatChannelKind::Global).await.unwrap();
    let help = world.channel(ben, ChatChannelKind::Help).await.unwrap();
    world
        .setting("gameplay.helpbot_enabled", "true")
        .await
        .unwrap();
    world
        .setting("chat.blocked_words", r#"{"en-US":["nova"]}"#)
        .await
        .unwrap();
    let scoped = db.universe_settings(2).await.unwrap();
    for (key, bad) in [
        ("chat.blocked_words", r#"{"en-US":[42]}"#),
        ("chat.filter_action", "ignore"),
    ] {
        assert!(scoped.iter().any(|row| row.key == key && !row.is_public));
        assert!(matches!(
            db.set_setting(key, bad, anna, None).await,
            Err(platform_db::SettingChangeError::Invalid(_))
        ));
    }
    // Override the words only. The action still follows the global setting.
    world.client.execute(
        "UPDATE universes SET game_settings = game_settings || jsonb_build_object('chat.blocked_words',$1::TEXT) WHERE id = 2",
        &[&r#"{"fr-FR":["étoile"]}"#],
    ).await.unwrap();
    assert_eq!(
        world.send(anna, here, "nova today").await,
        Err(ChatError::BlockedWord)
    );
    world.send(ben, there, "nova today").await.unwrap();
    assert_eq!(
        world.send(ben, there, "ETOILE today").await,
        Err(ChatError::BlockedWord)
    );
    world.setting("chat.filter_action", "hide").await.unwrap();
    world.send(ben, there, "ETOILE tomorrow").await.unwrap();
    assert_eq!(
        world.texts(ben, there).await,
        ["nova today", "****** tomorrow"]
    );
    assert_eq!(
        db.admit_helpbot(ben, help, "ETOILE?").await,
        Err(ChatError::BlockedWord)
    );
    // Reset only the words and override the action. The other world still hides.
    world
        .client
        .execute(
            "UPDATE universes SET game_settings = (game_settings - 'chat.blocked_words') ||
           jsonb_build_object('chat.filter_action','refuse') WHERE id = 2",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        world.send(ben, there, "nova tomorrow").await,
        Err(ChatError::BlockedWord)
    );
    world.send(anna, here, "nova tomorrow").await.unwrap();
    assert_eq!(world.texts(anna, here).await, ["**** tomorrow"]);
    assert_eq!(
        db.admit_helpbot(ben, help, "nova?").await,
        Err(ChatError::BlockedWord)
    );
    assert_eq!(
        db.admit_helpbot(ben, help, "ETOILE?").await.unwrap(),
        "ETOILE?"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cht_005_the_filter_follows_the_settings() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    world.no_pause().await;
    let words = r#"{"en-US": ["dreck"], "pt-PT": ["maçã"]}"#;
    world.setting("chat.blocked_words", words).await.unwrap();

    assert_eq!(
        world.send(anna, global, "so ein DRÉCK").await,
        Err(ChatError::BlockedWord)
    );
    world.setting("chat.filter_action", "hide").await.unwrap();
    world.send(anna, global, "uma maca aqui").await.unwrap();
    world.setting("chat.filter_action", "report").await.unwrap();
    let reported = world.send(anna, global, "dreck here").await.unwrap();
    world.send(anna, global, "harmless").await.unwrap();
    assert_eq!(
        world.texts(anna, global).await,
        ["uma **** aqui", "dreck here", "harmless"]
    );
    let cases = world
        .client
        .query(
            "SELECT subject_id, accused_id, status FROM moderation_cases
             WHERE subject_kind = 'chat_line'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].get::<_, i64>("subject_id"), reported);
    assert_eq!(cases[0].get::<_, i32>("accused_id"), anna);

    // The database keeps values out that the filter could not use.
    for (key, value) in [
        ("chat.filter_action", "ignore"),
        ("chat.blocked_words", "[]"),
        ("chat.blocked_words", r#"{"en-US": "word"}"#),
        ("chat.blocked_words", r#"{"en-US": [1]}"#),
    ] {
        assert!(world.setting(key, value).await.is_err(), "{key} {value}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cht_008_a_block_hides_lines_from_the_blocker_only() {
    let world = World::new().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    world.no_pause().await;
    world.send(anna, global, "from anna").await.unwrap();
    world.send(ben, global, "from ben").await.unwrap();
    world
        .database
        .block_player(ben, BlockTarget::Id(anna), BlockScope::Chat, None)
        .await
        .unwrap();
    assert_eq!(world.texts(ben, global).await, ["from ben"]);
    for other in [anna, eve] {
        assert_eq!(world.texts(other, global).await, ["from anna", "from ben"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cht_010_staff_sees_public_chat_and_alliance_chat_only_through_a_case() {
    let world = World::new().await;
    let (anna, ben, eve) = (
        world.player("Anna").await,
        world.player("Ben").await,
        world.player("Eve").await,
    );
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let alliance = world.found_alliance(anna, "AAA").await;
    world.join(anna, "Ben", ben).await;
    world.no_pause().await;
    let public = world.send(anna, global, "Public Insult").await.unwrap();
    for number in 0..7 {
        world
            .send(anna, alliance, &format!("private {number}"))
            .await
            .unwrap();
    }
    let private = world.send(anna, alliance, "private insult").await.unwrap();
    world.send(anna, alliance, "later").await.unwrap();

    let search = ChatLogSearch {
        text: Some("INSULT"),
        limit: 50,
        ..ChatLogSearch::default()
    };
    let found = search_chat_log(&world.client, 1, &search).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, public);
    assert!(search_chat_log(&world.client, 2, &search)
        .await
        .unwrap()
        .is_empty());

    let report = |reporter, line| {
        world
            .database
            .report_chat_line(reporter, line, ReportReason::Insult, Some("look"))
    };
    let public_case = report(eve, public).await.unwrap();
    let private_case = report(ben, private).await.unwrap();
    assert_eq!(report(eve, private).await, Err(ChatError::LineNotFound));
    assert!(matches!(
        report(anna, public).await,
        Err(ChatError::Invalid(_))
    ));
    let text = |case| {
        let client = &world.client;
        async move {
            client
                .query_one(
                    "SELECT reported_text FROM moderation_reports WHERE case_id = $1",
                    &[&case],
                )
                .await
                .unwrap()
                .get::<_, Option<String>>(0)
        }
    };
    assert_eq!(text(public_case).await.as_deref(), Some("Public Insult"));
    assert_eq!(text(private_case).await, None);

    let mut client = world.db.client().await;
    let transaction = client.transaction().await.unwrap();
    let lines = open_reported_chat_line(&transaction, private_case, eve)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[5].id, private);
    assert_eq!(lines[0].text, "private 2");
    assert_eq!(
        open_reported_chat_line(&transaction, 9_999, eve)
            .await
            .unwrap(),
        None
    );
    let deleted = delete_chat_line(&transaction, private)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((deleted.universe_id, deleted.author_id), (1, anna));
    assert_eq!(delete_chat_line(&transaction, private).await.unwrap(), None);
    transaction.commit().await.unwrap();
    assert_eq!(
        world
            .client
            .query_one("SELECT COUNT(*) FROM moderation_case_openings", &[])
            .await
            .unwrap()
            .get::<_, i64>(0),
        1
    );
    assert!(!world
        .texts(ben, alliance)
        .await
        .contains(&"private insult".to_string()));
}

/// Step 149 on a database that holds what the old rules allowed.
#[tokio::test(flavor = "multi_thread")]
async fn old_mutes_and_channels_are_carried_over() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(148).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash, universe_id) VALUES
                (101, 'Loud', 'loud@example.test', '!', 1),
                (102, 'Staff', 'staff@example.test', '!', 1);
             INSERT INTO alliances (id, name, tag, founder_id) VALUES (7, 'Old', 'OLD', 102);
             INSERT INTO chat_restrictions
                (user_id, channel_id, restriction_type, reason, restricted_by, expires_at) VALUES
                (101, NULL, 'mute', 'short', 102, LOCALTIMESTAMP + interval '1 hour'),
                (101, NULL, 'mute', 'for good', 102, NULL),
                (101, NULL, 'mute', 'long', 102, LOCALTIMESTAMP + interval '2 days'),
                (102, NULL, 'mute', 'other', 102, LOCALTIMESTAMP + interval '1 hour');",
        )
        .await
        .unwrap();
    db.migrate().await;
    let mutes = active_chat_mutes(&client, 101).await.unwrap();
    assert_eq!(mutes.len(), 1);
    assert_eq!(mutes[0].reason, "for good");
    let other = active_chat_mutes(&client, 102).await.unwrap();
    let left = other[0].expires_at_unix.unwrap()
        - client
            .query_one("SELECT EXTRACT(EPOCH FROM now())::BIGINT", &[])
            .await
            .unwrap()
            .get::<_, i64>(0);
    assert!((3_500..=3_600).contains(&left), "{left}");
    let duplicate = client
        .execute(
            "INSERT INTO chat_restrictions (user_id, restriction_type, reason)
             VALUES (101, 'mute', 'twice')",
            &[],
        )
        .await;
    assert!(duplicate.is_err());
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(*) FROM chat_channels WHERE universe_id = 1 OR alliance_id = 7",
                &[],
            )
            .await
            .unwrap()
            .get::<_, i64>(0),
        4
    );
    // The account of the staff member can go; the mute stays.
    client
        .batch_execute(
            "SET session_replication_role = replica;
             DELETE FROM alliances; UPDATE chat_restrictions SET restricted_by = 102;
             SET session_replication_role = DEFAULT;
             DELETE FROM users WHERE id = 102;",
        )
        .await
        .unwrap();
    assert_eq!(active_chat_mutes(&client, 101).await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn idn_005_an_unverified_account_reads_but_does_not_send() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let ben = world.unverified_player("Ben").await;
    let global = world.channel(ben, ChatChannelKind::Global).await.unwrap();
    world.send(anna, global, "hello").await.unwrap();
    assert_eq!(world.texts(ben, global).await, ["hello"]);
    assert_eq!(
        world.send(ben, global, "hi").await,
        Err(ChatError::EmailUnverified)
    );
    world
        .client
        .execute(
            "UPDATE users SET email_verified = TRUE WHERE id = $1",
            &[&ben],
        )
        .await
        .unwrap();
    world.send(ben, global, "hi").await.unwrap();
}

/// PR2: the mutes of an erased account go with it, those of others stay.
#[tokio::test(flavor = "multi_thread")]
async fn erasure_removes_what_was_written_about_the_account() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    world.mute(anna, None, "about anna", None).await;
    world.mute(ben, None, "about ben", None).await;
    world
        .client
        .batch_execute(&format!(
            "ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
             ALTER TABLE users DISABLE TRIGGER USER;
             ALTER TABLE users ENABLE TRIGGER users_erase_chat_restrictions;
             UPDATE users SET privacy_erased_at = now() WHERE id = {anna};"
        ))
        .await
        .unwrap();
    assert!(active_chat_mutes(&world.client, anna)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        active_chat_mutes(&world.client, ben).await.unwrap().len(),
        1
    );
    assert_eq!(
        world
            .database
            .send_chat_line(anna, 1, "k", "from nowhere")
            .await,
        Err(ChatError::Restricted)
    );
}

#[tokio::test]
async fn chat_history_window_precedes_paging_and_reply_validation() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let trade = world.channel(anna, ChatChannelKind::Trade).await.unwrap();
    world.no_pause().await;
    let expired = world.send(anna, trade, "expired").await.unwrap();
    world
        .client
        .execute(
            "UPDATE chat_messages SET sent_at=now()-INTERVAL '49 hours' WHERE id=$1::BIGINT",
            &[&expired],
        )
        .await
        .unwrap();
    assert!(world.texts(ben, trade).await.is_empty());
    assert_eq!(
        world
            .database
            .send_chat_reply(ben, trade, "old", "hello", Some(expired as i32))
            .await,
        Err(ChatError::LineNotFound)
    );
    // All times equal: the ID decides which two rows fall outside the window.
    world
        .client
        .execute(
            "INSERT INTO chat_messages(channel_id,user_id,message,sent_at)
         SELECT $1,$2,g::TEXT,now() FROM generate_series(1,5002) AS g",
            &[&global, &anna],
        )
        .await
        .unwrap();
    let first = world
        .database
        .chat_history(ben, global, ChatPage::After(0), Some(2))
        .await
        .unwrap();
    assert!(first.has_more);
    assert_eq!(first.lines[0].text, "3");
    assert_eq!(first.lines[1].text, "4");
    let oldest = first.lines[0].id;
    let prior = world
        .database
        .chat_history(ben, global, ChatPage::Before(oldest), Some(2))
        .await
        .unwrap();
    assert!(!prior.has_more && prior.lines.is_empty());
    let parent = oldest as i32 - 1;
    assert_eq!(
        world
            .database
            .send_chat_reply(ben, global, "capped", "hello", Some(parent))
            .await,
        Err(ChatError::LineNotFound)
    );
    assert!(matches!(
        world
            .database
            .chat_reactions(ben, parent, Some(("clap", true)))
            .await,
        Err(ChatError::LineNotFound)
    ));
    let last = world
        .database
        .chat_history(ben, global, ChatPage::Latest, Some(5000))
        .await
        .unwrap();
    assert_eq!(last.lines.len(), 100);
    assert_eq!(last.lines.last().unwrap().text, "5002");
    let parent = last.lines.last().unwrap().id as i32;
    assert_eq!(
        world
            .database
            .send_chat_reply(ben, trade, "elsewhere", "hello", Some(parent))
            .await,
        Err(ChatError::LineNotFound)
    );
    world
        .database
        .block_player(ben, BlockTarget::Id(anna), BlockScope::Chat, None)
        .await
        .unwrap();
    assert_eq!(
        world
            .database
            .send_chat_reply(ben, global, "blocked", "hello", Some(parent))
            .await,
        Err(ChatError::LineNotFound)
    );
    assert!(matches!(
        world
            .database
            .chat_reactions(ben, parent, Some(("clap", true)))
            .await,
        Err(ChatError::LineNotFound)
    ));
}

#[tokio::test]
async fn global_mentions_are_private_deduped_and_respect_blocks() {
    let world = World::new().await;
    let (anna, ben) = (world.player("Anna").await, world.player("Ben").await);
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    world.no_pause().await;
    let db = &world.database;
    assert_eq!(db.chat_mentions(anna, "BE").await.unwrap()[0]["id"], ben);
    assert!(db.chat_mentions(anna, "%_").await.is_err());
    let count = || async {
        db.list_notifications(ben, false, 50)
            .await
            .unwrap()
            .into_iter()
            .filter(|n| n.type_name == "chat_mention")
            .count()
    };
    for _ in 0..2 {
        db.send_chat_line(anna, global, "mention-one", "@Ben, @ben and @Anna")
            .await
            .unwrap();
    }
    assert_eq!(count().await, 1);
    assert!(!db
        .list_notifications(anna, false, 50)
        .await
        .unwrap()
        .iter()
        .any(|n| n.type_name == "chat_mention"));
    world
        .send(anna, global, "test@ben @@Ben @Ben-else")
        .await
        .unwrap();
    assert_eq!(count().await, 1);
    db.block_player(ben, BlockTarget::Id(anna), BlockScope::Chat, None)
        .await
        .unwrap();
    assert!(db.chat_mentions(anna, "be").await.unwrap().is_empty());
    world.send(anna, global, "@Ben hello").await.unwrap();
    assert_eq!(count().await, 1);
}

#[tokio::test]
async fn own_chat_edits_keep_evidence_and_cannot_repeat_mentions_or_revive_deleted_lines() {
    let world = World::new().await;
    let db = &world.database;
    let anna = world.player("Anna").await;
    let ben = world.player("Ben").await;
    let global = world.channel(anna, ChatChannelKind::Global).await.unwrap();
    let original = db
        .send_chat_line(anna, global, "original", "@Ben old")
        .await
        .unwrap()
        .line;
    let id = original.id;
    for text in [Some("forged"), None] {
        assert_eq!(
            db.change_own_chat_line(ben, id, text).await,
            Err(ChatError::LineNotFound)
        );
    }
    for text in ["/support [1:2:3]", "bad\nline", "https://example.test/"] {
        assert!(matches!(
            db.change_own_chat_line(anna, id, Some(text)).await,
            Err(ChatError::Invalid(_))
        ));
    }
    let case = db
        .report_chat_line(ben, id, ReportReason::Insult, None)
        .await
        .unwrap();
    world
        .setting("chat.blocked_words", r#"{"en-US":["dreck"]}"#)
        .await
        .unwrap();
    assert_eq!(
        db.change_own_chat_line(anna, id, Some("@Ben dreck")).await,
        Err(ChatError::BlockedWord)
    );
    world.setting("chat.filter_action", "hide").await.unwrap();
    let update = db
        .change_own_chat_line(anna, id, Some("@Ben dreck"))
        .await
        .unwrap();
    assert_eq!(update["text"], "@Ben *****");
    assert_eq!(
        db.change_own_chat_line(anna, id, Some("@Ben dreck"))
            .await
            .unwrap(),
        update
    );
    assert!(matches!(
        db.change_own_chat_line(anna, id, Some("another")).await,
        Err(ChatError::RateLimited { .. })
    ));
    let current = db
        .chat_history(ben, global, ChatPage::Latest, None)
        .await
        .unwrap()
        .lines
        .remove(0);
    assert_eq!(current.sent_at, original.sent_at);
    assert_eq!(current.edited_at.as_deref(), update["editedAt"].as_str());
    assert_eq!(current.text, "@Ben *****");
    assert_eq!(
        db.list_notifications(ben, false, 50)
            .await
            .unwrap()
            .iter()
            .filter(|n| n.type_name == "chat_mention")
            .count(),
        1
    );
    world.mute(anna, Some(global), "pause", None).await;
    assert!(matches!(
        db.change_own_chat_line(anna, id, Some("no")).await,
        Err(ChatError::Muted(_))
    ));
    db.change_own_chat_line(anna, id, None).await.unwrap();
    assert!(world.texts(ben, global).await.is_empty());
    assert_eq!(
        db.change_own_chat_line(anna, id, Some("revive")).await,
        Err(ChatError::LineNotFound)
    );
    assert_eq!(
        db.send_chat_line(anna, global, "original", "@Ben old")
            .await,
        Err(ChatError::LineNotFound)
    );
    let evidence = world
        .client
        .query_one(
            "SELECT line.edit_history, report.reported_text FROM chat_messages line
         JOIN moderation_reports report ON report.case_id=$2 WHERE line.id=$1::BIGINT",
            &[&id, &case],
        )
        .await
        .unwrap();
    assert_eq!(
        evidence.get::<_, serde_json::Value>("edit_history")[0]["text"],
        "@Ben old"
    );
    assert_eq!(evidence.get::<_, String>("reported_text"), "@Ben old");
    assert_eq!(world.client.query_one("SELECT COUNT(*) FROM live_events WHERE event_type='chat.edited' AND NOT payload ? 'text'", &[]).await.unwrap().get::<_,i64>(0),1);
}

#[tokio::test]
async fn alliance_edits_require_current_membership_and_reports_keep_prior_versions() {
    let world = World::new().await;
    let anna = world.player("Anna").await;
    let ben = world.player("Ben").await;
    let eve = world.player("Eve").await;
    let channel = world.found_alliance(anna, "AAA").await;
    world.join(anna, "Ben", ben).await;
    let id = world.send(ben, channel, "original text").await.unwrap();
    let db = &world.database;
    let case = db
        .report_chat_line(anna, id, ReportReason::Insult, None)
        .await
        .unwrap();
    world
        .setting("chat.blocked_words", r#"{"en-US":["dreck"]}"#)
        .await
        .unwrap();
    world.setting("chat.filter_action", "report").await.unwrap();
    db.change_own_chat_line(ben, id, Some("dreck"))
        .await
        .unwrap();
    world
        .client
        .execute("DELETE FROM alliance_members WHERE user_id=$1", &[&ben])
        .await
        .unwrap();
    for change in [Some("new"), None] {
        assert_eq!(
            db.change_own_chat_line(ben, id, change).await,
            Err(ChatError::LineNotFound)
        );
    }
    let mut client = world.db.client().await;
    let tx = client.transaction().await.unwrap();
    let log = open_reported_chat_line(&tx, case, eve)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(log.last().unwrap().text, "dreck");
    assert_eq!(log.last().unwrap().edit_history[0]["text"], "original text");
}
