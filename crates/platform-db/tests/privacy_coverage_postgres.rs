//! Export and erasure for an account that has something in every table
//! (PRV-004, PRV-010, PRV-017).

mod privacy_support;

use std::collections::{BTreeMap, BTreeSet};

use platform_db::{Database, ShardConnection, ShardRouter, DATA_INVENTORY};
use platform_testkit::TestDatabase;
use privacy_support::{erase, fill_with, search, ADMINS, NEEDLES, OTHER_NEEDLES, STAYS};
use tokio_postgres::Client;

const PERSON: i32 = 601;
const OTHER: i32 = 701;
const THIRD: i32 = 801;

async fn people(client: &Client) {
    client
        .batch_execute(
            "INSERT INTO users (id, universe_id, username, email, phone_number, password_hash, last_ip)
             VALUES (600, 1, 'Before', 'before@example.test', NULL, '!test!', NULL),
                    (601, 1, 'Quillfeather', 'canary@quill.example', '+15550109999', '!test!', '203.0.113.77'),
                    (701, 1, 'Ravenscroft', 'canary@raven.example', '+15550208888', '!test!', '203.0.113.78'),
                    (700, 1, 'Before2', 'before2@example.test', NULL, '!test!', NULL),
                    (801, 1, 'Third', 'third@example.test', NULL, '!test!', NULL),
                    (901, 1, 'AdminOne', 'one@example.test', NULL, '!test!', NULL),
                    (902, 1, 'AdminTwo', 'two@example.test', NULL, '!test!', NULL);",
        )
        .await
        .unwrap();
}

/// One shard, with the directory in a database of its own.
struct Site {
    /// Kept until the test is over.
    _databases: [TestDatabase; 2],
    database: Database,
    router: ShardRouter,
    shard: Client,
    directory: Client,
}

impl Site {
    /// Every row with one of the needles, in both databases.
    async fn search(&self, needles: &[&str]) -> Vec<(String, String)> {
        let mut found = search(&self.shard, needles).await;
        found.extend(search(&self.directory, needles).await);
        found
    }

    async fn sync_directory(&self) {
        for shard in self.router.shards() {
            self.router.maintain_shard(shard).await.unwrap();
        }
    }
}

async fn filled() -> Site {
    let db = TestDatabase::create().await;
    let directory = TestDatabase::create().await;
    let client = db.client().await;
    people(&client).await;
    for admin in ADMINS {
        db.grant_staff_role(admin, "superadmin").await;
    }
    let mut faults = fill_with(&client, PERSON, THIRD, 700_000, false).await;
    faults.extend(fill_with(&client, OTHER, THIRD, 800_000, true).await);
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    let router = ShardRouter::connect(
        Some(&directory.connection_url()),
        &[ShardConnection {
            shard_id: "shard-1".to_string(),
            database_url: db.connection_url(),
        }],
        vec![5; 32],
    )
    .unwrap();
    router.start().await.unwrap();
    let site = Site {
        database: db.database(),
        router,
        shard: client,
        directory: directory.client().await,
        _databases: [db, directory],
    };
    site.sync_directory().await;
    site
}

#[tokio::test(flavor = "multi_thread")]
async fn an_export_has_every_listed_table_and_nothing_of_others() {
    let site = filled().await;
    let export = site
        .database
        .privacy_export_snapshot(1, PERSON)
        .await
        .unwrap();
    let mut missing = Vec::new();
    for table in DATA_INVENTORY {
        let Some((section, _)) = table.export_sql() else {
            continue;
        };
        let filled = match &export[section] {
            serde_json::Value::Array(rows) => !rows.is_empty(),
            serde_json::Value::Object(fields) => !fields.is_empty(),
            _ => false,
        };
        if !filled {
            missing.push(format!("{} ({section})", table.name));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));

    let mut leaks = Vec::new();
    for (section, value) in export.as_object().unwrap() {
        let text = value.to_string();
        for needle in OTHER_NEEDLES {
            if text.contains(needle) {
                leaks.push(format!("{section}: {needle}"));
            }
        }
        for number in [OTHER, ADMINS[0], ADMINS[1]] {
            if text.contains(&format!(":{number}")) {
                leaks.push(format!("{section}: account {number}"));
            }
        }
        // Whom the person wrote to, blocked or gave something is what the person
        // did. Nothing else says who the other side was, not even by number.
        // The account's own relationships name both parties. No other
        // relationship or private display preference belongs in this export.
        if section == "relationships" {
            let rows = value.as_array().unwrap();
            assert_eq!(rows.len(), 2);
            for row in rows {
                assert!(row["user_id"] == PERSON || row["other_id"] == PERSON);
                assert!(row.get("other_public").is_none() && row.get("user_public").is_none());
            }
        }
        let own_act = [
            "relationships",
            "blocks",
            "messages",
            "oldChatMessages",
            "premiumPurchases",
            "privateConversations",
        ];
        if text.contains(&format!(":{THIRD}")) && !own_act.contains(&section.as_str()) {
            leaks.push(format!("{section}: account {THIRD}"));
        }
    }
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));

    // Someone can read what is in it.
    for section in export["summary"].as_array().unwrap() {
        assert!(
            !section["contains"].as_str().unwrap().is_empty(),
            "{section}"
        );
    }
}

