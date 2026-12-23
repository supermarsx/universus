//! The whole way of an erasure (PRV-007, PRV-008, PRV-011): two people ask for it,
//! each on another shard, and each is known by name on the other one. The 14 days
//! run out, staff approve, the worker carries it out. Then the second shard is
//! restored from a backup made before, and nothing of them may come back. Whoever
//! withdrew the request keeps the account, also after that restore.

#[path = "../../platform-db/tests/privacy_support/mod.rs"]
mod privacy_support;
mod restore_support;

use std::collections::BTreeSet;
use std::time::Duration;

use app_privacy_worker::{ExportEncryptor, OpsPublisher, PrivacyWorker, ProcessorSettings};
use platform_db::{
    CommunicationEvidenceKey, PrivacyAdminDecision, PrivacyAdminDecisionInput, PrivacyError,
    PrivacyRequestCreateInput, PrivacyRequestType, ShardConnection, ShardRouter,
};
use privacy_support::{fill_in, search, NEEDLES, OTHER_NEEDLES, STAYS};
use restore_support::{Databases, DIRECTORY, SHARDS};
use tokio::runtime::Runtime;
use zeroize::Zeroizing;

const FOURTEEN_DAYS: i64 = 14 * 24 * 60 * 60;
const FIRST: usize = 0;
const SECOND: usize = 1;

/// The people of a shard, by number.
struct People {
    /// With something in every table.
    erased: i32,
    name: &'static str,
    needles: [&'static str; 4],
    /// Withdraws in the 14 days, before the backup.
    early: i32,
    /// Withdraws after the backup, when staff have approved already.
    late: i32,
    /// The same, but staff had approved before the backup.
    approved: i32,
    admins: [i32; 2],
}

const PEOPLE: [People; 2] = [
    People {
        erased: 601,
        name: "Quillfeather",
        needles: NEEDLES,
        early: 603,
        late: 604,
        approved: 606,
        admins: [901, 902],
    },
    People {
        erased: 701,
        name: "Ravenscroft",
        needles: OTHER_NEEDLES,
        early: 703,
        late: 704,
        approved: 706,
        admins: [911, 912],
    },
];

struct World {
    outer: Runtime,
    dbs: Databases,
}

impl World {
    fn open() -> Self {
        let outer = Runtime::new().unwrap();
        let dbs = outer.block_on(Databases::create());
        let world = Self { outer, dbs };
        world.maintain();
        world.outer.block_on(world.people());
        world.maintain();
        world
    }

    /// What the gateways do all the time: the directory and the names of people
    /// elsewhere follow the shards. Ends with all its connections.
    fn maintain(&self) {
        let runtime = Runtime::new().unwrap();
        runtime.block_on(async {
            let connections: Vec<ShardConnection> = SHARDS
                .iter()
                .map(|(at, name, _)| ShardConnection {
                    shard_id: name.to_string(),
                    database_url: self.dbs[*at].connection_url(),
                })
                .collect();
            let directory = self.dbs[DIRECTORY].connection_url();
            let router = ShardRouter::connect(Some(&directory), &connections, vec![7; 32]).unwrap();
            router.start().await.unwrap();
            for _ in 0..2 {
                for shard in router.shards() {
                    router.maintain_shard(shard).await.unwrap();
                }
            }
        });
        runtime.shutdown_timeout(Duration::from_secs(5));
    }

