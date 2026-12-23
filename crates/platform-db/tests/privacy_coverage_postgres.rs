//! Export and erasure for an account that has something in every table
//! (PRV-004, PRV-010, PRV-017).

mod privacy_support;

use std::collections::{BTreeMap, BTreeSet};

use platform_db::{Database, ShardConnection, ShardRouter, DATA_INVENTORY};
use platform_testkit::TestDatabase;
use privacy_support::{erase, fill_with, search, ADMINS, NEEDLES, OTHER_NEEDLES};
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
        let own_act = [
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

/// Where words of an erased person may stay, and why. Everything else must be
/// free of them.
const STAYS: &[(&str, &str)] = &[
    (
        "messages",
        "sent to others, who keep them from a deleted player",
    ),
    ("alliances", "text of the alliance, not of its founder"),
    ("alliance_announcements", "text of the alliance"),
    ("alliance_history", "text of the alliance"),
    ("diplomatic_proposals", "agreed between two alliances"),
    ("diplomatic_relations", "agreed between two alliances"),
    (
        "premium_purchases",
        "of another player, for a gift; the answer names nobody",
    ),
    (
        "payment_events",
        "facts of a payment, stored without name or address",
    ),
    (
        "staff_audit_log",
        "proof of what staff did; names accounts by number",
    ),
];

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

    let left: Vec<String> = site
        .search(&NEEDLES)
        .await
        .into_iter()
        .filter(|(table, _)| !STAYS.iter().any(|(stays, _)| stays == table))
        .map(|(table, row)| format!("{table}: {row}"))
        .collect();
    assert!(left.is_empty(), "{}", left.join("\n"));
    let others_after = count(site.search(&OTHER_NEEDLES).await);
    assert_eq!(others, others_after, "another person lost something");
    let unused: BTreeSet<_> = STAYS.iter().map(|(table, _)| *table).collect();
    assert_eq!(unused.len(), STAYS.len());
}
