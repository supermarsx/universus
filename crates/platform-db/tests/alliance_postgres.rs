//! Alliances on the migrated schema (ALL-001 to ALL-014).

use std::collections::BTreeSet;

use game_alliance::{AllianceRank, AllianceRight};
use game_economy::Unit;
use platform_db::{
    alliance_attack_rule, alliance_chat_membership, alliance_may_fight_together,
    record_alliance_war_battle, release_departed_member, AccountCreateInput, AllianceCircularInput,
    AllianceError, AllianceFoundInput, AlliancePageChange, AttackRule, CargoShips,
    CommunicationEvidenceKey, Database, PrivacyAdminDecision, PrivacyAdminDecisionInput,
    PrivacyRequestCreateInput, PrivacyRequestType, TreasuryMove, TreasuryMoveInput,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

const STOCK: i64 = 10_000_000;

struct World {
    db: TestDatabase,
    database: Database,
    client: Client,
}

#[derive(Clone, Copy)]
struct Player {
    id: i32,
    planet: i32,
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

    /// A connection of the kind that the services have.
    async fn pooled_client(&self) -> deadpool_postgres::ClientWrapper {
        // Its task ends with the connection and is not ours to end.
        deadpool_postgres::ClientWrapper::new(self.db.client().await, tokio::spawn(async {}))
    }

    /// A player with a full planet that produces nothing.
    async fn player(&self, name: &str) -> Player {
        let id: i32 = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{name}@example.com"),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap()
            .id
            .parse()
            .unwrap();
        let planet = self
            .client
            .query_one(
                "UPDATE planets
                 SET metal = $2, crystal = $2, deuterium = $2,
                     metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                     metal_production_remainder = 0, crystal_production_remainder = 0,
                     deuterium_production_remainder = 0, large_cargo = 1000
                 WHERE user_id = $1 RETURNING id",
                &[&id, &STOCK],
            )
            .await
            .unwrap()
            .get(0);
        self.client
            .batch_execute(&format!(
                "INSERT INTO research (user_id) VALUES ({id}) ON CONFLICT DO NOTHING;
                 UPDATE research SET computer_technology = 50 WHERE user_id = {id};
                 UPDATE config_parameters SET current_value = '100'
                 WHERE parameter_key = 'fleet.max_active_per_planet';"
            ))
            .await
            .unwrap();
        Player { id, planet }
    }

    async fn found(&self, player: Player, tag: &str) -> i32 {
        self.database
            .found_alliance(player.id, &foundation(player, tag))
            .await
            .unwrap()
    }

    /// Founds an alliance and lets the others in, all as recruits.
    async fn alliance(&self, tag: &str, others: &[Player]) -> (Player, i32) {
        let founder = self.player(&format!("Founder{tag}")).await;
        let alliance = self.found(founder, tag).await;
        for other in others {
            self.join(founder, *other, alliance).await;
        }
        (founder, alliance)
    }

    async fn join(&self, reviewer: Player, player: Player, alliance: i32) {
        let application = self
            .database
            .apply_to_alliance(player.id, alliance, "Let me in")
            .await
            .unwrap();
        self.database
            .answer_alliance_application(reviewer.id, application, true)
            .await
            .unwrap();
    }

    async fn rank(&self, by: Player, member: Player, rank: AllianceRank) {
        self.database
            .change_alliance_rank(by.id, member.id, rank)
            .await
            .unwrap();
    }

    async fn number(&self, sql: &str) -> i64 {
        self.client.query_one(sql, &[]).await.unwrap().get(0)
    }

    /// Metal, crystal, deuterium and large cargo ships: on all planets, in all
    /// treasuries, in fleets, and held for fleets that will collect them. Fuel
    /// that was burnt counts too, so no transfer changes these numbers.
    async fn all_resources(&self) -> [i64; 4] {
        let row = self
            .client
            .query_one(
                "SELECT SUM(metal)::BIGINT, SUM(crystal)::BIGINT, SUM(deuterium)::BIGINT,
                        SUM(ships)::BIGINT
                 FROM (
                     SELECT metal::NUMERIC, crystal::NUMERIC, deuterium::NUMERIC,
                            large_cargo::NUMERIC AS ships FROM planets
                     UNION ALL
                     SELECT metal_treasury, crystal_treasury, deuterium_treasury, 0
                     FROM alliances
                     UNION ALL
                     SELECT cargo_metal, cargo_crystal, cargo_deuterium + fuel_consumed,
                            (SELECT SUM(current_count) FROM fleet_mission_ships
                             WHERE fleet_id = fleets.id) FROM fleets
                     UNION ALL
                     SELECT metal, crystal, deuterium, 0 FROM alliance_treasury_deliveries
                     WHERE direction = 'withdrawal' AND status = 'under_way'
                 ) AS held",
                &[],
            )
            .await
            .unwrap();
        [row.get(0), row.get(1), row.get(2), row.get(3)]
    }

    /// Every fleet reaches its target, or its home, now.
    async fn finish_phase(&self) {
        self.client
            .batch_execute(
                "UPDATE fleets SET phase_due_at = departed_at
                 WHERE status IN ('outbound', 'returning')",
            )
            .await
            .unwrap();
        // Launch times are whole seconds, rounded, so up to half a second ahead.
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let result = self
            .database
            .process_due_fleet_missions("alliance-test", 200, 30)
            .await
            .unwrap();
        assert_eq!(result.errors, Vec::<String>::new());
    }

    async fn treasury(&self) -> i64 {
        self.number("SELECT SUM(metal_treasury)::BIGINT FROM alliances")
            .await
    }

    async fn crystal(&self, player: Player) -> i64 {
        self.client
            .query_one(
                "SELECT crystal FROM planets WHERE id = $1",
                &[&player.planet],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// `users.alliance_id` must always say what `alliance_members` says.
    async fn assert_in_step(&self) {
        let wrong = self
            .number(
                "SELECT COUNT(*) FROM users AS account
                 FULL JOIN alliance_members AS member ON member.user_id = account.id
                 WHERE account.alliance_id IS DISTINCT FROM member.alliance_id",
            )
            .await;
        assert_eq!(wrong, 0, "users.alliance_id differs from alliance_members");
        let leaderless = self
            .number(
                "SELECT COUNT(*) FROM alliances AS alliance
                 WHERE alliance.disbanded_at IS NULL AND NOT EXISTS (
                    SELECT 1 FROM alliance_members AS member
                    WHERE member.alliance_id = alliance.id AND member.rank = 'founder'
                      AND member.user_id = alliance.founder_id)",
            )
            .await;
        assert_eq!(leaderless, 0, "an alliance has no founder");
    }

    async fn events(&self, player: Player) -> Vec<String> {
        self.client
            .query(
                "SELECT metadata->>'event' FROM notifications
                 WHERE user_id = $1 AND reference_type = 'alliance' ORDER BY id",
                &[&player.id],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect()
    }

    /// The erasure that the privacy worker carries out, unchanged.
    async fn erase(&self, player: Player) {
        let key = format!("alliance-erasure-{}", player.id);
        let request = self
            .database
            .create_privacy_request(PrivacyRequestCreateInput {
                universe_id: 1,
                user_id: player.id,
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
            let known = self
                .client
                .query_opt("SELECT id FROM users WHERE username = $1", &[&admin])
                .await
                .unwrap();
            let admin_user_id = match known {
                Some(row) => row.get(0),
                None => {
                    let id = self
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
                    self.db.grant_staff_role(id, "privacy_officer").await;
                    id
                }
            };
            self.database
                .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                    universe_id: 1,
                    request_id: request.id,
                    admin_user_id,
                    decision: PrivacyAdminDecision::Approve,
                    reason_code: "alliance_test".to_string(),
                })
                .await
                .unwrap();
        }
        let job = self
            .database
            .claim_privacy_jobs("alliance-worker", Some(1), 1, 60)
            .await
            .unwrap()[0]
            .id;
        let evidence = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
        self.database
            .complete_privacy_erasure_job(job, "alliance-worker", &evidence)
            .await
            .unwrap();
    }
}

fn foundation(player: Player, tag: &str) -> AllianceFoundInput {
    AllianceFoundInput {
        name: format!("Alliance {tag}"),
        tag: tag.to_string(),
        description: String::new(),
        planet_id: player.planet,
    }
}

fn transfer(player: Player, command: &str, amounts: [i64; 3]) -> TreasuryMoveInput {
    TreasuryMoveInput {
        command_id: command.to_string(),
        planet_id: player.planet,
        metal: amounts[0],
        crystal: amounts[1],
        deuterium: amounts[2],
        ships: CargoShips {
            small_cargo: 0,
            large_cargo: 1 + amounts
                .iter()
                .map(|amount| amount / 10_000)
                .sum::<i64>()
                .min(500),
        },
    }
}

fn rights(list: &[AllianceRight]) -> BTreeSet<AllianceRight> {
    list.iter().copied().collect()
}

fn forbidden<T: std::fmt::Debug>(result: Result<T, AllianceError>) {
    assert!(
        matches!(result, Err(AllianceError::Forbidden(_))),
        "{result:?}"
    );
}

fn conflict<T: std::fmt::Debug>(result: Result<T, AllianceError>) {
    assert!(
        matches!(result, Err(AllianceError::Conflict(_))),
        "{result:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_002_two_foundations_with_one_tag_give_one_alliance() {
    let world = World::new().await;
    let (one, two) = (world.player("One").await, world.player("Two").await);
    for round in 0..10 {
        let tag = format!("TAG{round}");
        let mut second = foundation(two, &tag.to_lowercase());
        second.name = format!("Another {round}");
        let first = foundation(one, &tag);
        let (a, b) = tokio::join!(
            world.database.found_alliance(one.id, &first),
            world.database.found_alliance(two.id, &second)
        );
        let (winner, loser) = match (&a, &b) {
            (Ok(_), Err(AllianceError::Conflict(_))) => (one, two),
            (Err(AllianceError::Conflict(_)), Ok(_)) => (two, one),
            other => panic!("one must win: {other:?}"),
        };
        assert_eq!(world.crystal(winner).await, STOCK - 50_000);
        assert_eq!(world.crystal(loser).await, STOCK, "the loser pays nothing");
        world.assert_in_step().await;
        world.database.leave_alliance(winner.id).await.unwrap();
        world
            .client
            .execute("UPDATE planets SET crystal = $1", &[&STOCK])
            .await
            .unwrap();
    }
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM alliances WHERE disbanded_at IS NULL")
            .await,
        0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scoped_alliance_cost_uses_the_founders_universe() {
    let world = World::new().await;
    let founder = world.player("Founder").await;
    world.client.batch_execute("UPDATE universes SET game_settings=game_settings||jsonb_build_object('alliance.creation_cost','4321')").await.unwrap();
    world
        .database
        .found_alliance(founder.id, &foundation(founder, "ABC"))
        .await
        .unwrap();
    assert_eq!(world.crystal(founder).await, STOCK - 4321);
}

#[tokio::test]
async fn all_001_founding_costs_crystal_and_needs_a_free_player() {
    let world = World::new().await;
    let founder = world.player("Founder").await;
    let poor = world.player("Poor").await;
    world
        .client
        .execute(
            "UPDATE planets SET crystal = 49999 WHERE id = $1",
            &[&poor.planet],
        )
        .await
        .unwrap();
    let refused = world
        .database
        .found_alliance(poor.id, &foundation(poor, "POOR"))
        .await;
    assert_eq!(refused, Err(AllianceError::InsufficientResources));
    let foreign = AllianceFoundInput {
        planet_id: poor.planet,
        ..foundation(founder, "ABC")
    };
    assert_eq!(
        world.database.found_alliance(founder.id, &foreign).await,
        Err(AllianceError::NotFound("Planet"))
    );
    world
        .client
        .execute(
            "UPDATE config_parameters SET current_value = '70000'
             WHERE parameter_key = 'alliance.creation_cost'",
            &[],
        )
        .await
        .unwrap();

    // One player who clicks twice.
    let input = foundation(founder, "ABC");
    let other = foundation(founder, "XYZ");
    let (a, b) = tokio::join!(
        world.database.found_alliance(founder.id, &input),
        world.database.found_alliance(founder.id, &other)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert_eq!(world.crystal(founder).await, STOCK - 70_000);
    world.assert_in_step().await;
    let home = world.database.alliance_home(founder.id).await.unwrap();
    assert_eq!(home.my_rank, AllianceRank::Founder);
    assert_eq!(home.my_rights.len(), AllianceRight::ALL.len());
    assert_eq!((home.profile.member_count, home.profile.rank), (1, 1));
}

#[tokio::test]
async fn all_003_applications_are_answered_once_by_those_with_the_right() {
    let world = World::new().await;
    let (recruit, player) = (world.player("Recruit").await, world.player("Player").await);
    let (founder, alliance) = world.alliance("AAA", &[recruit]).await;
    let database = &world.database;
    let long = "x".repeat(1_001);
    assert!(matches!(
        database.apply_to_alliance(player.id, alliance, &long).await,
        Err(AllianceError::Invalid(_))
    ));
    let text = "<script>alert('hi')</script>\nsecond line";
    let application = database
        .apply_to_alliance(player.id, alliance, text)
        .await
        .unwrap();
    conflict(database.apply_to_alliance(player.id, alliance, "").await);
    assert_eq!(
        world.events(founder).await.last().unwrap(),
        "application_received"
    );
    let waiting = database.alliance_applications(founder.id).await.unwrap();
    assert_eq!(waiting[0].message, text, "stored as written");
    forbidden(database.alliance_applications(recruit.id).await);
    forbidden(
        database
            .answer_alliance_application(recruit.id, application, true)
            .await,
    );
    database
        .answer_alliance_application(founder.id, application, false)
        .await
        .unwrap();
    assert_eq!(world.events(player).await, ["application_refused"]);
    assert_eq!(
        database
            .answer_alliance_application(founder.id, application, true)
            .await,
        Err(AllianceError::NotFound("Application"))
    );
    conflict(database.apply_to_alliance(player.id, alliance, "").await);
    // Refused twice by the same alliance: the old schema could not store that.
    world
        .client
        .execute(
            "UPDATE alliance_applications SET reviewed_at = reviewed_at - INTERVAL '2 days'",
            &[],
        )
        .await
        .unwrap();
    let again = database
        .apply_to_alliance(player.id, alliance, "")
        .await
        .unwrap();
    database
        .answer_alliance_application(founder.id, again, false)
        .await
        .unwrap();

    // Another alliance's application does not exist for this founder.
    let (_, other) = world.alliance("BBB", &[]).await;
    let elsewhere = database
        .apply_to_alliance(player.id, other, "")
        .await
        .unwrap();
    assert_eq!(
        database
            .answer_alliance_application(founder.id, elsewhere, true)
            .await,
        Err(AllianceError::NotFound("Application"))
    );
    assert_eq!(
        database
            .withdraw_alliance_application(founder.id, elsewhere)
            .await,
        Err(AllianceError::NotFound("Application"))
    );
    database
        .withdraw_alliance_application(player.id, elsewhere)
        .await
        .unwrap();
    database
        .change_alliance_page(
            founder.id,
            &AlliancePageChange {
                applications_open: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let late = world.player("Late").await;
    conflict(database.apply_to_alliance(late.id, alliance, "").await);
    world.assert_in_step().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_004_the_last_place_goes_to_one_and_a_player_joins_one_alliance() {
    let world = World::new().await;
    let (a, b) = (world.player("PlayerA").await, world.player("PlayerB").await);
    let (founder, alliance) = world.alliance("AAA", &[]).await;
    let (other_founder, other) = world.alliance("BBB", &[]).await;
    world
        .client
        .execute(
            "UPDATE config_parameters SET current_value = '2'
             WHERE parameter_key = 'alliance.max_members'",
            &[],
        )
        .await
        .unwrap();
    let database = &world.database;
    let first = database
        .apply_to_alliance(a.id, alliance, "")
        .await
        .unwrap();
    let second = database
        .apply_to_alliance(b.id, alliance, "")
        .await
        .unwrap();
    let (x, y) = tokio::join!(
        database.answer_alliance_application(founder.id, first, true),
        database.answer_alliance_application(founder.id, second, true)
    );
    assert_eq!(usize::from(x.is_ok()) + usize::from(y.is_ok()), 1);
    conflict(if x.is_ok() { y } else { x });
    world.assert_in_step().await;

    // Two alliances want the same player at the same moment.
    let player = world.player("Wanted").await;
    world
        .client
        .execute(
            "UPDATE config_parameters SET current_value = '100'
             WHERE parameter_key = 'alliance.max_members'",
            &[],
        )
        .await
        .unwrap();
    let one = database
        .apply_to_alliance(player.id, alliance, "")
        .await
        .unwrap();
    let two = database
        .invite_to_alliance(other_founder.id, "wanted")
        .await
        .unwrap();
    let (x, y) = tokio::join!(
        database.answer_alliance_application(founder.id, one, true),
        database.answer_alliance_invitation(player.id, two, true)
    );
    assert_eq!(
        usize::from(x.is_ok()) + usize::from(y.is_ok()),
        1,
        "{x:?} {y:?}"
    );
    let membership = alliance_chat_membership(&world.client, player.id)
        .await
        .unwrap();
    assert_eq!(membership, Some(if x.is_ok() { alliance } else { other }));
    world.assert_in_step().await;
}

#[tokio::test]
async fn all_003_invitations() {
    let world = World::new().await;
    let (player, other) = (world.player("Player").await, world.player("Other").await);
    let (founder, alliance) = world.alliance("AAA", &[]).await;
    let database = &world.database;
    let invitation = database
        .invite_to_alliance(founder.id, "Player")
        .await
        .unwrap();
    conflict(database.invite_to_alliance(founder.id, "Player").await);
    assert_eq!(
        database.invite_to_alliance(founder.id, "Nobody").await,
        Err(AllianceError::NotFound("Player"))
    );
    assert_eq!(world.events(player).await, ["invited"]);
    assert_eq!(
        database
            .answer_alliance_invitation(other.id, invitation, true)
            .await,
        Err(AllianceError::NotFound("Invitation")),
        "an invitation belongs to the one invited"
    );
    database
        .answer_alliance_invitation(player.id, invitation, false)
        .await
        .unwrap();
    conflict(database.invite_to_alliance(founder.id, "Player").await);

    let old = database
        .invite_to_alliance(founder.id, "Other")
        .await
        .unwrap();
    world
        .client
        .execute("UPDATE alliance_invitations SET expires_at = now()", &[])
        .await
        .unwrap();
    assert_eq!(
        database
            .answer_alliance_invitation(other.id, old, true)
            .await,
        Err(AllianceError::NotFound("Invitation"))
    );
    let fresh = database
        .invite_to_alliance(founder.id, "Other")
        .await
        .unwrap();
    assert_eq!(
        database
            .received_alliance_invitations(other.id)
            .await
            .unwrap()
            .len(),
        1
    );
    database
        .answer_alliance_invitation(other.id, fresh, true)
        .await
        .unwrap();
    assert_eq!(
        alliance_chat_membership(&world.client, other.id).await,
        Ok(Some(alliance))
    );
    world.assert_in_step().await;
}

#[tokio::test]
async fn all_005_all_006_every_action_asks_for_the_rank() {
    let world = World::new().await;
    let (officer, member, recruit) = (
        world.player("Officer").await,
        world.player("Member").await,
        world.player("Recruit").await,
    );
    let (founder, _) = world.alliance("AAA", &[officer, member, recruit]).await;
    let (_, other) = world.alliance("BBB", &[]).await;
    let database = &world.database;
    world.rank(founder, officer, AllianceRank::Officer).await;
    world.rank(founder, member, AllianceRank::Member).await;

    let circular = AllianceCircularInput {
        command_id: "c-1".to_string(),
        subject: "Hello".to_string(),
        text: "World".to_string(),
    };
    let none = rights(&[]);
    forbidden(database.kick_alliance_member(member.id, recruit.id).await);
    forbidden(database.invite_to_alliance(member.id, "Nobody").await);
    forbidden(database.send_alliance_circular(member.id, &circular).await);
    forbidden(database.declare_alliance_war(member.id, other, "").await);
    forbidden(database.propose_alliance_pact(member.id, other).await);
    forbidden(database.end_alliance_pact(member.id, other).await);
    forbidden(database.alliance_treasury(member.id, None, 10).await);
    forbidden(
        database
            .move_alliance_treasury(
                member.id,
                TreasuryMove::Withdrawal,
                &transfer(member, "w", [1, 0, 0]),
            )
            .await,
    );
    forbidden(
        database
            .change_alliance_page(member.id, &AlliancePageChange::default())
            .await,
    );
    forbidden(database.upload_alliance_logo(member.id, &tiny_png()).await);
    forbidden(
        database
            .change_alliance_rank(member.id, recruit.id, AllianceRank::Member)
            .await,
    );
    forbidden(
        database
            .set_alliance_rank_rights(member.id, AllianceRank::Recruit, &none)
            .await,
    );
    forbidden(database.transfer_alliance(member.id, recruit.id).await);
    forbidden(database.disband_alliance(member.id, "AAA").await);

    // The founder can give a right to a rank, and take it away again.
    forbidden(database.kick_alliance_member(officer.id, recruit.id).await);
    let kick = rights(&[AllianceRight::KickMembers, AllianceRight::ManageRanks]);
    database
        .set_alliance_rank_rights(founder.id, AllianceRank::Officer, &kick)
        .await
        .unwrap();
    forbidden(database.kick_alliance_member(officer.id, founder.id).await);
    forbidden(database.kick_alliance_member(officer.id, officer.id).await);
    // A rank with a right that the officer lacks is not theirs to give.
    database
        .set_alliance_rank_rights(
            founder.id,
            AllianceRank::Member,
            &rights(&[AllianceRight::WithdrawResources]),
        )
        .await
        .unwrap();
    forbidden(
        database
            .change_alliance_rank(officer.id, recruit.id, AllianceRank::Member)
            .await,
    );
    forbidden(
        database
            .change_alliance_rank(officer.id, recruit.id, AllianceRank::Officer)
            .await,
    );
    database
        .kick_alliance_member(officer.id, recruit.id)
        .await
        .unwrap();
    assert_eq!(world.events(recruit).await.last().unwrap(), "kicked");
    assert_eq!(
        database.kick_alliance_member(officer.id, recruit.id).await,
        Err(AllianceError::NotFound("Member"))
    );
    database
        .set_alliance_rank_rights(founder.id, AllianceRank::Officer, &none)
        .await
        .unwrap();
    forbidden(database.kick_alliance_member(officer.id, member.id).await);
    // Nobody can be made a second founder, not even by the first.
    forbidden(
        database
            .change_alliance_rank(founder.id, officer.id, AllianceRank::Founder)
            .await,
    );
    // Someone outside has no rights at all.
    assert_eq!(
        database.kick_alliance_member(recruit.id, member.id).await,
        Err(AllianceError::NotMember)
    );
    world.assert_in_step().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_right_taken_away_at_the_same_moment_is_not_used_afterwards() {
    let world = World::new().await;
    let (leader, member) = (world.player("Leader").await, world.player("Member").await);
    let (founder, alliance) = world.alliance("AAA", &[leader, member]).await;
    world.rank(founder, leader, AllianceRank::Leader).await;
    // The founder's demotion holds the lock while the leader's kick waits.
    let mut other = world.db.client().await;
    let transaction = other.transaction().await.unwrap();
    transaction
        .execute(
            "SELECT id FROM alliances WHERE id = $1 FOR UPDATE",
            &[&alliance],
        )
        .await
        .unwrap();
    transaction
        .execute(
            "UPDATE alliance_members SET rank = 'recruit' WHERE user_id = $1",
            &[&leader.id],
        )
        .await
        .unwrap();
    let database = world.database.clone();
    let kick =
        tokio::spawn(async move { database.kick_alliance_member(leader.id, member.id).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!kick.is_finished(), "the kick must wait for the lock");
    transaction.commit().await.unwrap();
    forbidden(kick.await.unwrap());
}

#[tokio::test]
async fn all_007_membership_and_pacts_decide_who_can_be_attacked() {
    let world = World::new().await;
    let (a, b) = (world.player("PlayerA").await, world.player("PlayerB").await);
    let loner = world.player("Loner").await;
    let loner_two = world.player("LonerTwo").await;
    let (founder, alliance) = world.alliance("AAA", &[a, b]).await;
    let (other_founder, other) = world.alliance("BBB", &[]).await;
    let (database, client) = (&world.database, &world.client);
    let rule = |x: Player, y: Player| alliance_attack_rule(client, x.id, y.id);

    assert_eq!(rule(a, b).await, Ok(AttackRule::SameAlliance));
    assert_eq!(rule(a, loner).await, Ok(AttackRule::Allowed));
    assert_eq!(rule(loner, loner_two).await, Ok(AttackRule::Allowed));
    assert_eq!(rule(a, other_founder).await, Ok(AttackRule::Allowed));
    assert_eq!(
        alliance_may_fight_together(client, a.id, b.id).await,
        Ok(true)
    );

    let proposal = database
        .propose_alliance_pact(founder.id, other)
        .await
        .unwrap();
    assert_eq!(
        rule(a, other_founder).await,
        Ok(AttackRule::Allowed),
        "a pact needs both"
    );
    conflict(
        database
            .propose_alliance_pact(other_founder.id, alliance)
            .await,
    );
    assert_eq!(
        database
            .answer_alliance_proposal(founder.id, proposal, true)
            .await,
        Err(AllianceError::NotFound("Proposal")),
        "nobody accepts their own proposal"
    );
    database
        .answer_alliance_proposal(other_founder.id, proposal, true)
        .await
        .unwrap();
    assert_eq!(rule(a, other_founder).await, Ok(AttackRule::Pact));
    assert_eq!(rule(other_founder, a).await, Ok(AttackRule::Pact));
    assert_eq!(
        alliance_may_fight_together(client, other_founder.id, a.id).await,
        Ok(true)
    );
    conflict(database.declare_alliance_war(founder.id, other, "").await);

    database.leave_alliance(a.id).await.unwrap();
    assert_eq!(rule(a, b).await, Ok(AttackRule::Allowed));
    assert_eq!(rule(other_founder, a).await, Ok(AttackRule::Allowed));
    assert_eq!(alliance_chat_membership(client, a.id).await, Ok(None));
    database
        .kick_alliance_member(founder.id, b.id)
        .await
        .unwrap();
    assert_eq!(rule(founder, b).await, Ok(AttackRule::Allowed));
    database
        .end_alliance_pact(other_founder.id, alliance)
        .await
        .unwrap();
    assert_eq!(rule(founder, other_founder).await, Ok(AttackRule::Allowed));
    assert_eq!(world.events(founder).await.last().unwrap(), "pact_ended");
    world.assert_in_step().await;
}

#[tokio::test]
async fn all_009_a_war_is_won_by_what_was_destroyed() {
    let world = World::new().await;
    let (soldier, late) = (world.player("Soldier").await, world.player("Late").await);
    let (founder, alliance) = world.alliance("AAA", &[soldier]).await;
    let (enemy, other) = world.alliance("BBB", &[]).await;
    let (database, client) = (&world.database, &world.client);
    let war = database
        .declare_alliance_war(founder.id, other, "You took my planet")
        .await
        .unwrap();
    conflict(database.declare_alliance_war(enemy.id, alliance, "").await);
    assert_eq!(world.events(enemy).await, ["war_declared"]);
    assert_eq!(world.events(soldier).await.last().unwrap(), "war_declared");
    world.join(founder, late, alliance).await;

    let mut raw = world.pooled_client().await;
    for (report, attacker, defender, a_lost, d_lost, expected) in [
        (1, soldier, enemy, 1, 10, true),
        // The same report again.
        (1, soldier, enemy, 1, 10, false),
        (2, enemy, soldier, 0, 4, true),
    ] {
        let transaction = raw.transaction().await.unwrap();
        let counted = record_alliance_war_battle(
            &transaction,
            report,
            attacker.id,
            defender.id,
            &[(Unit::LightFighter, a_lost)],
            &[(Unit::LightFighter, d_lost)],
        )
        .await
        .unwrap();
        transaction.commit().await.unwrap();
        assert_eq!(counted, expected);
    }
    let cost = Unit::LightFighter.spec().cost;
    let each = cost.metal + cost.crystal + cost.deuterium;
    let view = database.alliance_diplomacy(enemy.id).await.unwrap();
    let shown = &view.wars[0];
    assert_eq!(
        (
            shown.battles,
            shown.destroyed_by_us,
            shown.destroyed_by_them
        ),
        (2, 5 * each, 10 * each)
    );
    assert_eq!(shown.declaration, "You took my planet");

    // Nobody closed it, but its time is over: later battles do not count.
    client
        .execute("UPDATE alliance_wars SET ends_at = now()", &[])
        .await
        .unwrap();
    let transaction = raw.transaction().await.unwrap();
    let counted = record_alliance_war_battle(
        &transaction,
        3,
        enemy.id,
        soldier.id,
        &[],
        &[(Unit::Deathstar, 5)],
    )
    .await;
    assert_eq!(counted, Ok(false));
    transaction.commit().await.unwrap();
    assert_eq!(database.end_due_alliance_wars().await, Ok(1));
    assert_eq!(database.end_due_alliance_wars().await, Ok(0));
    let ours = database.alliance_diplomacy(founder.id).await.unwrap();
    assert_eq!((ours.wars[0].active, ours.wars[0].won), (false, Some(true)));
    let theirs = database.alliance_diplomacy(enemy.id).await.unwrap();
    assert_eq!(theirs.wars[0].won, Some(false));
    assert_eq!(world.events(soldier).await.last().unwrap(), "war_ended");
    let took_part = client
        .query(
            "SELECT user_id, battles_fought FROM war_participants WHERE war_id = $1
             ORDER BY user_id",
            &[&war],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get::<_, i32>(0), row.get::<_, i32>(1)))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        took_part,
        [(soldier.id, 2), (founder.id, 0), (enemy.id, 2)].into(),
        "who joined later has no share"
    );

    // A second war ends by agreement, without a battle: a draw.
    database
        .declare_alliance_war(enemy.id, alliance, "")
        .await
        .unwrap();
    let peace = database
        .propose_alliance_peace(enemy.id, alliance)
        .await
        .unwrap();
    database
        .answer_alliance_proposal(founder.id, peace, true)
        .await
        .unwrap();
    let last = &database.alliance_diplomacy(founder.id).await.unwrap().wars[0];
    assert_eq!((last.active, last.won), (false, None));
    assert_eq!(last.end_reason.as_deref(), Some("agreement"));
    conflict(database.propose_alliance_peace(enemy.id, alliance).await);
}

/// A battle holds the planet when it is entered in the war. An action of the
/// alliance that waits for that planet must not stand in its way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_battle_and_the_treasury_do_not_block_each_other() {
    let world = World::new().await;
    let soldier = world.player("Soldier").await;
    let (founder, _) = world.alliance("AAA", &[soldier]).await;
    let (enemy, other) = world.alliance("BBB", &[]).await;
    let database = &world.database;
    database
        .declare_alliance_war(founder.id, other, "")
        .await
        .unwrap();
    let mut raw = world.pooled_client().await;
    for (report, disband) in [(1, false), (2, true)] {
        let battle = raw.transaction().await.unwrap();
        battle
            .execute(
                "SELECT id FROM planets WHERE id = $1 FOR UPDATE",
                &[&founder.planet],
            )
            .await
            .unwrap();
        let running = database.clone();
        let action = tokio::spawn(async move {
            if disband {
                running.disband_alliance(founder.id, "AAA").await
            } else {
                let input = transfer(founder, "deposit", [1_000, 0, 0]);
                running
                    .move_alliance_treasury(founder.id, TreasuryMove::Deposit, &input)
                    .await
                    .map(|_| ())
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert!(!action.is_finished(), "the action must wait for the planet");
        let counted = record_alliance_war_battle(
            &battle,
            report,
            founder.id,
            enemy.id,
            &[],
            &[(Unit::LightFighter, 1)],
        )
        .await;
        assert_eq!(counted, Ok(true), "disband: {disband}");
        battle.commit().await.unwrap();
        assert_eq!(action.await.unwrap(), Ok(()), "disband: {disband}");
        // Something is in the treasury when the alliance ends.
        world.finish_phase().await;
    }
    let view = database.alliance_diplomacy(enemy.id).await.unwrap();
    assert_eq!((view.wars[0].battles, view.wars[0].won), (2, Some(false)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_010_a_circular_reaches_every_inbox_once() {
    let world = World::new().await;
    let (a, b) = (world.player("PlayerA").await, world.player("PlayerB").await);
    let outsider = world.player("Outsider").await;
    let (founder, _) = world.alliance("AAA", &[a, b]).await;
    let circular = AllianceCircularInput {
        command_id: "circular-1".to_string(),
        subject: "Attack at dawn".to_string(),
        text: "Bring <b>ships</b>".to_string(),
    };
    let (x, y) = tokio::join!(
        world.database.send_alliance_circular(founder.id, &circular),
        world.database.send_alliance_circular(founder.id, &circular)
    );
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_eq!((x.id, x.recipients), (y.id, y.recipients));
    assert_ne!(x.already_sent, y.already_sent);
    assert_eq!(x.recipients, 3);
    let inboxes = world
        .client
        .query(
            "SELECT to_user_id, content FROM messages
             WHERE message_type = 'alliance_circular' ORDER BY to_user_id",
            &[],
        )
        .await
        .unwrap();
    let reached = inboxes
        .iter()
        .map(|row| row.get::<_, i32>(0))
        .collect::<Vec<_>>();
    let mut expected = vec![a.id, b.id, founder.id];
    expected.sort_unstable();
    assert_eq!(reached, expected);
    assert!(!reached.contains(&outsider.id));
    assert_eq!(inboxes[0].get::<_, String>(1), "Bring <b>ships</b>");
    assert_eq!(world.events(a).await.last().unwrap(), "circular");
    conflict(
        world
            .database
            .send_alliance_circular(
                founder.id,
                &AllianceCircularInput {
                    command_id: "circular-2".to_string(),
                    ..circular
                },
            )
            .await,
    );
}

#[tokio::test]
async fn all_011_the_founder_hands_over_before_leaving() {
    let world = World::new().await;
    let (a, b) = (world.player("PlayerA").await, world.player("PlayerB").await);
    let (founder, alliance) = world.alliance("AAA", &[a, b]).await;
    let database = &world.database;
    conflict(database.leave_alliance(founder.id).await);
    assert_eq!(
        database.transfer_alliance(founder.id, i32::MAX).await,
        Err(AllianceError::NotFound("Member"))
    );
    database.transfer_alliance(founder.id, a.id).await.unwrap();
    world.assert_in_step().await;
    forbidden(database.transfer_alliance(founder.id, b.id).await);
    let old = database.alliance_home(founder.id).await.unwrap();
    assert_eq!(old.my_rank, AllianceRank::Leader);
    assert_eq!(old.profile.founder_id, a.id);
    database.leave_alliance(founder.id).await.unwrap();
    world.assert_in_step().await;

    assert!(matches!(
        database.disband_alliance(a.id, "aaa").await,
        Err(AllianceError::Invalid(_))
    ));
    database.disband_alliance(a.id, "AAA").await.unwrap();
    assert_eq!(world.events(b).await.last().unwrap(), "disbanded");
    assert_eq!(
        database.alliance_home(b.id).await,
        Err(AllianceError::NotMember)
    );
    assert_eq!(
        database.alliance_profile(b.id, alliance).await,
        Err(AllianceError::NotFound("Alliance"))
    );
    world.assert_in_step().await;
    // Name and tag are free again.
    world.found(b, "AAA").await;
    // The last member is the founder and ends the alliance by leaving.
    database.leave_alliance(b.id).await.unwrap();
    world.assert_in_step().await;
}

#[tokio::test]
async fn all_012_an_alliance_outlives_its_founder() {
    let world = World::new().await;
    let (veteran, officer, young) = (
        world.player("Veteran").await,
        world.player("Officer").await,
        world.player("Young").await,
    );
    let (founder, alliance) = world.alliance("AAA", &[veteran, officer, young]).await;
    let database = &world.database;
    world.rank(founder, officer, AllianceRank::Officer).await;
    world.rank(founder, young, AllianceRank::Officer).await;
    let deposit = transfer(founder, "gift", [500, 0, 0]);
    database
        .move_alliance_treasury(founder.id, TreasuryMove::Deposit, &deposit)
        .await
        .unwrap();

    world.finish_phase().await;
    world.finish_phase().await;

    // Erasure as it is today, without a call to this module: the next page
    // view repairs the alliance.
    world.erase(founder).await;
    let profile = database.alliance_profile(young.id, alliance).await.unwrap();
    assert_eq!(
        (profile.founder_id, profile.member_count),
        (officer.id, 3),
        "the longest-serving of the highest rank"
    );
    world.assert_in_step().await;
    let treasury = database
        .alliance_treasury(officer.id, None, 10)
        .await
        .unwrap();
    assert_eq!(treasury.metal, 500);
    assert_eq!(
        treasury.entries[0].username, None,
        "no name of an erased one"
    );

    // A ban with an end changes nothing; one without an end does.
    world
        .client
        .batch_execute(&format!(
            "UPDATE users SET is_banned = TRUE WHERE id = {0};
             INSERT INTO account_suspensions (user_id, reason, suspended_by, expires_at)
             VALUES ({0}, 'test', {0}, now() + INTERVAL '1 day');",
            officer.id
        ))
        .await
        .unwrap();
    let mut raw = world.pooled_client().await;
    let transaction = raw.transaction().await.unwrap();
    release_departed_member(&transaction, officer.id)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    let founder_now = "SELECT founder_id::BIGINT FROM alliances";
    assert_eq!(world.number(founder_now).await, i64::from(officer.id));
    world
        .client
        .execute("UPDATE account_suspensions SET expires_at = NULL", &[])
        .await
        .unwrap();
    let transaction = raw.transaction().await.unwrap();
    release_departed_member(&transaction, officer.id)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    assert_eq!(world.number(founder_now).await, i64::from(young.id));
    world.assert_in_step().await;
    assert_eq!(world.events(young).await.last().unwrap(), "founder_changed");

    // When nobody is left, the alliance ends.
    for player in [officer, veteran, young] {
        world.erase(player).await;
        let transaction = raw.transaction().await.unwrap();
        release_departed_member(&transaction, player.id)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
    }
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM alliances WHERE disbanded_at IS NOT NULL")
            .await,
        1
    );
    world.assert_in_step().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn all_014_concurrent_withdrawals_take_out_only_what_is_there() {
    let world = World::new().await;
    let mut leaders = Vec::new();
    for index in 0..8 {
        leaders.push(world.player(&format!("Leader{index}")).await);
    }
    let (founder, alliance) = world.alliance("AAA", &leaders).await;
    for leader in &leaders {
        world.rank(founder, *leader, AllianceRank::Leader).await;
    }
    let before = world.all_resources().await;
    world
        .database
        .move_alliance_treasury(
            founder.id,
            TreasuryMove::Deposit,
            &transfer(founder, "d", [100_000, 50_000, 0]),
        )
        .await
        .unwrap();
    assert_eq!(world.all_resources().await, before);
    assert_eq!(
        world.treasury().await,
        0,
        "nothing before the fleet arrives"
    );
    world.finish_phase().await;
    assert_eq!(world.all_resources().await, before);
    assert_eq!(world.treasury().await, 100_000);

    // 24 withdrawals of 10,000 metal compete for 100,000.
    let mut tasks = Vec::new();
    for (index, leader) in leaders.iter().copied().enumerate() {
        for attempt in 0..3 {
            let database = world.database.clone();
            tasks.push(tokio::spawn(async move {
                let input = transfer(leader, &format!("w-{index}-{attempt}"), [10_000, 0, 0]);
                database
                    .move_alliance_treasury(leader.id, TreasuryMove::Withdrawal, &input)
                    .await
            }));
        }
    }
    let (mut paid, mut refused) = (0, 0);
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => paid += 1,
            Err(AllianceError::InsufficientResources) => refused += 1,
            Err(error) => panic!("{error:?}"),
        }
    }
    assert_eq!((paid, refused), (10, 14));
    assert_eq!(world.all_resources().await, before, "nothing made or lost");
    let view = world
        .database
        .alliance_treasury(founder.id, None, 100)
        .await
        .unwrap();
    assert_eq!((view.metal, view.crystal), (0, 50_000));
    assert_eq!(view.entries.len(), 11);
    assert_eq!(view.entries[0].metal_after, 0);
    assert_eq!(view.deliveries.len(), 10);
    world.finish_phase().await;
    world.finish_phase().await;
    assert_eq!(world.all_resources().await, before);
    let view = world
        .database
        .alliance_treasury(founder.id, None, 100)
        .await
        .unwrap();
    assert_eq!((view.entries.len(), view.deliveries.len()), (11, 0));

    // The ledger adds up to the stock.
    let ledger = world
        .number(&format!(
            "SELECT SUM(CASE WHEN kind = 'deposit' THEN metal ELSE -metal END)::BIGINT
             FROM alliance_treasury_entries WHERE alliance_id = {alliance}"
        ))
        .await;
    assert_eq!(ledger, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_014_limits_repeats_and_refusals() {
    let world = World::new().await;
    let member = world.player("Member").await;
    let (founder, _) = world.alliance("AAA", &[member]).await;
    let database = &world.database;
    let before = world.all_resources().await;
    let deposit = |command: &str, amounts| {
        let input = transfer(member, command, amounts);
        async move {
            database
                .move_alliance_treasury(member.id, TreasuryMove::Deposit, &input)
                .await
        }
    };
    let withdraw = |command: &str, amounts| {
        let input = transfer(founder, command, amounts);
        async move {
            database
                .move_alliance_treasury(founder.id, TreasuryMove::Withdrawal, &input)
                .await
        }
    };
    for amounts in [[0, 0, 0], [-5, 10, 0], [i64::MAX, 1, 0]] {
        assert!(matches!(
            deposit("bad", amounts).await,
            Err(AllianceError::Invalid(_))
        ));
    }
    // The same request twice at once pays once.
    let (a, b) = tokio::join!(
        deposit("same", [2_000_000, 0, 0]),
        deposit("same", [2_000_000, 0, 0])
    );
    assert_eq!(a.unwrap(), b.unwrap());
    conflict(deposit("same", [1, 0, 0]).await);
    assert_eq!(
        deposit("more", [0, 3_000_001, 0]).await,
        Err(AllianceError::LimitReached {
            remaining: 3_000_000
        })
    );
    assert_eq!(
        withdraw("early", [1, 0, 0]).await,
        Err(AllianceError::InsufficientResources),
        "the deposit is still on its way"
    );
    world.finish_phase().await;
    assert_eq!(
        deposit("more", [0, 3_000_001, 0]).await,
        Err(AllianceError::LimitReached {
            remaining: 3_000_000
        }),
        "counted once, not twice, after the arrival"
    );
    let foreign = TreasuryMoveInput {
        planet_id: founder.planet,
        ..transfer(member, "foreign", [1, 0, 0])
    };
    assert_eq!(
        database
            .move_alliance_treasury(member.id, TreasuryMove::Deposit, &foreign)
            .await,
        Err(AllianceError::NotFound("Planet"))
    );

    // Two withdrawals that each fit the daily limit, but not together.
    let (a, b) = tokio::join!(
        withdraw("w1", [600_000, 0, 0]),
        withdraw("w2", [600_000, 0, 0])
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let refused = if a.is_ok() { b } else { a };
    assert_eq!(
        refused,
        Err(AllianceError::LimitReached { remaining: 400_000 })
    );
    assert_eq!(
        withdraw("w3", [0, 0, 1]).await,
        Err(AllianceError::InsufficientResources)
    );
    world
        .client
        .execute(
            "UPDATE users SET vacation_mode = TRUE, vacation_started_at = now() WHERE id = $1",
            &[&founder.id],
        )
        .await
        .unwrap();
    conflict(withdraw("w4", [1, 0, 0]).await);
    assert_eq!(world.all_resources().await, before);

    // What is left is shared when the alliance ends.
    database.disband_alliance(founder.id, "AAA").await.unwrap();
    assert_eq!(world.all_resources().await, before);
    assert_eq!(
        world
            .number("SELECT SUM(metal_treasury)::BIGINT FROM alliances")
            .await,
        0
    );
    assert_eq!(
        world
            .number(
                "SELECT SUM(metal)::BIGINT FROM alliance_treasury_entries WHERE kind = 'payout'"
            )
            .await,
        1_400_000
    );
    // The withdrawal ordered before the end is still collected.
    world.finish_phase().await;
    world.finish_phase().await;
    assert_eq!(world.all_resources().await, before);
    assert_eq!(
        world
            .number("SELECT SUM(cargo_metal)::BIGINT FROM fleets")
            .await,
        0
    );
}

/// ALL-014 by fleet: every way in which a transport can end.
#[tokio::test]
async fn all_014_transports_end_in_the_stock_or_at_home() {
    let world = World::new().await;
    let (member, leader) = (world.player("Member").await, world.player("Leader").await);
    let (founder, alliance) = world.alliance("AAA", &[member, leader]).await;
    world.rank(founder, leader, AllianceRank::Leader).await;
    let database = &world.database;
    let before = world.all_resources().await;
    let send = |player: Player, direction, command: &'static str, metal: i64| async move {
        database
            .move_alliance_treasury(
                player.id,
                direction,
                &transfer(player, command, [metal, 0, 0]),
            )
            .await
            .unwrap()
    };
    let recall = |player: Player, fleet_id: i32| async move {
        database
            .recall_fleet(&player.id.to_string(), 1, &fleet_id.to_string())
            .await
            .unwrap()
    };
    let status = |command: &'static str| {
        let client = &world.client;
        async move {
            client
                .query_one(
                    "SELECT status FROM alliance_treasury_deliveries WHERE command_id = $1",
                    &[&command],
                )
                .await
                .unwrap()
                .get::<_, String>(0)
        }
    };
    let metal_of = |player: Player| {
        let client = &world.client;
        async move {
            client
                .query_one(
                    "SELECT metal::BIGINT FROM planets WHERE id = $1",
                    &[&player.planet],
                )
                .await
                .unwrap()
                .get::<_, i64>(0)
        }
    };

    // The place is where the founder lived, and stays there when others lead.
    let place = database
        .alliance_treasury(founder.id, None, 1)
        .await
        .unwrap()
        .place;
    let home = world
        .client
        .query_one(
            "SELECT galaxy, system FROM planets WHERE id = $1",
            &[&founder.planet],
        )
        .await
        .unwrap();
    assert_eq!(place, (home.get(0), home.get(1), 16));
    database
        .transfer_alliance(founder.id, leader.id)
        .await
        .unwrap();
    let moved = database
        .alliance_treasury(leader.id, None, 1)
        .await
        .unwrap();
    assert_eq!(moved.place, place);

    // Even the founder has a flight; nothing is in the stock before it ends.
    let deposit = send(founder, TreasuryMove::Deposit, "near", 50_000).await;
    assert!(deposit.arrives_at_unix > 0 && deposit.returns_at_unix > deposit.arrives_at_unix);
    assert_eq!(world.treasury().await, 0);
    assert_eq!(metal_of(founder).await, STOCK - 50_000);
    world.finish_phase().await;
    assert_eq!(
        (world.treasury().await, status("near").await.as_str()),
        (50_000, "done")
    );

    // Called back with its cargo.
    let deposit = send(member, TreasuryMove::Deposit, "back", 40_000).await;
    recall(member, deposit.fleet_id).await;
    world.finish_phase().await;
    assert_eq!(
        (world.treasury().await, status("back").await.as_str()),
        (50_000, "recalled")
    );
    assert_eq!(metal_of(member).await, STOCK);

    // Kicked on the way.
    send(member, TreasuryMove::Deposit, "kicked", 40_000).await;
    database
        .kick_alliance_member(leader.id, member.id)
        .await
        .unwrap();
    world.finish_phase().await;
    assert_eq!(
        (world.treasury().await, status("kicked").await.as_str()),
        (50_000, "refused")
    );
    world.finish_phase().await;
    assert_eq!(metal_of(member).await, STOCK);
    assert_eq!(world.all_resources().await, before);

    // A withdrawal called back, and one whose member lost the right.
    let withdrawal = send(leader, TreasuryMove::Withdrawal, "w-back", 30_000).await;
    assert_eq!(world.treasury().await, 20_000, "reserved at once");
    assert_eq!(metal_of(leader).await, STOCK, "but not on the planet");
    recall(leader, withdrawal.fleet_id).await;
    assert_eq!(
        (world.treasury().await, status("w-back").await.as_str()),
        (50_000, "recalled")
    );
    send(founder, TreasuryMove::Withdrawal, "w-demoted", 30_000).await;
    world.rank(leader, founder, AllianceRank::Recruit).await;
    world.finish_phase().await;
    assert_eq!(
        (world.treasury().await, status("w-demoted").await.as_str()),
        (50_000, "refused")
    );
    world.finish_phase().await;
    assert_eq!(world.all_resources().await, before);

    // Collected, and on the planet only when the fleet is back.
    send(leader, TreasuryMove::Withdrawal, "w-good", 30_000).await;
    world.finish_phase().await;
    assert_eq!(metal_of(leader).await, STOCK);
    world.finish_phase().await;
    assert_eq!(metal_of(leader).await, STOCK + 30_000);
    assert_eq!(world.all_resources().await, before);
    let ledger = world
        .number(&format!(
            "SELECT SUM(CASE WHEN kind IN ('deposit', 'refund') THEN metal ELSE -metal END)::BIGINT
             FROM alliance_treasury_entries WHERE alliance_id = {alliance}"
        ))
        .await;
    assert_eq!(ledger, world.treasury().await);

    // No room for the amount, and no ships.
    let few = TreasuryMoveInput {
        ships: CargoShips {
            small_cargo: 0,
            large_cargo: 1,
        },
        ..transfer(leader, "few", [500_000, 0, 0])
    };
    assert!(matches!(
        database
            .move_alliance_treasury(leader.id, TreasuryMove::Deposit, &few)
            .await,
        Err(AllianceError::Invalid(_))
    ));
    let missing = TreasuryMoveInput {
        ships: CargoShips {
            small_cargo: 1,
            large_cargo: 100,
        },
        ..few
    };
    conflict(
        database
            .move_alliance_treasury(leader.id, TreasuryMove::Deposit, &missing)
            .await,
    );
    assert_eq!(world.all_resources().await, before);
}

/// The smallest valid picture: one transparent pixel.
fn tiny_png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60,
        0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0x7a, 0x5e, 0xab, 0x3f, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ]
}

#[tokio::test]
async fn all_013_page_texts_logo_and_directory() {
    let world = World::new().await;
    let member = world.player("Member").await;
    let outsider = world.player("Outsider").await;
    let (founder, alliance) = world.alliance("AAA", &[member]).await;
    let (strong, _) = world.alliance("BBB", &[]).await;
    let database = &world.database;
    world
        .client
        .execute(
            "UPDATE player_scores SET total_score =
                CASE WHEN user_id = $1 THEN 900 WHEN user_id = $2 THEN 300 ELSE 200 END",
            &[&strong.id, &founder.id],
        )
        .await
        .unwrap();
    let text = "Hello <img src=x onerror=alert(1)>";
    database
        .change_alliance_page(
            founder.id,
            &AlliancePageChange {
                description: Some(text.to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    database
        .upload_alliance_logo(founder.id, &tiny_png())
        .await
        .unwrap();
    assert!(matches!(
        database.upload_alliance_logo(founder.id, b"<svg/>").await,
        Err(AllianceError::Invalid(_))
    ));
    let profile = database
        .alliance_profile(outsider.id, alliance)
        .await
        .unwrap();
    assert_eq!(profile.description, text);
    assert_eq!(
        (profile.score, profile.rank),
        (500, 2),
        "sum of the members"
    );
    assert!(profile.has_uploaded_logo);
    assert_eq!(
        database.alliance_logo(alliance).await.unwrap().0,
        "image/png"
    );
    database
        .change_alliance_page(
            founder.id,
            &AlliancePageChange {
                logo_preset: Some("comet".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        database.alliance_logo(alliance).await,
        Err(AllianceError::NotFound("Logo"))
    );

    let (all, total) = database
        .alliance_directory(outsider.id, "", 1)
        .await
        .unwrap();
    assert_eq!(
        (all[0].tag.as_str(), all[1].tag.as_str(), total),
        ("BBB", "AAA", 2)
    );
    let (found, _) = database
        .alliance_directory(outsider.id, "aa", 1)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rank, 2, "a search keeps the real rank");
    let (none, _) = database
        .alliance_directory(outsider.id, "%", 1)
        .await
        .unwrap();
    assert!(none.is_empty());

    let own = database.alliance_roster(member.id, alliance).await.unwrap();
    assert_eq!(own[0].user_id, founder.id);
    assert_eq!(own[0].online, Some(false));
    let public = database
        .alliance_roster(outsider.id, alliance)
        .await
        .unwrap();
    assert!(public.iter().all(|row| row.online.is_none()));
}

#[tokio::test]
async fn alliances_of_another_universe_do_not_exist() {
    let world = World::new().await;
    let (founder, alliance) = world.alliance("AAA", &[]).await;
    let stranger = world.player("Stranger").await;
    let (far, far_alliance) = world.alliance("BBB", &[]).await;
    // Only the lookup by universe matters here, so the planets stay behind.
    world
        .client
        .batch_execute(&format!(
            "SET session_replication_role = replica;
             UPDATE users SET universe_id = 999 WHERE id IN ({}, {});
             SET session_replication_role = origin;",
            stranger.id, far.id
        ))
        .await
        .unwrap();
    let database = &world.database;
    let missing = Err(AllianceError::NotFound("Alliance"));
    assert_eq!(
        database
            .alliance_profile(stranger.id, alliance)
            .await
            .map(|_| 0),
        missing
    );
    assert_eq!(
        database.apply_to_alliance(stranger.id, alliance, "").await,
        missing
    );
    assert_eq!(
        database
            .declare_alliance_war(founder.id, far_alliance, "")
            .await,
        missing
    );
    assert_eq!(
        database.invite_to_alliance(founder.id, "Stranger").await,
        Err(AllianceError::NotFound("Player"))
    );
}

/// Steps 130 to 132 on a database with alliances that something else wrote.
#[tokio::test]
async fn old_alliances_are_made_consistent() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(121).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash)
             SELECT 100 + number, 'player' || number, number || '@example.com', 'x'
             FROM generate_series(1, 6) AS number;
             INSERT INTO alliances (id, name, tag, founder_id) VALUES
                (1, 'First', 'ONE', 101), (2, 'FIRST', 'one', 102), (3, 'Empty', 'THREE', 101);
             INSERT INTO alliance_members (alliance_id, user_id, rank, joined_at) VALUES
                (1, 101, 'member', now()), (1, 103, 'founder', now()),
                (1, 104, 'recruit', now()), (2, 104, 'recruit', now() - INTERVAL '1 day');
             UPDATE users SET alliance_id = 1 WHERE id IN (104, 105);
             INSERT INTO alliance_applications (alliance_id, user_id, status) VALUES
                (1, 106, 'pending'), (1, 101, 'pending');
             INSERT INTO alliance_wars (attacker_alliance_id, defender_alliance_id)
             VALUES (1, 2), (2, 1);",
        )
        .await
        .unwrap();
    db.migrate().await;
    let members = client
        .query(
            "SELECT user_id, alliance_id, rank::TEXT FROM alliance_members ORDER BY user_id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect::<Vec<(i32, i32, String)>>();
    let member = |user, alliance, rank: &str| (user, alliance, rank.to_string());
    assert_eq!(
        members,
        [
            member(101, 1, "founder"),
            member(102, 2, "founder"),
            member(103, 1, "leader"),
            member(104, 1, "recruit"),
        ]
    );
    let count = |sql: &'static str| {
        let client = &client;
        async move { client.query_one(sql, &[]).await.unwrap().get::<_, i64>(0) }
    };
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM users LEFT JOIN alliance_members AS member
                ON member.user_id = users.id
             WHERE users.alliance_id IS DISTINCT FROM member.alliance_id"
        )
        .await,
        0
    );
    assert_eq!(
        count("SELECT COUNT(DISTINCT lower(tag)) FROM alliances WHERE disbanded_at IS NULL").await,
        2
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM alliances WHERE disbanded_at IS NOT NULL AND id = 3").await,
        1
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM alliance_applications WHERE status = 'pending'").await,
        1
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM alliance_wars WHERE status = 'active'").await,
        1
    );
}