    async fn people(&self) {
        for (shard, (at, _, universe)) in SHARDS.iter().enumerate() {
            let (here, elsewhere) = (&PEOPLE[shard], &PEOPLE[1 - shard]);
            let client = self.dbs[*at].client().await;
            let [_, _, domain, digits] = here.needles;
            let (before, other) = (here.erased - 1, here.erased + 4);
            let [one, two] = here.admins;
            let mut sql = format!(
                "INSERT INTO users (id, universe_id, username, email, phone_number, password_hash)
                 VALUES ({}, {universe}, '{}', 'canary@{domain}', '+{digits}', '!test!')",
                here.erased, here.name
            );
            for id in [
                before,
                here.early,
                here.late,
                here.approved,
                other,
                one,
                two,
            ] {
                sql += &format!(
                    ", ({id}, {universe}, 'Player{id}', 'player{id}@example.test', NULL, '!test!')"
                );
            }
            client.batch_execute(&sql).await.unwrap();
            for admin in here.admins {
                self.dbs[*at].grant_staff_role(admin, "superadmin").await;
            }
            let first = [700_000, 800_000][shard];
            let faults = fill_in(
                &client,
                *universe,
                here.erased,
                other,
                first,
                shard == SECOND,
            )
            .await;
            assert!(faults.is_empty(), "{}", faults.join("\n"));
            // The rows above have one, but it is over.
            client
                .execute(
                    "DELETE FROM gdpr_requests WHERE user_id = $1 AND request_type = 'erasure'",
                    &[&here.erased],
                )
                .await
                .unwrap();
            client
                .execute(
                    "SELECT person_elsewhere($1, $2)",
                    &[&elsewhere.erased, &elsewhere.name],
                )
                .await
                .unwrap();
        }
    }

    /// As the page of the player asks: nobody chooses another waiting time.
    async fn ask(&self, shard: usize, user_id: i32) -> i32 {
        let (at, _, universe_id) = SHARDS[shard];
        let request = self.dbs[at]
            .database()
            .create_privacy_request(PrivacyRequestCreateInput {
                universe_id,
                user_id,
                request_type: PrivacyRequestType::Erasure,
                idempotency_key: format!("erase-{user_id}"),
                request_source: "player".to_string(),
                requester_ip_digest: None,
                encrypted_payload: None,
                erasure_cooling_off_seconds: None,
            })
            .await
            .unwrap();
        let until = request.cooling_off_until_unix.unwrap();
        assert_eq!(until - request.requested_at_unix, FOURTEEN_DAYS);
        request.id
    }

    async fn withdraw(&self, shard: usize, user_id: i32, request_id: i32) {
        let (at, _, universe_id) = SHARDS[shard];
        self.dbs[at]
            .database()
            .cancel_privacy_request(universe_id, user_id, request_id, "changed_mind")
            .await
            .unwrap();
    }

    /// The time passes, in this test database only: `left` seconds are left.
    async fn let_it_pass(&self, shard: usize, request_id: i32, left: f64) {
        let client = self.dbs[SHARDS[shard].0].client().await;
        client
            .batch_execute("SET session_replication_role = replica")
            .await
            .unwrap();
        let moved = client
            .execute(
                "UPDATE gdpr_requests
                 SET cooling_off_until = now() + make_interval(secs => $2),
                     requested_at = now() + make_interval(secs => $2) - INTERVAL '14 days'
                 WHERE id = $1",
                &[&request_id, &left],
            )
            .await
            .unwrap();
        assert_eq!(moved, 1);
    }