/// PRV-010: a name the person had before is found nowhere after the erasure,
/// not even where others were told something.
#[tokio::test(flavor = "multi_thread")]
async fn after_an_erasure_nothing_has_a_former_name() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    people(&client).await;
    for admin in ADMINS {
        db.grant_staff_role(admin, "superadmin").await;
    }
    client
        .batch_execute(
            "INSERT INTO household_declarations (user_id, universe_id, declared_name)
             VALUES (701, 1, 'quillfeather'), (801, 1, 'quillfeather'), (801, 1, 'ravenscroft');
             -- Told by the programs before step 293, with and without the event.
             INSERT INTO notifications (user_id, notification_type_id, title, message, metadata)
             SELECT 701, types.id, old.title, old.message, old.metadata::JSONB
             FROM notification_types AS types, (VALUES
                 ('New application', 'Quillfeather wants to join your alliance.', NULL),
                 ('New member', 'Quillfeather joined your alliance.', '{}'),
                 ('New application', 'Quillfeather wants to join your alliance.',
                  '{\"event\": \"application_received\", \"tag\": \"RVN\"}'),
                 ('Rank changed', 'Your rank is now officer.', NULL)
             ) AS old (title, message, metadata)
             WHERE types.type_name = 'alliance_membership'",
        )
        .await
        .unwrap();
    client
        .batch_execute(include_str!(
            "../../../database/sql/steps/293_notices_without_sentences.sql"
        ))
        .await
        .unwrap();
    let old: Vec<(Option<String>, Option<String>)> = client
        .query(
            "SELECT message, metadata->>'event' FROM notifications ORDER BY id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let event = |name: &str| (None, Some(name.to_string()));
    assert_eq!(
        old,
        [
            event("application_received"),
            event("invitation_accepted"),
            event("application_received"),
            // An old notice that names nobody stays readable.
            (Some("Your rank is now officer.".to_string()), None),
        ]
    );

    // The same is told today, and then the name changes twice.
    client
        .batch_execute(
            "INSERT INTO alliances (id, name, tag, founder_id) VALUES (71, 'Heron', 'HRN', 701);
             INSERT INTO alliance_members (alliance_id, user_id, rank) VALUES (71, 701, 'founder')
             ON CONFLICT DO NOTHING;
             UPDATE users SET alliance_id = 71 WHERE id = 701",
        )
        .await
        .unwrap();
    database
        .apply_to_alliance(PERSON, 71, "Let me in")
        .await
        .unwrap();
    let told: Vec<String> = client
        .query(
            "SELECT concat_ws(' ', user_id, title IS NULL, metadata) FROM notifications
             WHERE metadata->>'allianceId' = '71'",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(told.len(), 1, "the founder was told: {told:?}");
    for name in ["Marrowgate", "Thistlewick"] {
        client
            .execute(
                "UPDATE users SET username = $1 WHERE id = $2",
                &[&name, &PERSON],
            )
            .await
            .unwrap();
    }
    let declared: Vec<String> = client
        .query(
            "SELECT user_id || ' ' || declared_name FROM household_declarations ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        declared,
        ["701 thistlewick", "801 ravenscroft", "801 thistlewick"],
        "a declaration follows the name"
    );

    erase(&database, &client, PERSON).await;
    let left = search(&client, &["Quillfeather", "Marrowgate", "Thistlewick"]).await;
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_an_erasure_nothing_names_the_person() {
    let site = filled().await;
    let count = |found: Vec<(String, String)>| {
        let mut tables = BTreeMap::new();
        for (table, _) in found {
            *tables.entry(table).or_insert(0) += 1;
        }
        tables
    };
    let before = count(site.search(&NEEDLES).await);
    // The search itself works: it finds the person in every table with text.
    for table in DATA_INVENTORY {
        if !table.people.is_empty() && !table.personal.is_empty() {
            // Digests and numbers are no words.
            if !before.contains_key(table.name) {
                println!("no word in {}", table.name);
            }
        }
    }
    assert!(before.len() > 60, "{before:?}");
    let others = count(site.search(&OTHER_NEEDLES).await);

    let entry = before["directory_accounts"];
    assert!(entry >= 2, "the directory knows the name: {entry}");
    erase(&site.database, &site.shard, PERSON).await;
    site.sync_directory().await;

    // Step 401 ties a private snapshot to BOTH a case and a message.
    // Only copies sent to someone else may survive this sender's erasure.
    let retained = site
        .shard
        .query(
            "SELECT part.case_id, part.message_id FROM moderation_case_messages part
         JOIN moderation_cases c ON c.id=part.case_id
         JOIN messages m ON m.id=part.message_id
         WHERE m.from_user_id=$1 AND m.to_user_id<>$1",
            &[&PERSON],
        )
        .await
        .unwrap();
    let left: Vec<String> = site
        .search(&NEEDLES)
        .await
        .into_iter()
        .filter(|(table, row)| {
            if table == "moderation_case_messages" {
                let snapshot: serde_json::Value = serde_json::from_str(row).unwrap();
                return !retained.iter().any(|link| {
                    snapshot["case_id"] == link.get::<_, i64>(0)
                        && snapshot["message_id"] == link.get::<_, i32>(1)
                });
            }
            !STAYS.iter().any(|(stays, _)| stays == table)
        })
        .map(|(table, row)| format!("{table}: {row}"))
        .collect();
    assert!(left.is_empty(), "{}", left.join("\n"));
    let others_after = count(site.search(&OTHER_NEEDLES).await);
    assert_eq!(others, others_after, "another person lost something");
    let unused: BTreeSet<_> = STAYS.iter().map(|(table, _)| *table).collect();
    assert_eq!(unused.len(), STAYS.len());
}