    async fn approve(
        &self,
        shard: usize,
        request_id: i32,
        admin_user_id: i32,
    ) -> Result<(), PrivacyError> {
        let (at, _, universe_id) = SHARDS[shard];
        self.dbs[at]
            .database()
            .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                universe_id,
                request_id,
                admin_user_id,
                decision: PrivacyAdminDecision::Approve,
                reason_code: "approved".to_string(),
            })
            .await
            .map(|_| ())
    }

    /// Enough rounds of the worker for all that is due.
    async fn work(&self) {
        for (at, ..) in SHARDS {
            let worker = PrivacyWorker::new(
                self.dbs[at].database(),
                ProcessorSettings {
                    worker_id: "erased-after-restore".to_string(),
                    universe_id: None,
                    claim_limit: 20,
                    claim_timeout: Duration::from_secs(5),
                    lease_seconds: 60,
                    job_timeout: Duration::from_secs(59),
                    retry_delay_seconds: 0,
                    export_expires_in_seconds: 3600,
                    privacy_outbox_retention_days: 30,
                },
                ExportEncryptor::new("v1:test".to_string(), Zeroizing::new([8; 32]), 1 << 24)
                    .unwrap(),
                CommunicationEvidenceKey::new(vec![7; 32]).unwrap(),
                OpsPublisher::disabled(),
            )
            .unwrap();
            for _ in 0..3 {
                worker.run_cycle().await.unwrap();
            }
        }
    }

    async fn is_erased(&self, shard: usize, user_id: i32) -> bool {
        self.dbs[SHARDS[shard].0]
            .client()
            .await
            .query_one(
                "SELECT privacy_erased_at IS NOT NULL FROM users WHERE id = $1",
                &[&user_id],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn state(&self, shard: usize, request_id: i32) -> String {
        self.dbs[SHARDS[shard].0]
            .client()
            .await
            .query_one(
                "SELECT status FROM gdpr_requests WHERE id = $1",
                &[&request_id],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// The tables of a database that still say something about a person of `shard`.
    async fn named(&self, at: usize, shard: usize) -> BTreeSet<String> {
        let client = self.dbs[at].client().await;
        search(&client, &PEOPLE[shard].needles)
            .await
            .into_iter()
            .map(|(table, _)| table)
            .collect()
    }

    async fn nothing_is_left(&self) {
        for at in 0..self.dbs.len() {
            for (shard, person) in PEOPLE.iter().enumerate() {
                let mut left = self.named(at, shard).await;
                left.retain(|table| !STAYS.iter().any(|(stays, _)| stays == table));
                assert!(
                    left.is_empty(),
                    "{} in database {at}: {left:?}",
                    person.name
                );
            }
        }
    }

    /// Those who withdrew are players as before, whatever staff try.
    async fn they_stay(&self, requests: &[(usize, i32, i32)]) {
        for (shard, user_id, request) in requests {
            let state = self.state(*shard, *request).await;
            assert_eq!(state, "cancelled", "the request of {user_id}");
            for admin in PEOPLE[*shard].admins {
                let answer = self.approve(*shard, *request, admin).await;
                assert!(
                    matches!(answer, Err(PrivacyError::Conflict(_))),
                    "{user_id}: {answer:?}"
                );
            }
        }
        self.work().await;
        for (shard, user_id, _) in requests {
            assert!(!self.is_erased(*shard, *user_id).await, "{user_id} is gone");
        }
    }
}

fn erased_and_restored(with_copy: bool) {
    let world = World::open();
    let erased = [
        (FIRST, PEOPLE[FIRST].erased),
        (SECOND, PEOPLE[SECOND].erased),
    ];

    let (asked, early, late, approved) = world.outer.block_on(async {
        // The search works: everything is there, and the name on the other shard.
        for (shard, person) in PEOPLE.iter().enumerate() {
            let home = world.named(SHARDS[shard].0, shard).await;
            assert!(home.len() > 60, "{}: {home:?}", person.name);
            for at in [SHARDS[1 - shard].0, DIRECTORY] {
                let found = world.named(at, shard).await;
                assert!(!found.is_empty(), "{} in database {at}", person.name);
            }
        }

        let (mut asked, mut early, mut late, mut approved) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (shard, people) in PEOPLE.iter().enumerate() {
            asked.push(world.ask(shard, people.erased).await);
            let request = world.ask(shard, people.early).await;
            early.push((shard, people.early, request));
            let request = world.ask(shard, people.late).await;
            late.push((shard, people.late, request));
            let request = world.ask(shard, people.approved).await;
            approved.push((shard, people.approved, request));
        }

        // One minute before the time nobody can have it done.
        let all: Vec<(usize, i32)> = asked
            .iter()
            .copied()
            .enumerate()
            .chain(
                early
                    .iter()
                    .chain(&late)
                    .chain(&approved)
                    .map(|(shard, _, id)| (*shard, *id)),
            )
            .collect();
        for (shard, request) in &all {
            world.let_it_pass(*shard, *request, 60.0).await;
            for admin in PEOPLE[*shard].admins {
                let answer = world.approve(*shard, *request, admin).await;
                assert!(
                    matches!(answer, Err(PrivacyError::CoolingOff)),
                    "{request}: {answer:?}"
                );
            }
        }
        world.work().await;
        for (shard, request) in &all {
            assert_eq!(world.state(*shard, *request).await, "cooling_off");
        }
        for (shard, user_id) in erased {
            assert!(!world.is_erased(shard, user_id).await);
        }

        for (shard, user_id, request) in &early {
            world.withdraw(*shard, *user_id, *request).await;
        }
        for (shard, _, request) in &approved {
            world.let_it_pass(*shard, *request, -1.0).await;
            for admin in PEOPLE[*shard].admins {
                world.approve(*shard, *request, admin).await.unwrap();
            }
            assert_eq!(world.state(*shard, *request).await, "queued");
        }
        (asked, early, late, approved)
    });
    let to = world.outer.block_on(world.dbs.back_up());

    let list = world.outer.block_on(async {
        for (shard, user_id, request) in &approved {
            world.withdraw(*shard, *user_id, *request).await;
        }
        for (shard, request) in asked.iter().enumerate() {
            world.let_it_pass(shard, *request, -1.0).await;
            let [one, two] = PEOPLE[shard].admins;
            world.approve(shard, *request, one).await.unwrap();
            world.work().await;
            let gone = world.is_erased(shard, PEOPLE[shard].erased).await;
            assert!(!gone, "one admin is not enough");
            world.approve(shard, *request, two).await.unwrap();
        }
        for (shard, _, request) in early.iter().chain(&late) {
            world.let_it_pass(*shard, *request, -1.0).await;
        }
        // At the last moment: approved by both, and the worker has not begun.
        for (shard, user_id, request) in &late {
            for admin in PEOPLE[*shard].admins {
                world.approve(*shard, *request, admin).await.unwrap();
            }
            assert_eq!(world.state(*shard, *request).await, "queued");
            world.withdraw(*shard, *user_id, *request).await;
        }

        world.work().await;
        for (shard, user_id) in erased {
            assert!(world.is_erased(shard, user_id).await, "{user_id} is still there");
            assert_eq!(world.state(shard, asked[shard]).await, "completed");
        }
        world.they_stay(&early).await;
        world.they_stay(&late).await;
        world.they_stay(&approved).await;

        // What the backup service writes each minute.
        world.dbs[SHARDS[SECOND].0]
            .client()
            .await
            .query_one(
                "SELECT string_agg(concat_ws(',', universe_id, user_id, request_id,
                                             EXTRACT(EPOCH FROM completed_at)::BIGINT) || chr(10), '')
                 FROM privacy_erasure_executions",
                &[],
            )
            .await
            .unwrap()
            .get::<_, String>(0)
    });
    world.maintain();
    world.outer.block_on(world.nothing_is_left());

    // The disk of the second shard is lost, and the backup knows both of them.
    let at = SHARDS[SECOND].0;
    let known = if with_copy { "" } else { list.as_str() };
    world.outer.block_on(async {
        world.dbs.restore(at, &to, known).await;
        let back = world.named(at, SECOND).await;
        assert!(back.len() > 60, "the backup has everything: {back:?}");
        let name = world.named(at, FIRST).await;
        assert!(name.contains("users"), "the backup has the name: {name:?}");
    });
    let report = world.dbs.recovery("settle", with_copy, &[]);
    world.dbs.recovery("check", with_copy, &[]);
    world.dbs.recovery("release", with_copy, &[]);
    world.maintain();

    world.outer.block_on(async {
        world.nothing_is_left().await;
        world.they_stay(&early).await;
        if with_copy {
            assert!(!report.contains("erasures_to_confirm"), "{report}");
        } else {
            // Nothing knows of it any more, so the operator is told to ask, and
            // whoever staff had approved has the time to say it again.
            assert!(report.contains("erasures_to_confirm"), "{report}");
            for (_, user_id, _) in [late[SECOND], approved[SECOND]] {
                let line = format!("\"userId\": {user_id}");
                assert!(report.contains(&line), "{user_id}: {report}");
            }
            world.work().await;
            for ((shard, user_id, request), state) in
                [(late[SECOND], "cooling_off"), (approved[SECOND], "queued")]
            {
                assert_eq!(world.state(shard, request).await, state, "{user_id}");
                assert!(!world.is_erased(shard, user_id).await, "{user_id} is gone");
                world.withdraw(shard, user_id, request).await;
            }
        }
        world.they_stay(&late).await;
        world.they_stay(&approved).await;
        world.nothing_is_left().await;
        world.dbs.clean().await;
    });
}

#[test]
fn nobody_comes_back_with_a_restored_shard() {
    erased_and_restored(true);
}

#[test]
fn nobody_comes_back_when_only_the_list_of_the_backups_is_left() {
    erased_and_restored(false);
}
