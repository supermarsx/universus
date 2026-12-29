//! Joint attacks, joint defence and the alliance depot (ACS-001 to ACS-012).

mod fleet_support;

use std::time::Duration;

use fleet_support::{Holdings, Player, World};
use game_combat::{resolve_battle, Battle, CombatRules, Combatant, CombatantReport};
use game_economy::Unit;
use game_messaging::MessageKind;
use platform_db::{
    AccountCreateInput, BlockScope, BlockTarget, CombatReportRow, CommunicationEvidenceKey,
    DepotSupplyInput, FleetLaunchInput, FleetMissionRow, FleetWriteError, LiveAudience,
    LiveContent, LiveEvent, MessageBox, PremiumPurchaseInput, PrivacyAdminDecision,
    PrivacyAdminDecisionInput, PrivacyRequestCreateInput, PrivacyRequestType, RuleBan,
    SimulatedBattle, SimulatedFleet, UniverseActor, UniverseChange,
};

/// Raider, Wingman and Reserve are allied, and so are Settler and Guardian.
/// Reserve never takes part, and Bystander has no alliance.
struct Front {
    world: World,
    second: Player,
    friend: Player,
    reserve: Player,
}

const RAIDERS: i32 = 1;
const SETTLERS: i32 = 2;

async fn newcomer(world: &World, name: &str) -> Player {
    let account = world
        .database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{}@example.test", name.to_ascii_lowercase()),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .expect("register player");
    let user_id = account.id.parse::<i32>().unwrap();
    platform_testkit::verify_address(&world.client, user_id).await;
    let planet = world
        .client
        .query_one(
            "UPDATE planets AS home SET galaxy = 1, system = 1, position = (
                 SELECT MIN(place) FROM generate_series(1, 15) AS place
                 WHERE NOT EXISTS (
                     SELECT 1 FROM planets AS other
                     WHERE other.universe_id = home.universe_id AND other.galaxy = 1
                       AND other.system = 1 AND other.position = place)),
                 metal = 1000000, crystal = 1000000, deuterium = 100000000,
                 metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                 last_resource_update = clock_timestamp()
             WHERE user_id = $1
             RETURNING id, galaxy, system, position",
            &[&user_id],
        )
        .await
        .unwrap();
    world
        .client
        .execute(
            "INSERT INTO research (user_id, computer_technology) VALUES ($1, 200)
             ON CONFLICT (user_id) DO UPDATE SET computer_technology = 200",
            &[&user_id],
        )
        .await
        .unwrap();
    Player {
        id: account.id,
        user_id,
        planet_id: planet.get("id"),
        coordinates: (
            planet.get("galaxy"),
            planet.get("system"),
            planet.get("position"),
        ),
    }
}

impl Front {
    async fn create() -> Self {
        let world = World::create().await;
        let second = newcomer(&world, "Wingman").await;
        let friend = newcomer(&world, "Guardian").await;
        let reserve = newcomer(&world, "Reserve").await;
        world
            .client
            .batch_execute(&format!(
                "INSERT INTO alliances (id, name, tag, founder_id) VALUES
                    ({RAIDERS}, 'North', 'NRTH', {raider}),
                    ({SETTLERS}, 'South', 'STH', {settler});
                 INSERT INTO alliance_members (alliance_id, user_id) VALUES
                    ({RAIDERS}, {raider}), ({RAIDERS}, {second}), ({RAIDERS}, {reserve}),
                    ({SETTLERS}, {settler}), ({SETTLERS}, {friend})
                 ON CONFLICT DO NOTHING;
                 UPDATE users SET alliance_id = member.alliance_id
                 FROM alliance_members AS member WHERE member.user_id = users.id;",
                raider = world.attacker.user_id,
                settler = world.defender.user_id,
                second = second.user_id,
                reserve = reserve.user_id,
                friend = friend.user_id,
            ))
            .await
            .unwrap();
        for player in [&world.attacker, &second, &friend, &reserve] {
            world
                .stock(player.planet_id, "cruiser = 100, large_cargo = 100")
                .await;
        }
        Self {
            world,
            second,
            friend,
            reserve,
        }
    }

    fn everyone(&self) -> [&Player; 6] {
        [
            &self.world.attacker,
            &self.world.defender,
            &self.world.outsider,
            &self.second,
            &self.friend,
            &self.reserve,
        ]
    }

    /// An order of any player against the planet of the defender.
    fn order(
        &self,
        player: &Player,
        command: &str,
        mission: &str,
        ships: &[(&str, i64)],
    ) -> FleetLaunchInput {
        FleetLaunchInput {
            user_id: player.id.clone(),
            origin_planet_id: player.planet_id.to_string(),
            ..self.world.mission(command, mission, "planet", ships)
        }
    }

    fn joining(
        &self,
        player: &Player,
        command: &str,
        group: i32,
        ships: &[(&str, i64)],
    ) -> FleetLaunchInput {
        FleetLaunchInput {
            acs_group_id: Some(group),
            ..self.order(player, command, "acs_join", ships)
        }
    }

    /// The first attacker opens a joint attack with this fleet.
    async fn open(&self, ships: &[(&str, i64)]) -> (i32, FleetMissionRow) {
        let world = &self.world;
        let lead = world
            .launch(self.order(&world.attacker, "lead", "attack", ships))
            .await
            .unwrap();
        let group = world
            .database
            .open_acs_group(&world.attacker.id, world.universe_id, &lead.id)
            .await
            .unwrap();
        (group, lead)
    }

    async fn invite(&self, group: i32, name: &str) -> Result<(), FleetWriteError> {
        self.world
            .database
            .invite_to_acs_group(
                &self.world.attacker.id,
                self.world.universe_id,
                &group.to_string(),
                name,
            )
            .await
    }

    /// Raider and Wingman on their way together.
    async fn joint(&self, ships: &[(&str, i64)]) -> (i32, FleetMissionRow, FleetMissionRow) {
        let (group, lead) = self.open(ships).await;
        self.invite(group, "Wingman").await.unwrap();
        let second = self
            .world
            .launch(self.joining(&self.second, "second", group, ships))
            .await
            .unwrap();
        // The second one flies a little further and may have moved the arrival.
        let lead = self.fleet(&self.world.attacker, &lead.id).await;
        (group, lead, second)
    }

    /// The ally of the defender holds at the defended planet.
    async fn guard(&self, ships: &[(&str, i64)], hold_seconds: i64) -> FleetMissionRow {
        let mut order = self.order(&self.friend, "guard", "acs_defend", ships);
        order.hold_seconds = hold_seconds;
        let fleet = self.world.launch(order).await.unwrap();
        self.arrive().await;
        assert_eq!(self.world.tick().await.arrivals, 1);
        let fleet = self.fleet(&self.friend, &fleet.id).await;
        assert_eq!(fleet.status, "holding");
        fleet
    }

    async fn fleet(&self, player: &Player, id: &str) -> FleetMissionRow {
        self.world
            .database
            .fleet_mission_for_user(&player.id, self.world.universe_id, id)
            .await
            .unwrap()
            .expect("own fleet")
    }

    /// Fleets on their way arrive now. Those that hold stay.
    async fn arrive(&self) {
        self.phase_ends("outbound").await;
    }

    async fn phase_ends(&self, status: &str) {
        self.world
            .client
            .execute(
                "UPDATE fleets SET phase_due_at = departed_at WHERE status = $1",
                &[&status],
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
    }

    async fn count(&self, table: &str) -> i64 {
        self.world
            .number(&format!("SELECT COUNT(*) FROM {table}"))
            .await
    }

    async fn report(&self, player: &Player, id: &str) -> Option<CombatReportRow> {
        self.world
            .database
            .combat_report_for_user(&player.id, self.world.universe_id, id)
            .await
            .unwrap()
    }

    async fn only_report(&self) -> String {
        assert_eq!(self.count("combat_reports").await, 1);
        self.world
            .number("SELECT id::BIGINT FROM combat_reports")
            .await
            .to_string()
    }

    /// Reports in the inbox, each with the side the player was on.
    async fn inbox(&self, player: &Player) -> Vec<(String, String)> {
        self.world
            .database
            .list_player_messages(
                player.user_id,
                MessageBox::Inbox,
                Some(MessageKind::Battle),
                None,
                50,
            )
            .await
            .unwrap()
            .into_iter()
            .map(|message| {
                let report = message.report.expect("a report");
                (report.report_id.to_string(), report.role.expect("a side"))
            })
            .collect()
    }

    async fn all_holdings(&self) -> Holdings {
        let mut sum = Holdings {
            metal: 0,
            crystal: 0,
            deuterium: 0,
            ships: 0,
        };
        for player in self.everyone() {
            let own = self.world.holdings(player).await;
            sum.metal += own.metal;
            sum.crystal += own.crystal;
            sum.deuterium += own.deuterium;
            sum.ships += own.ships;
        }
        sum
    }

    /// The shares of the attackers add up to the loot of the battle, which is
    /// what the planet lost, and each fits the hold it is in.
    async fn check_shares(&self, report: &str) -> i64 {
        let rows = self
            .world
            .client
            .query(
                "SELECT part.side, part.cargo_capacity, part.cargo_kept, part.loot_metal,
                        part.loot_crystal, part.loot_deuterium, fleet.cargo_metal,
                        fleet.cargo_crystal, fleet.cargo_deuterium
                 FROM combat_report_participants AS part
                 LEFT JOIN fleets AS fleet ON fleet.id = part.fleet_id
                 WHERE part.report_id = $1::TEXT::INTEGER AND part.side = 'attacker'",
                &[&report],
            )
            .await
            .unwrap();
        let mut sums = [0_i64; 3];
        for row in &rows {
            let share: [i64; 3] = [row.get(3), row.get(4), row.get(5)];
            let carried: [i64; 3] = [row.get(6), row.get(7), row.get(8)];
            let kept = row.get::<_, i64>("cargo_kept");
            assert!(kept + share.iter().sum::<i64>() <= row.get("cargo_capacity"));
            assert!(share.iter().sum::<i64>() > 0, "everyone gets a share");
            for index in 0..3 {
                assert!(carried[index] >= share[index]);
                sums[index] += share[index];
            }
        }
        let total = self
            .world
            .client
            .query_one(
                "SELECT loot_metal, loot_crystal, loot_deuterium FROM combat_reports
                 WHERE id = $1::TEXT::INTEGER",
                &[&report],
            )
            .await
            .unwrap();
        let total: [i64; 3] = [total.get(0), total.get(1), total.get(2)];
        assert_eq!(sums, total);
        sums.iter().sum()
    }
}

fn hints(events: &[LiveEvent], player: &Player, wanted: &str) -> usize {
    events
        .iter()
        .filter(|event| {
            event.event_type == wanted
                && matches!(event.content, LiveContent::Hint(_))
                && matches!(event.audience,
                    LiveAudience::Player { user_id, .. } if user_id == player.user_id)
        })
        .count()
}

fn refused(result: Result<FleetMissionRow, String>, words: &str) {
    let error = result.expect_err(words);
    assert!(error.contains(words), "{error} instead of {words}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_attackers_and_an_ally_of_the_defender_fight_one_battle() {
    let front = Front::create().await;
    let world = &front.world;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO alliance_wars (attacker_alliance_id, defender_alliance_id, status,
                                        started_at, ends_at)
             VALUES ({RAIDERS}, {SETTLERS}, 'active', now(), now() + INTERVAL '3 days')"
        ))
        .await
        .unwrap();
    front.guard(&[("cruiser", 5)], 7_200).await;
    let cursor = world.database.live_cursor().await.unwrap();
    let (group, lead, second) = front.joint(&[("cruiser", 60), ("large_cargo", 10)]).await;
    assert_eq!(second.arrives_at_unix, lead.arrives_at_unix);
    let before = front.all_holdings().await;

    front.arrive().await;
    // Two schedulers at once.
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!(one.failed + two.failed, 0, "{one:?} {two:?}");
    assert_eq!(one.arrivals + two.arrivals, 1, "one battle, resolved once");
    assert_eq!(world.tick().await.arrivals, 0);

    let report = front.only_report().await;
    assert_eq!(front.count("combat_report_participants").await, 4);
    let fighters = [
        (&world.attacker, "attacker"),
        (&front.second, "attacker"),
        (&world.defender, "defender"),
        (&front.friend, "defender"),
    ];
    for (player, side) in fighters {
        let read = front.report(player, &report).await.expect("a participant");
        assert_eq!(read.summary.role, side);
        assert_eq!(read.summary.winner, "attacker");
        let named = read
            .participants
            .iter()
            .map(|part| (part.side.as_str(), part.slot, part.username.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(
            named,
            [
                ("attacker", 0, Some("Raider")),
                ("attacker", 1, Some("Wingman")),
                ("defender", 0, Some("Settler")),
                ("defender", 1, Some("Guardian")),
            ]
        );
        // Each attacker sees the own share of the loot, and nobody another's.
        for part in &read.participants {
            assert_eq!(
                part.own_loot.is_some(),
                part.user_id == Some(player.user_id) && side == "attacker"
            );
        }
        assert_eq!(read.participants[3].forces["cruiser"], 5);
        assert_eq!(read.participants[3].losses["cruiser"], 5);
        assert_eq!(
            front.inbox(player).await,
            [(report.clone(), side.to_string())]
        );
        let listed = world
            .database
            .combat_reports_for_user(&player.id, world.universe_id, None, 10)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
    }
    // An ally who stayed at home, a stranger, and a participant's own number in
    // another universe.
    for player in [&front.reserve, &world.outsider] {
        assert!(front.report(player, &report).await.is_none());
        assert!(front.inbox(player).await.is_empty());
    }
    assert!(world
        .database
        .combat_report_for_user(&front.second.id, world.universe_id + 1, &report)
        .await
        .unwrap()
        .is_none());

    // Loot is shared, and nothing is made or lost but what the battle destroyed.
    assert!(front.check_shares(&report).await > 0);
    let after = front.all_holdings().await;
    assert_eq!(
        (after.metal, after.crystal, after.deuterium),
        (before.metal, before.crystal, before.deuterium)
    );
    assert_eq!(after.ships, before.ships - ships_lost(world).await);

    // The war counts the battle once, with the losses of both attackers.
    assert_eq!(front.count("war_battles").await, 1);
    assert_eq!(
        world
            .number("SELECT total_battles::BIGINT FROM alliance_wars")
            .await,
        1
    );
    let cost = |side: &str| {
        format!(
            "SELECT COALESCE(SUM(lost.value::BIGINT * CASE lost.key
                        WHEN 'cruiser' THEN 29000 WHEN 'large_cargo' THEN 12000 END), 0)::BIGINT
             FROM combat_report_participants AS part, jsonb_each_text(part.losses) AS lost
             WHERE part.side = '{side}'"
        )
    };
    assert_eq!(
        world
            .number("SELECT attacker_losses FROM war_battles")
            .await,
        world.number(&cost("attacker")).await
    );
    assert_eq!(
        world
            .number("SELECT defender_losses FROM war_battles")
            .await,
        world.number(&cost("defender")).await
    );

    // Open windows of those concerned, and of nobody else.
    let (events, _) = world.database.read_live_events(&cursor).await.unwrap();
    for player in [&world.attacker, &front.second] {
        assert!(hints(&events, player, "acs.changed") > 0);
    }
    for player in [
        &world.defender,
        &world.outsider,
        &front.friend,
        &front.reserve,
    ] {
        assert_eq!(hints(&events, player, "acs.changed"), 0);
    }
    for (player, _) in fighters {
        assert_eq!(hints(&events, player, "battle.fought"), 1);
    }
    assert_eq!(hints(&events, &front.reserve, "battle.fought"), 0);

    // Everyone comes home with ships and loot.
    front.phase_ends("returning").await;
    world.tick().await;
    for (player, id) in [(&world.attacker, &lead.id), (&front.second, &second.id)] {
        assert_eq!(front.fleet(player, id).await.status, "completed");
    }
    assert_eq!(front.all_holdings().await, after);
    assert_eq!(
        world
            .number(&format!(
                "SELECT COUNT(*) FROM acs_groups WHERE id = {group} AND status = 'completed'"
            ))
            .await,
        1
    );
}

/// ACH-001 and RNK-010: everyone who fought has the own part, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_joint_battle_counts_for_each_participant_once() {
    for attackers_win in [true, false] {
        let front = Front::create().await;
        let world = &front.world;
        // The ally takes part with two fleets.
        let guards: &[_] = &[("cruiser", if attackers_win { 5 } else { 50 })];
        let mut again = front.order(&front.friend, "again", "acs_defend", guards);
        again.hold_seconds = 7_200;
        world.launch(again).await.unwrap();
        front.arrive().await;
        world.tick().await;
        front.guard(guards, 7_200).await;
        world
            .client
            .batch_execute(
                "INSERT INTO player_scores (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
                 UPDATE player_scores SET total_score = 100000, military_score = 100000,
                        military_remainder = 0;",
            )
            .await
            .unwrap();
        let ships: &[_] = &[("cruiser", if attackers_win { 40 } else { 5 })];
        front.joint(ships).await;
        front.arrive().await;
        assert_eq!(world.tick().await.arrivals, 1);
        assert_eq!(front.count("combat_report_participants").await, 5);

        let lost_points = |player: &Player| {
            format!(
                "SELECT COALESCE(SUM(lost.value::BIGINT * 29), 0)::BIGINT
                 FROM combat_report_participants AS part, jsonb_each_text(part.losses) AS lost
                 WHERE part.user_id = {} AND lost.key = 'cruiser'",
                player.user_id
            )
        };
        for _ in 0..2 {
            let run = world.database.process_achievements().await.unwrap();
            assert_eq!(run.failed, 0);
        }
        for (player, attacks) in [
            (&world.attacker, Some(true)),
            (&front.second, Some(true)),
            (&world.defender, Some(false)),
            (&front.friend, Some(false)),
            (&front.reserve, None),
        ] {
            let won = attacks == Some(attackers_win);
            let id = player.user_id;
            let of = |stat: &str| {
                format!(
                    "SELECT COALESCE(SUM(value), 0)::BIGINT FROM player_statistics
                     WHERE user_id = {id} AND stat = '{stat}'"
                )
            };
            assert_eq!(world.number(&of("battles_won")).await, i64::from(won));
            assert_eq!(
                world.number(&of("defences_won")).await,
                i64::from(won && !attackers_win)
            );
            let paid = format!(
                "SELECT COUNT(*) FROM dark_matter_ledger
                 WHERE user_id = {id} AND reference = 'achievement:first_victory'"
            );
            assert_eq!(world.number(&paid).await, i64::from(won));
            let points = format!(
                "SELECT (100000 - military_score)::BIGINT FROM player_scores WHERE user_id = {id}"
            );
            assert_eq!(
                world.number(&points).await,
                world.number(&lost_points(player)).await
            );
        }
        let hurt = if attackers_win {
            &front.friend
        } else {
            &front.second
        };
        assert!(world.number(&lost_points(hurt)).await > 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scheduler_killed_in_a_joint_battle_leaves_nothing_behind() {
    let front = Front::create().await;
    let world = &front.world;
    front.guard(&[("cruiser", 5)], 7_200).await;
    let (_, lead, second) = front.joint(&[("cruiser", 60), ("large_cargo", 10)]).await;
    let before = front.all_holdings().await;
    front.arrive().await;
    // The last participant is stored after losses, loot, cargo and the report.
    world
        .client
        .batch_execute(
            "CREATE FUNCTION test_hang() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN PERFORM pg_sleep(60); RETURN NEW; END $$;
             CREATE TRIGGER test_hang BEFORE INSERT ON combat_report_participants
             FOR EACH ROW WHEN (NEW.side = 'defender' AND NEW.slot = 1)
             EXECUTE FUNCTION test_hang();",
        )
        .await
        .unwrap();
    let database = world.db.database();
    let worker = tokio::spawn(async move {
        database
            .process_due_fleet_missions("doomed-worker", 100, 30)
            .await
    });
    let backend = loop {
        let sleeping = world
            .client
            .query_opt(
                "SELECT pid FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event = 'PgSleep'",
                &[],
            )
            .await
            .unwrap();
        if let Some(row) = sleeping {
            break row.get::<_, i32>("pid");
        }
        assert!(!worker.is_finished(), "the battle did not hang");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    worker.abort();
    world
        .client
        .execute("SELECT pg_terminate_backend($1)", &[&backend])
        .await
        .unwrap();
    world
        .client
        .batch_execute(
            "UPDATE fleets SET resolution_expires_at = clock_timestamp() - INTERVAL '1 second'
             WHERE resolution_expires_at IS NOT NULL;
             DROP TRIGGER test_hang ON combat_report_participants;",
        )
        .await
        .unwrap();
    assert_eq!(front.all_holdings().await, before);
    for table in ["combat_reports", "combat_report_participants"] {
        assert_eq!(front.count(table).await, 0);
    }

    // The lost attempt is counted, and the next one fights the battle once.
    let mut arrivals = world.tick().await.arrivals;
    for _ in 0..3 {
        world
            .client
            .batch_execute(
                "UPDATE fleets SET retry_at = clock_timestamp() - INTERVAL '1 second'
                 WHERE retry_at IS NOT NULL",
            )
            .await
            .unwrap();
        let (one, two) = tokio::join!(world.tick(), world.tick());
        arrivals += one.arrivals + two.arrivals;
    }
    assert_eq!(arrivals, 1);
    let report = front.only_report().await;
    assert_eq!(front.count("combat_report_participants").await, 4);
    front.check_shares(&report).await;
    let after = front.all_holdings().await;
    assert_eq!(
        (after.metal, after.crystal, after.deuterium),
        (before.metal, before.crystal, before.deuterium)
    );
    for (player, id) in [(&world.attacker, &lead.id), (&front.second, &second.id)] {
        assert_eq!(front.fleet(player, id).await.status, "returning");
        assert_eq!(front.inbox(player).await.len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recall_leaves_the_group_running_under_the_next_leader() {
    let front = Front::create().await;
    let world = &front.world;
    let (group, lead, second) = front.joint(&[("cruiser", 40), ("large_cargo", 5)]).await;
    world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &lead.id)
        .await
        .unwrap();
    let view = world
        .database
        .acs_group_for_user(&front.second.id, world.universe_id, &group.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.role, "leader");
    assert_eq!(
        view.members
            .iter()
            .map(|member| (member.leads, member.taking_part))
            .collect::<Vec<_>>(),
        [(false, false), (true, true)]
    );
    // Only the new leader invites.
    assert!(matches!(
        front.invite(group, "Reserve").await,
        Err(FleetWriteError::Invalid(message)) if message.contains("only the leader")
    ));
    world
        .database
        .invite_to_acs_group(
            &front.second.id,
            world.universe_id,
            &group.to_string(),
            "Reserve",
        )
        .await
        .unwrap();

    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    let report = front.only_report().await;
    assert_eq!(front.count("combat_report_participants").await, 2);
    assert!(front.report(&world.attacker, &report).await.is_none());
    assert!(front.report(&front.second, &report).await.is_some());
    let home = front.fleet(&world.attacker, &lead.id).await;
    // It had hardly left, so it may be back already.
    assert!(["returning", "completed"].contains(&home.status.as_str()));
    assert_eq!(home.cargo_metal, 0);
    assert_eq!(world.holdings(&world.attacker).await.ships, 200);
    assert!(front.fleet(&front.second, &second.id).await.cargo_metal > 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn when_all_are_recalled_the_group_ends_without_a_battle() {
    let front = Front::create().await;
    let world = &front.world;
    let (group, lead, second) = front.joint(&[("cruiser", 1)]).await;
    front.invite(group, "Reserve").await.unwrap();
    for (player, id) in [(&world.attacker, &lead.id), (&front.second, &second.id)] {
        world
            .database
            .recall_fleet(&player.id, world.universe_id, id)
            .await
            .unwrap();
    }
    world.tick().await;
    assert_eq!(front.count("combat_reports").await, 0);
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM acs_groups WHERE status = 'cancelled'")
            .await,
        1
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM acs_invitations WHERE status = 'withdrawn'")
            .await,
        1
    );
    let late = front.joining(&front.reserve, "late", group, &[("cruiser", 1)]);
    refused(world.launch(late).await, "NotFound");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slower_fleet_delays_the_group_by_at_most_the_allowed_share() {
    let front = Front::create().await;
    let world = &front.world;
    let (group, lead) = front.open(&[("cruiser", 10)]).await;
    front.invite(group, "Wingman").await.unwrap();
    front.invite(group, "Reserve").await.unwrap();

    let mut slow = front.joining(&front.second, "slow", group, &[("cruiser", 10)]);
    slow.speed_percent = 50;
    let before = world.holdings(&front.second).await;
    refused(world.launch(slow.clone()).await, "too slow");
    assert_eq!(world.holdings(&front.second).await, before);

    slow.speed_percent = 80;
    slow.command_id = "slower".to_string();
    let joined = world.launch(slow).await.unwrap();
    assert!(joined.arrives_at_unix > lead.arrives_at_unix);
    let moved = front.fleet(&world.attacker, &lead.id).await;
    assert_eq!(moved.arrives_at_unix, joined.arrives_at_unix);
    assert_eq!(moved.phase_due_at_unix, joined.arrives_at_unix);

    // One that could be there earlier arrives with the others.
    let fast = front.joining(&front.reserve, "fast", group, &[("cruiser", 10)]);
    let preview = world.database.preview_fleet(fast.clone()).await.unwrap();
    assert!(preview.latest_departure_unix.is_some());
    let fast = world.launch(fast).await.unwrap();
    assert_eq!(fast.arrives_at_unix, joined.arrives_at_unix);
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    front.only_report().await;
    assert_eq!(front.count("combat_report_participants").await, 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_participant_must_pass_the_rules_of_an_attack() {
    let front = Front::create().await;
    let world = &front.world;
    let (group, _) = front.open(&[("cruiser", 10)]).await;
    let join = |command: &str| front.joining(&front.second, command, group, &[("cruiser", 1)]);

    // Without an invitation the group is not there.
    refused(world.launch(join("uninvited")).await, "NotFound");
    front.invite(group, "Wingman").await.unwrap();
    let set = |sql: String| async move { world.client.batch_execute(&sql).await.unwrap() };
    let second = front.second.user_id;

    set(format!(
        "UPDATE users SET email_verified = FALSE WHERE id = {second}"
    ))
    .await;
    refused(world.launch(join("unverified")).await, "EmailUnverified");
    set(format!(
        "UPDATE users SET email_verified = TRUE, vacation_mode = TRUE WHERE id = {second}"
    ))
    .await;
    assert!(world.launch(join("vacation")).await.is_err());
    set(format!(
        "UPDATE users SET vacation_mode = FALSE WHERE id = {second};
         UPDATE config_parameters SET current_value = 'true'
         WHERE parameter_key = 'combat.noob_protection_enabled';
         INSERT INTO player_scores (user_id, total_score) VALUES ({second}, 100000000)
         ON CONFLICT (user_id) DO UPDATE SET total_score = 100000000"
    ))
    .await;
    // The leader may attack this player, and the much stronger one may not.
    refused(world.launch(join("strong")).await, "rotect");
    world
        .setting("combat.noob_protection_enabled", "false")
        .await;
    // A pact between the target and the alliance of the invited one.
    set(format!(
        "INSERT INTO alliances (id, name, tag, founder_id) VALUES (3, 'Third', 'THRD', {second});
         UPDATE alliance_members SET alliance_id = 3 WHERE user_id = {second};
         UPDATE users SET alliance_id = 3 WHERE id = {second};
         INSERT INTO diplomatic_relations (alliance_id, target_alliance_id, status)
         VALUES ({RAIDERS}, 3, 'alliance'), ({SETTLERS}, 3, 'alliance')"
    ))
    .await;
    assert!(world.launch(join("pact")).await.is_err());
    // Without that pact the one with the leader's alliance is enough.
    set(format!(
        "DELETE FROM diplomatic_relations WHERE alliance_id = {SETTLERS}"
    ))
    .await;
    world.setting("fleet.acs_pacts_enabled", "false").await;
    refused(
        world.launch(join("disabled-pact")).await,
        "no longer allied",
    );
    world.setting("fleet.acs_pacts_enabled", "true").await;
    world.launch(join("fine")).await.unwrap();
    // One fleet per player.
    refused(world.launch(join("again")).await, "NotFound");
}

/// ACS-009: banned, in vacation or allied with the target since the launch. That
/// fleet flies home with everything, and the others fight.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_may_no_longer_fight_flies_home_and_the_others_go_on() {
    for case in ["ban", "vacation", "pact"] {
        let front = Front::create().await;
        let world = &front.world;
        // The leader is the one, so that the lead passes on.
        let (_, lead, second) = front.joint(&[("cruiser", 30)]).await;
        let raider = world.attacker.user_id;
        match case {
            "ban" => {
                world
                    .database
                    .ban_for_rule(&RuleBan {
                        user_id: raider,
                        rule_key: "test.rule",
                        rule_version: 1,
                        reason: "A test",
                        evidence: serde_json::json!({}),
                        ends_at_unix: None,
                    })
                    .await
                    .unwrap();
            }
            "vacation" => world
                .client
                .batch_execute(&format!(
                    "UPDATE users SET vacation_mode = TRUE WHERE id = {raider}"
                ))
                .await
                .unwrap(),
            _ => world
                .client
                .batch_execute(&format!(
                    "INSERT INTO alliances (id, name, tag, founder_id)
                     VALUES (3, 'Third', 'THRD', {raider});
                     UPDATE alliance_members SET alliance_id = 3 WHERE user_id = {raider};
                     UPDATE users SET alliance_id = 3 WHERE id = {raider};
                     INSERT INTO diplomatic_relations (alliance_id, target_alliance_id, status)
                     VALUES ({SETTLERS}, 3, 'alliance')"
                ))
                .await
                .unwrap(),
        }
        front.arrive().await;
        let tick = world.tick().await;
        assert_eq!(tick.failed, 0, "{case}: {tick:?}");
        let report = front.only_report().await;
        assert_eq!(
            front.count("combat_report_participants").await,
            2,
            "{case}: one attacker and the garrison"
        );
        assert!(front.report(&front.second, &report).await.is_some());
        let home = front.fleet(&world.attacker, &lead.id).await;
        assert_eq!(home.status, "returning", "{case}");
        assert_eq!((home.ships["cruiser"], home.cargo_metal), (30, 0));
        let fought = front.fleet(&front.second, &second.id).await;
        assert_eq!(fought.result["winner"], "attacker", "{case}");
    }
}

/// FLT-021: however an announced attack ends without a battle, its target hears
/// of it once, and is not told why. A joint attack is over with its last fleet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_target_is_told_once_that_an_attack_is_over() {
    for case in [
        "recalled",
        "failed",
        "gone",
        "sold",
        "moon",
        "one of two",
        "both recalled",
        "both allied",
        "battle",
    ] {
        let mut front = Front::create().await;
        let colony: i32 = front
            .world
            .client
            .query_one(
                "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
                 VALUES ($1, $2, 'Colony', 1, 2, 9) RETURNING id",
                &[&front.world.defender.user_id, &front.world.universe_id],
            )
            .await
            .unwrap()
            .get(0);
        if case == "gone" {
            front.world.defender.coordinates = (1, 2, 9);
        }
        let world = &front.world;
        let database = &world.database;
        let raider = &world.attacker;
        let recall = |player: &Player, fleet: &FleetMissionRow| {
            let (player, fleet) = (player.id.clone(), fleet.id.clone());
            async move {
                database
                    .recall_fleet(&player, world.universe_id, &fleet)
                    .await
                    .unwrap()
            }
        };
        let run = |sql: String| async move { world.client.batch_execute(&sql).await.unwrap() };
        let single = async || {
            world
                .launch(front.order(raider, "single", "attack", &[("cruiser", 3)]))
                .await
                .unwrap()
        };
        let mut kind = "planet";
        match case {
            "recalled" => {
                recall(raider, &single().await).await;
            }
            "failed" => {
                single().await;
                // Its battle cannot be stored, and this is the last attempt.
                run(
                    "CREATE FUNCTION test_sabotage() RETURNS trigger LANGUAGE plpgsql AS $$
                     BEGIN RAISE EXCEPTION 'sabotaged battle'; END $$;
                     CREATE TRIGGER test_sabotage BEFORE INSERT ON combat_reports
                     FOR EACH ROW EXECUTE FUNCTION test_sabotage();
                     UPDATE fleets SET failed_attempts = 4"
                        .to_string(),
                )
                .await;
            }
            "gone" => {
                single().await;
                database
                    .abandon_colony(&world.defender.id, &colony.to_string())
                    .await
                    .unwrap();
            }
            "sold" => {
                single().await;
                run(format!(
                    "UPDATE planets SET user_id = {} WHERE id = {}",
                    world.outsider.user_id, world.defender.planet_id
                ))
                .await;
            }
            "moon" => {
                kind = "moon";
                world.moon_for(&world.defender, 5_000).await;
                world.stock(raider.planet_id, "deathstar = 1").await;
                world
                    .launch(world.mission("raze", "destroy", "moon", &[("deathstar", 1)]))
                    .await
                    .unwrap();
                run("UPDATE moons SET destroyed_at = clock_timestamp()".to_string()).await;
            }
            "battle" => {
                single().await;
            }
            _ => {
                let (_, lead, second) = front.joint(&[("cruiser", 3)]).await;
                if case == "both allied" {
                    run(format!(
                        "INSERT INTO diplomatic_relations (alliance_id, target_alliance_id, status)
                         VALUES ({RAIDERS}, {SETTLERS}, 'alliance')"
                    ))
                    .await;
                } else {
                    recall(raider, &lead).await;
                }
                if case == "both recalled" {
                    recall(&front.second, &second).await;
                }
            }
        }
        front.arrive().await;
        world.tick().await;
        world.tick().await;
        let over = world
            .notices(&world.defender)
            .await
            .into_iter()
            .map(|(_, facts)| facts)
            .filter(|facts| facts["event"] == "attack_turned_back")
            .collect::<Vec<_>>();
        let expected = usize::from(!["battle", "one of two"].contains(&case));
        assert_eq!(over.len(), expected, "{case}: {over:?}");
        for facts in over {
            assert_eq!(facts["target"]["kind"], kind, "{case}");
            assert_eq!(
                facts["target"]["position"], world.defender.coordinates.2,
                "{case}"
            );
            // Nothing else: a ban or a pact is not the target's to know.
            let names = facts.as_object().unwrap().keys().collect::<Vec<_>>();
            assert_eq!(names, ["event", "origin", "target"], "{case}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_planet_given_up_sends_attackers_and_guests_home_with_everything() {
    let mut front = Front::create().await;
    let (galaxy, system) = (1, 2);
    let settler = front.world.defender.user_id;
    let colony: i32 = front
        .world
        .client
        .query_one(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ($1, $2, 'Colony', $3, $4, 9) RETURNING id",
            &[&settler, &front.world.universe_id, &galaxy, &system],
        )
        .await
        .unwrap()
        .get(0);
    front.world.defender.coordinates = (galaxy, system, 9);
    let guard = front.guard(&[("cruiser", 5)], 7_200).await;
    let (_, lead, second) = front.joint(&[("cruiser", 10)]).await;
    let world = &front.world;
    let before = front.all_holdings().await;
    world
        .database
        .abandon_colony(&world.defender.id, &colony.to_string())
        .await
        .unwrap();
    // The guest leaves at once, not when its stay would have ended.
    tokio::time::sleep(Duration::from_millis(600)).await;
    world.tick().await;
    let guest = front.fleet(&front.friend, &guard.id).await;
    assert_eq!(
        (guest.status.as_str(), guest.ships["cruiser"]),
        ("returning", 5)
    );
    front.arrive().await;
    let tick = world.tick().await;
    assert_eq!(tick.failed, 0, "{tick:?}");
    for (player, id) in [(&world.attacker, &lead.id), (&front.second, &second.id)] {
        let fleet = front.fleet(player, id).await;
        assert_eq!(
            (fleet.status.as_str(), fleet.ships["cruiser"]),
            ("returning", 10)
        );
    }
    assert_eq!(front.count("combat_reports").await, 0);
    front.phase_ends("returning").await;
    world.tick().await;
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM fleets WHERE status <> 'completed'")
            .await,
        0
    );
    assert_eq!(front.all_holdings().await.ships, before.ships);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_invitation_is_refused_with_one_answer_for_every_reason() {
    let front = Front::create().await;
    let world = &front.world;
    let (group, lead) = front.open(&[("cruiser", 1)]).await;
    // Opening again gives the same group.
    assert_eq!(
        world
            .database
            .open_acs_group(&world.attacker.id, world.universe_id, &lead.id)
            .await,
        Ok(group)
    );
    // Someone else's fleet is not there.
    assert_eq!(
        world
            .database
            .open_acs_group(&front.second.id, world.universe_id, &lead.id)
            .await,
        Err(FleetWriteError::NotFound)
    );
    world
        .database
        .block_player(
            front.second.user_id,
            BlockTarget::Id(world.attacker.user_id),
            BlockScope::All,
            None,
        )
        .await
        .unwrap();
    let mut answers = Vec::new();
    // Blocked, not allied, the target, unknown, and the leader.
    for name in ["Wingman", "Bystander", "Settler", "Nobody", "Raider"] {
        answers.push(front.invite(group, name).await.unwrap_err());
    }
    answers.dedup();
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(front.count("acs_invitations").await, 0);

    // Nobody but members and invited players sees the group.
    for (player, sees) in [(&front.reserve, false), (&world.attacker, true)] {
        let groups = world
            .database
            .acs_groups_for_user(&player.id, world.universe_id)
            .await
            .unwrap();
        assert_eq!(groups.len(), usize::from(sees));
    }
    front.invite(group, "Reserve").await.unwrap();
    front.invite(group, "Reserve").await.unwrap();
    assert_eq!(front.count("acs_invitations").await, 1);
    let told = world.notices(&front.reserve).await;
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].0, "joint_attack_invitation");
    let seen = world
        .database
        .acs_group_for_user(&front.reserve.id, world.universe_id, &group.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seen.role, "invited");
    assert!(seen.invitations.is_empty() && seen.members[0].own_fleet_id.is_none());

    // ACS-012: leaving the alliance takes the open invitation back.
    world
        .client
        .execute(
            "DELETE FROM alliance_members WHERE user_id = $1",
            &[&front.reserve.user_id],
        )
        .await
        .unwrap();
    let late = front.joining(&front.reserve, "late", group, &[("cruiser", 1)]);
    refused(world.launch(late).await, "NotFound");

    // ACS-010, and a joint attack is not launched without a group.
    let alone = front.order(&front.second, "alone", "acs_attack", &[("cruiser", 1)]);
    refused(world.launch(alone).await, "already on its way");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acs_policy_controls_new_orders_but_does_not_cancel_flights() {
    let front = Front::create().await;
    let world = &front.world;
    let ships = &[("cruiser", 10)];
    world.setting("fleet.acs_enabled", "false").await;
    let lead = world
        .launch(front.order(&world.attacker, "lead", "attack", ships))
        .await
        .unwrap();
    let open = || {
        world
            .database
            .open_acs_group(&world.attacker.id, world.universe_id, &lead.id)
    };
    assert!(
        matches!(open().await, Err(FleetWriteError::Invalid(reason)) if reason.contains("disabled"))
    );
    assert_eq!(front.count("acs_groups").await, 0);
    world.client.execute(
        r#"UPDATE universes SET game_settings = game_settings || '{"fleet.acs_enabled":true}'::jsonb WHERE id = $1"#,
        &[&world.universe_id]
    ).await.unwrap();
    let group = open().await.unwrap();
    front.invite(group, "Wingman").await.unwrap();
    world.setting("fleet.acs_attack_enabled", "false").await;
    for who in ["Reserve", "Unknown"] {
        assert!(
            matches!(front.invite(group, who).await, Err(FleetWriteError::Invalid(reason)) if reason.contains("disabled"))
        );
    }
    let join = front.joining(&front.second, "join", group, ships);
    assert!(
        matches!(world.database.preview_fleet(join.clone()).await, Err(FleetWriteError::Invalid(reason)) if reason.contains("disabled"))
    );
    refused(world.launch(join.clone()).await, "disabled");
    world.setting("fleet.acs_attack_enabled", "true").await;
    let launched = world.launch(join.clone()).await.unwrap();
    world.client.execute("UPDATE universes SET game_settings = game_settings - 'fleet.acs_enabled' WHERE id = $1", &[&world.universe_id]).await.unwrap();
    assert_eq!(world.launch(join).await.unwrap().id, launched.id);
    assert_eq!(open().await, Ok(group));
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    front.only_report().await;
    assert_eq!(front.count("combat_report_participants").await, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acs_policy_caps_holds_and_checks_allies_again_on_arrival() {
    let front = Front::create().await;
    let world = &front.world;
    let mut order = front.order(&front.friend, "hold", "acs_defend", &[("cruiser", 1)]);
    order.hold_seconds = 3600;
    world.setting("fleet.acs_defend_enabled", "false").await;
    refused(world.launch(order.clone()).await, "disabled");
    world.setting("fleet.acs_defend_enabled", "true").await;
    world.setting("fleet.acs_max_hold_seconds", "1800").await;
    world.setting("fleet.acs_max_holding_fleets", "1").await;
    refused(world.launch(order.clone()).await, "defence limit");
    order.hold_seconds = 1800;
    let guard = world.launch(order.clone()).await.unwrap();
    order.command_id = "another".into();
    refused(world.launch(order).await, "already hold");
    world
        .client
        .execute(
            "UPDATE users SET alliance_id = NULL WHERE id = $1",
            &[&front.friend.user_id],
        )
        .await
        .unwrap();
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    let home = front.fleet(&front.friend, &guard.id).await;
    assert_eq!(home.status, "returning");
    assert_eq!(home.ships["cruiser"], 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invitation_limit_applies_to_distinct_invitees_and_allows_retries() {
    let front = Front::create().await;
    front.world.setting("fleet.acs_max_invitations", "1").await;
    let (group, _) = front.open(&[("cruiser", 1)]).await;
    front.invite(group, "Wingman").await.unwrap();
    front.invite(group, "Wingman").await.unwrap();
    assert!(matches!(
        front.invite(group, "Reserve").await,
        Err(FleetWriteError::Invalid(reason)) if reason.contains("all its invitations")
    ));
    front.world.setting("fleet.acs_max_invitations", "2").await;
    front.invite(group, "Reserve").await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_group_is_full_at_its_limit() {
    let front = Front::create().await;
    let world = &front.world;
    world.setting("fleet.acs_max_participants", "2").await;
    let (group, _, _) = front.joint(&[("cruiser", 1)]).await;
    front.invite(group, "Reserve").await.unwrap();
    let third = front.joining(&front.reserve, "third", group, &[("cruiser", 1)]);
    refused(world.launch(third).await, "full");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_depot_pays_for_a_longer_stay_once_and_within_its_limit() {
    let front = Front::create().await;
    let world = &front.world;
    let (host, planet) = (&world.defender, world.defender.planet_id);
    let guard = front.guard(&[("cruiser", 100)], 3_600).await;
    let supply = |command: &str, seconds: i64| DepotSupplyInput {
        user_id: host.id.clone(),
        universe_id: world.universe_id,
        command_id: command.to_string(),
        planet_id: planet.to_string(),
        fleet_id: guard.id.clone(),
        hold_seconds: seconds,
    };
    let refusal = |input: DepotSupplyInput| async move {
        match world.database.supply_holding_fleet(&input).await {
            Err(FleetWriteError::Invalid(message)) => message,
            other => panic!("{other:?}"),
        }
    };
    assert!(refusal(supply("none", 3_600))
        .await
        .contains("no alliance depot"));
    world.stock(planet, "alliance_depot = 1").await;

    let depot = world
        .database
        .alliance_depot(&host.id, world.universe_id, &planet.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((depot.level, depot.available), (1, 10_000));
    assert_eq!(depot.guests.len(), 1);
    // 100 cruisers burn 300 each on a flight, and a tenth of that an hour.
    assert_eq!(depot.guests[0].deuterium_per_hour, 3_000);
    // Nobody else sees the depot or gives from it, the guest included.
    for player in [&front.friend, &world.outsider] {
        assert_eq!(
            world
                .database
                .alliance_depot(&player.id, world.universe_id, &planet.to_string())
                .await
                .unwrap(),
            None
        );
        let stolen = DepotSupplyInput {
            user_id: player.id.clone(),
            ..supply("stolen", 3_600)
        };
        assert_eq!(
            world.database.supply_holding_fleet(&stolen).await,
            Err(FleetWriteError::NotFound)
        );
    }

    let stock = format!("SELECT deuterium::BIGINT FROM planets WHERE id = {planet}");
    let before = world.number(&stock).await;
    let order = supply("first", 7_200);
    world.setting("fleet.acs_max_hold_seconds", "7200").await;
    assert!(refusal(supply("capped", 7200))
        .await
        .contains("defence limit"));
    let reduced = world
        .database
        .alliance_depot(&host.id, world.universe_id, &planet.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reduced.guests[0].longest_extension_seconds, 3600);
    world.setting("fleet.acs_max_hold_seconds", "172800").await;
    world.setting("fleet.depot_deuterium_per_hour", "0").await;
    assert!(refusal(supply("off", 60)).await.contains("disabled"));
    world
        .setting("fleet.depot_deuterium_per_hour", "10000")
        .await;
    assert_eq!(world.number(&stock).await, before);
    let (one, two) = tokio::join!(
        world.database.supply_holding_fleet(&order),
        world.database.supply_holding_fleet(&order)
    );
    let (one, two) = (one.unwrap(), two.unwrap());
    assert_eq!((one.deuterium, two.deuterium), (6_000, 6_000));
    assert_ne!(one.idempotent_replay, two.idempotent_replay);
    assert_eq!(world.number(&stock).await, before - 6_000);
    let extended = front.fleet(&front.friend, &guard.id).await;
    assert_eq!(extended.phase_due_at_unix, guard.phase_due_at_unix + 7_200);
    assert_eq!(extended.returns_at_unix, guard.returns_at_unix + 7_200);
    assert_eq!(
        world
            .database
            .supply_holding_fleet(&supply("first", 60))
            .await,
        Err(FleetWriteError::IdempotencyConflict)
    );

    // 4,000 are left for this hour.
    assert!(refusal(supply("much", 7_200)).await.contains("4000"));
    world.stock(planet, "alliance_depot = 50").await;
    assert!(refusal(supply("long", 172_000)).await.contains("48 hours"));
    world.stock(planet, "deuterium = 0").await;
    assert_eq!(
        world
            .database
            .supply_holding_fleet(&supply("poor", 3_600))
            .await,
        Err(FleetWriteError::InsufficientResources)
    );
    assert_eq!(front.count("alliance_depot_supplies").await, 1);

    // FLT-016: the owner may recall it while it holds.
    world
        .database
        .recall_fleet(&front.friend.id, world.universe_id, &guard.id)
        .await
        .unwrap();
    assert_eq!(
        front.fleet(&front.friend, &guard.id).await.status,
        "returning"
    );
    assert!(refusal(supply("gone", 3_600))
        .await
        .contains("does not hold"));
}

/// A merge waits for groups that are under way, and carries those that ended
/// with the reports of all who fought.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_carries_finished_groups_and_shared_reports() {
    let front = Front::create().await;
    let world = &front.world;
    let actor = UniverseActor {
        user_id: world.attacker.user_id,
        universe_id: Some(world.universe_id),
    };
    let target = world
        .database
        .create_universe(
            platform_db::UniverseCreateInput {
                name: "Target".to_string(),
                speed: 1,
                registration_open: true,
                seed: Some(7),
            },
            actor,
        )
        .await
        .unwrap()
        .id;
    let set = |id: i64, next: game_universe::UniverseState| async move {
        let notice = game_universe::LocalizedText::new();
        world
            .database
            .change_universe(id, UniverseChange::State { next, notice }, actor)
            .await
            .unwrap();
    };
    front.joint(&[("cruiser", 40), ("large_cargo", 5)]).await;
    set(target, game_universe::UniverseState::Online).await;
    for id in [world.universe_id, target] {
        set(id, game_universe::UniverseState::Maintenance).await;
    }
    let plan = world
        .database
        .plan_universe_merge(world.universe_id, target)
        .await
        .unwrap();
    assert!(
        format!("{plan:?}").contains("joint_attacks_open"),
        "{plan:?}"
    );
    set(world.universe_id, game_universe::UniverseState::Online).await;
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    front.phase_ends("returning").await;
    world.tick().await;
    set(world.universe_id, game_universe::UniverseState::Maintenance).await;

    let report = front.only_report().await;
    let plan = world
        .database
        .plan_universe_merge(world.universe_id, target)
        .await
        .unwrap();
    world
        .database
        .start_universe_merge(world.universe_id, target, &plan.digest, actor)
        .await
        .unwrap();
    for step in 0.. {
        assert!(step < 200, "the merge does not end");
        world.database.advance_universe_merge().await.unwrap();
        let progress = world
            .database
            .universe_merge_progress(world.universe_id)
            .await
            .unwrap()
            .unwrap();
        if progress.phase == platform_db::UniverseMergePhase::Done {
            break;
        }
    }
    for table in ["acs_groups", "acs_group_members", "combat_reports"] {
        assert_eq!(
            world
                .number(&format!(
                    "SELECT COUNT(*) FROM {table} WHERE universe_id <> {target}"
                ))
                .await,
            0,
            "{table}"
        );
    }
    assert_eq!(front.count("combat_report_participants").await, 3);
    let read = world
        .database
        .combat_report_for_user(&front.second.id, target, &report)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.participants.len(), 3);
}

/// A report stays while someone who fought is not erased, without the name and
/// number of those who are, and goes with the last.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_report_goes_with_its_last_participant() {
    let front = Front::create().await;
    let world = &front.world;
    front.guard(&[("cruiser", 5)], 7_200).await;
    front.joint(&[("cruiser", 60), ("large_cargo", 10)]).await;
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    let report = front.only_report().await;

    // Each gets the own part and no other player's.
    let export = world
        .database
        .privacy_export_snapshot(world.universe_id, front.second.user_id)
        .await
        .unwrap();
    let parts = export["battleParticipations"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["forces"]["cruiser"], 60);
    assert!(parts[0]["loot_metal"].as_i64().unwrap() > 0);
    assert_eq!(export["jointAttackInvitations"][0]["direction"], "received");
    let text = export.to_string();
    for other in ["Raider", "Settler", "Guardian"] {
        assert!(!text.contains(other), "the export names {other}");
    }

    front.phase_ends("returning").await;
    front.phase_ends("holding").await;
    for _ in 0..3 {
        world.tick().await;
        front.phase_ends("returning").await;
    }
    world
        .client
        .batch_execute(
            "UPDATE users SET alliance_id = NULL;
             DELETE FROM alliances;",
        )
        .await
        .unwrap();
    let staff = [&world.outsider, &front.reserve];
    for admin in staff {
        world.db.grant_staff_role(admin.user_id, "superadmin").await;
    }
    let key = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
    let order = [
        &world.attacker,
        &world.defender,
        &front.friend,
        &front.second,
    ];
    for (turn, player) in order.into_iter().enumerate() {
        let request = world
            .database
            .create_privacy_request(PrivacyRequestCreateInput {
                universe_id: world.universe_id,
                user_id: player.user_id,
                request_type: PrivacyRequestType::Erasure,
                idempotency_key: format!("shared-report-{turn}"),
                request_source: "integration_test".to_string(),
                requester_ip_digest: Some([3; 32]),
                encrypted_payload: None,
                erasure_cooling_off_seconds: Some(0),
            })
            .await
            .unwrap();
        for admin in staff {
            world
                .database
                .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                    universe_id: world.universe_id,
                    request_id: request.id,
                    admin_user_id: admin.user_id,
                    decision: PrivacyAdminDecision::Approve,
                    reason_code: "shared_report_test".to_string(),
                })
                .await
                .unwrap();
        }
        let job = world
            .database
            .claim_privacy_jobs("report-worker", Some(world.universe_id), 1, 60)
            .await
            .unwrap()[0]
            .id;
        world
            .database
            .complete_privacy_erasure_job(job, "report-worker", &key)
            .await
            .unwrap();
        let left = front.count("combat_reports").await;
        assert_eq!(left, i64::from(turn < 3), "after {turn}");
        if turn < 3 {
            let read = front.report(&front.second, &report).await.unwrap();
            let known = read
                .participants
                .iter()
                .filter(|part| part.user_id.is_some())
                .count();
            assert_eq!(known, 3 - turn);
            assert_eq!(read.participants.len(), 4);
            assert_eq!(read.attacker.user_id, None);
            assert_eq!(read.attacker.username, None);
            assert!(read
                .participants
                .iter()
                .all(|part| part.user_id.is_some() == part.username.is_some()));
        }
    }
    assert_eq!(front.count("combat_report_participants").await, 0);
    assert_eq!(front.count("acs_invitations").await, 0);
}

/// One fleet alone against a planet alone is stored with the same numbers in the
/// report and in the rows of its two participants.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_single_fight_has_two_participants_with_the_numbers_of_the_report() {
    let front = Front::create().await;
    let world = &front.world;
    world
        .stock(
            world.defender.planet_id,
            "cruiser = 7, rocket_launcher = 30",
        )
        .await;
    world
        .launch(front.order(&world.attacker, "raid", "attack", &[("cruiser", 50)]))
        .await
        .unwrap();
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    front.only_report().await;
    let same: bool = world
        .client
        .query_one(
            "SELECT COUNT(*) = 2 AND bool_and(CASE part.side
                 WHEN 'attacker' THEN part.user_id = report.attacker_id
                      AND part.forces = report.attacker_forces
                      AND part.losses = report.attacker_losses
                      AND part.fleet_id = report.fleet_id
                      AND part.loot_metal = report.loot_metal
                 ELSE part.user_id = report.defender_id
                      AND part.forces = report.defender_forces
                      AND part.losses = report.defender_losses
                      AND part.rebuilt = report.defense_rebuilt
                      AND part.fleet_id IS NULL END)
             FROM combat_report_participants AS part
             JOIN combat_reports AS report ON report.id = part.report_id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(same);
    for player in [&world.attacker, &world.defender] {
        assert_eq!(front.inbox(player).await.len(), 1);
        let reports = world
            .notices(player)
            .await
            .into_iter()
            .filter(|(kind, _)| kind == "combat_report")
            .count();
        assert_eq!(reports, 1);
    }
}

/// Joining, recalling, inviting and two schedulers at the same moment, again and
/// again: no deadlock, no fleet fights twice, and nothing is made or lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn joins_recalls_and_schedulers_at_once_neither_block_nor_double() {
    let front = Front::create().await;
    let world = &front.world;
    let before = front.all_holdings().await;
    let mut fuel = 0;
    for round in 0..12 {
        let mut order = front.order(
            &world.attacker,
            &format!("lead-{round}"),
            "attack",
            &[("cruiser", 2)],
        );
        order.cargo_metal = 10;
        let lead = world.launch(order).await.unwrap();
        fuel += lead.fuel_consumed;
        let group = world
            .database
            .open_acs_group(&world.attacker.id, world.universe_id, &lead.id)
            .await
            .unwrap();
        front.invite(group, "Wingman").await.unwrap();
        front.arrive().await;
        let mut join = front.joining(
            &front.second,
            &format!("join-{round}"),
            group,
            &[("cruiser", 2)],
        );
        join.cargo_crystal = 10;
        let (joined, recalled, invited, one, two) = tokio::join!(
            world.launch(join),
            async {
                if round % 2 == 0 {
                    world
                        .database
                        .recall_fleet(&world.attacker.id, world.universe_id, &lead.id)
                        .await
                        .map(|_| ())
                } else {
                    Ok(())
                }
            },
            front.invite(group, "Reserve"),
            world.tick(),
            world.tick(),
        );
        assert_eq!(one.failed + two.failed, 0, "{one:?} {two:?}");
        for refusal in [
            joined.as_ref().err().cloned(),
            recalled.err().map(|error| format!("{error:?}")),
            invited.err().map(|error| format!("{error:?}")),
        ]
        .into_iter()
        .flatten()
        {
            assert!(
                !refusal.contains("Database") && !refusal.contains("Retryable"),
                "round {round}: {refusal}"
            );
        }
        fuel += joined.map_or(0, |fleet| fleet.fuel_consumed);
        front.arrive().await;
        let last = world.tick().await;
        assert_eq!(last.failed, 0, "{last:?}");
        front.phase_ends("returning").await;
        assert_eq!(world.tick().await.failed, 0);
    }
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM fleets WHERE status <> 'completed'")
            .await,
        0
    );
    // No fleet is in two battles, and no group fought twice.
    assert_eq!(
        world
            .number(
                "SELECT COUNT(*) FROM (
                     SELECT fleet_id FROM combat_report_participants
                     WHERE fleet_id IS NOT NULL GROUP BY fleet_id HAVING COUNT(*) > 1
                     UNION ALL
                     SELECT fleet.acs_group_id FROM combat_report_participants AS part
                     JOIN fleets AS fleet ON fleet.id = part.fleet_id
                     GROUP BY fleet.acs_group_id HAVING COUNT(DISTINCT part.report_id) > 1
                 ) AS twice"
            )
            .await,
        0
    );
    let after = front.all_holdings().await;
    assert_eq!(
        after,
        Holdings {
            deuterium: before.deuterium - fuel,
            ..before
        }
    );
}

/// ACS-010.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moon_destruction_never_becomes_a_joint_attack() {
    let front = Front::create().await;
    let world = &front.world;
    world.moon_for(&world.defender, 5_000).await;
    world.stock(world.attacker.planet_id, "deathstar = 2").await;
    let mut order = world.mission("raze", "destroy", "moon", &[("deathstar", 1)]);
    order.speed_percent = 100;
    let fleet = world.launch(order).await.unwrap();
    assert!(matches!(
        world
            .database
            .open_acs_group(&world.attacker.id, world.universe_id, &fleet.id)
            .await,
        Err(FleetWriteError::Invalid(message)) if message.contains("only an attack")
    ));
    assert_eq!(front.count("acs_groups").await, 0);
}

/// FLT-021: the target and an ally who holds there see an attack from launch to
/// recall or arrival, a joint one once, and nobody else sees or hears of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_attack_is_seen_coming_by_the_target_and_its_guests_only() {
    let front = Front::create().await;
    let world = &front.world;
    front.guard(&[("cruiser", 1)], 7_200).await;
    let seen = |player: &Player| {
        let (id, database, universe) = (player.id.clone(), &world.database, world.universe_id);
        async move {
            database
                .incoming_attacks_for_user(&id, universe)
                .await
                .unwrap()
        }
    };
    let mut cursor = world.database.live_cursor().await.unwrap();
    // How often each player was told since the last look.
    // A notice of an attack counts: the target needs no second hint for that.
    let mut told = async || {
        let (events, next) = world.database.read_live_events(&cursor).await.unwrap();
        cursor = next;
        front.everyone().map(|player| {
            hints(&events, player, "incoming.changed") > 0
                || (player.user_id == world.defender.user_id
                    && hints(&events, player, "notification.created") > 0)
        })
    };
    // In the order of `everyone`: target and guest.
    let (nobody, watchers) = ([false; 6], [false, true, false, false, true, false]);

    // A spy is not announced (ESP-005), nor is a peaceful fleet.
    for player in [&world.attacker, &front.second] {
        world.stock(player.planet_id, "espionage_probe = 5").await;
    }
    let spy = world
        .launch(front.order(
            &world.attacker,
            "spy",
            "espionage",
            &[("espionage_probe", 1)],
        ))
        .await
        .unwrap();
    world
        .launch(front.order(&world.outsider, "gift", "transport", &[("small_cargo", 1)]))
        .await
        .ok();
    assert_eq!(told().await, nobody);
    assert_eq!(seen(&world.defender).await, []);
    // Nor may its recall give it away.
    world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &spy.id)
        .await
        .unwrap();
    assert_eq!(told().await, nobody);

    let (_, lead, second) = front.joint(&[("cruiser", 3)]).await;
    assert_eq!(told().await, watchers);
    for (player, own) in [(&world.defender, true), (&front.friend, false)] {
        let attacks = seen(player).await;
        assert_eq!(attacks.len(), 1, "one joint attack: {attacks:?}");
        assert_eq!(attacks[0].own_target, own);
        assert_eq!(attacks[0].arrives_at_unix, second.arrives_at_unix);
        assert_eq!(
            attacks[0]
                .fleets
                .iter()
                .map(|(id, origin)| (id.to_string(), origin.position))
                .collect::<Vec<_>>(),
            [
                (lead.id.clone(), world.attacker.coordinates.2),
                (second.id.clone(), front.second.coordinates.2)
            ]
        );
    }
    for player in [
        &world.attacker,
        &front.second,
        &front.reserve,
        &world.outsider,
    ] {
        assert_eq!(seen(player).await, []);
    }
    // The same number in another universe.
    assert_eq!(
        world
            .database
            .incoming_attacks_for_user(&world.defender.id, world.universe_id + 1)
            .await
            .unwrap(),
        []
    );

    // A recall takes the fleet off the list at once, and the last one the attack.
    for (player, fleet, left) in [
        (&world.attacker, &lead, 1_usize),
        (&front.second, &second, 0),
    ] {
        let before = world.database.live_cursor().await.unwrap();
        world
            .database
            .recall_fleet(&player.id, world.universe_id, &fleet.id)
            .await
            .unwrap();
        let (events, _) = world.database.read_live_events(&before).await.unwrap();
        for watcher in [&world.defender, &front.friend] {
            assert_eq!(hints(&events, watcher, "incoming.changed"), 1);
        }
        assert_eq!(told().await, watchers);
        let fleets = |attacks: Vec<platform_db::IncomingAttack>| {
            attacks
                .iter()
                .map(|attack| attack.fleets.len())
                .sum::<usize>()
        };
        assert_eq!(fleets(seen(&world.defender).await), left);
        assert_eq!(fleets(seen(&front.friend).await), left);
    }

    // A fleet against the moon concerns its owner, and not a guest at the planet.
    // That it is there to destroy the moon is not shown.
    world.moon_for(&world.defender, 5_000).await;
    world.stock(world.attacker.planet_id, "deathstar = 1").await;
    world
        .launch(world.mission("raze", "destroy", "moon", &[("deathstar", 1)]))
        .await
        .unwrap();
    assert_eq!(told().await, [false, true, false, false, false, false]);
    assert_eq!(seen(&front.friend).await, []);
    let attacks = seen(&world.defender).await;
    assert_eq!(attacks.len(), 1);
    assert_eq!(attacks[0].target.kind, "moon");

    // Without the notice, which a player can switch off, the hint comes instead.
    world
        .client
        .batch_execute(
            "CREATE FUNCTION test_off() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN NEW.is_archived := TRUE; RETURN NEW; END $$;
             CREATE TRIGGER test_off BEFORE INSERT ON notifications
             FOR EACH ROW EXECUTE FUNCTION test_off();",
        )
        .await
        .unwrap();
    let before = world.database.live_cursor().await.unwrap();
    world
        .launch(front.order(&world.attacker, "quiet", "attack", &[("cruiser", 1)]))
        .await
        .unwrap();
    let (events, _) = world.database.read_live_events(&before).await.unwrap();
    assert_eq!(hints(&events, &world.defender, "notification.created"), 0);
    assert_eq!(hints(&events, &world.defender, "incoming.changed"), 1);

    // After the arrival nothing is coming any more.
    front.arrive().await;
    assert_eq!(world.tick().await.failed, 0);
    assert!(told().await[1]);
    assert_eq!(seen(&world.defender).await, []);
}

/// The host learns that an ally holds at the planet; nobody else does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_host_is_told_of_ships_that_come_to_hold() {
    let front = Front::create().await;
    let world = &front.world;
    let before = world.database.live_cursor().await.unwrap();
    let fleet = front.guard(&[("cruiser", 1)], 3_600).await;
    let (events, after) = world.database.read_live_events(&before).await.unwrap();
    assert_eq!(hints(&events, &world.defender, "notification.created"), 1);
    assert_eq!(hints(&events, &world.defender, "depot.changed"), 1);
    for other in [&front.friend, &world.attacker, &front.second] {
        assert_eq!(hints(&events, other, "depot.changed"), 0);
    }
    let notices = world
        .client
        .query(
            "SELECT user_id, reference_id, metadata FROM notifications
             WHERE metadata ->> 'event' = 'ally_holding'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].get::<_, i32>("user_id"), world.defender.user_id);
    assert_eq!(
        notices[0].get::<_, i32>("reference_id").to_string(),
        fleet.id
    );
    let facts: serde_json::Value = notices[0].get("metadata");
    assert_eq!(
        facts["planetId"],
        serde_json::json!(world.defender.planet_id)
    );
    assert!(facts["holdsUntil"].as_i64().unwrap() > 0);

    // The end of the stay empties the page of the depot again.
    front.phase_ends("holding").await;
    assert_eq!(world.tick().await.failed, 0);
    let (events, _) = world.database.read_live_events(&after).await.unwrap();
    assert_eq!(hints(&events, &world.defender, "depot.changed"), 1);
}

async fn buy(world: &World, player: &Player, code: &str) {
    world
        .client
        .execute(
            "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
             VALUES ($1, $2, 10000, 0, 'test')",
            &[&world.universe_id, &player.user_id],
        )
        .await
        .unwrap();
    let price = world
        .client
        .query_one("SELECT price FROM premium_items WHERE code = $1", &[&code])
        .await
        .unwrap()
        .get(0);
    world
        .database
        .buy_premium_item(
            player.user_id,
            &PremiumPurchaseInput {
                command_id: format!("buy-{code}"),
                item_code: code.to_string(),
                price,
                planet_id: None,
                gift_to: None,
            },
        )
        .await
        .unwrap();
}

/// PRM-004 in a joint battle: an officer helps the ships of the player who hired
/// it and nobody else's, and the protection of the target counts once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn premium_effects_count_for_their_owner_only_and_once() {
    let front = Front::create().await;
    let world = &front.world;
    // With six rounds one battle in thirteen ends before it is decided. Of 10,000
    // seeds, the attackers win all in eight.
    world
        .client
        .execute(
            "UPDATE config_parameters SET current_value = '8'
             WHERE parameter_key = 'combat.max_battle_rounds'",
            &[],
        )
        .await
        .unwrap();
    let planet = world.defender.planet_id;
    front.guard(&[("cruiser", 40)], 7_200).await;
    world
        .stock(
            planet,
            "heavy_laser = 530, metal = 300000, crystal = 0, deuterium = 0",
        )
        .await;
    // The attackers win whatever the seed, and the leader always loses enough
    // for the admiral to save some.
    for player in [&world.attacker, &front.second] {
        world.stock(player.planet_id, "cruiser = 200").await;
    }
    buy(world, &world.attacker, "officer-admiral").await;
    for code in ["officer-engineer", "booster-protection"] {
        buy(world, &world.defender, code).await;
    }
    for code in ["officer-admiral", "booster-protection"] {
        buy(world, &front.friend, code).await;
    }
    front.joint(&[("cruiser", 200), ("large_cargo", 50)]).await;
    let before = front.all_holdings().await;
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    let report = front.only_report().await;
    let row = world
        .client
        .query_one(
            "SELECT battle_input, battle_seed, loot_metal::BIGINT AS loot, winner,
                    (SELECT jsonb_agg(losses ORDER BY side, slot)
                     FROM combat_report_participants WHERE report_id = report.id) AS losses
             FROM combat_reports AS report",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>("winner"), "attacker");
    let input = row.get::<_, serde_json::Value>("battle_input");
    let mut battle: Battle = serde_json::from_value(input["battle"].clone()).unwrap();
    let rules: CombatRules = serde_json::from_value(input["rules"].clone()).unwrap();
    let seed: [u8; 32] = row.get::<_, Vec<u8>>("battle_seed").try_into().unwrap();
    let effects = |side: &[Combatant]| {
        side.iter()
            .map(|part| (part.ships_saved, part.defence_multiplier_milli))
            .collect::<Vec<_>>()
    };
    assert_eq!(effects(&battle.attackers), [(500, 1_000), (0, 1_000)]);
    assert_eq!(effects(&battle.defenders), [(0, 1_100), (500, 1_000)]);

    // The same battle without the admirals: only the leader loses more. The guest
    // is wiped out, and nothing is saved of a fleet that is gone.
    for part in battle.attackers.iter_mut().chain(&mut battle.defenders) {
        part.ships_saved = 0;
    }
    let plain = resolve_battle(&battle, &rules, &seed).unwrap();
    let losses = row.get::<_, serde_json::Value>("losses");
    let lost = |part: usize| losses[part]["cruiser"].as_i64().unwrap_or(0);
    let without = |part: &CombatantReport| part.units[&Unit::Cruiser].lost;
    let (leader, second) = (without(&plain.attackers[0]), without(&plain.attackers[1]));
    assert!(leader >= 20, "too few losses to save any: {leader}");
    assert_eq!(lost(0), leader - leader / 20);
    assert_eq!(lost(1), second);
    assert_eq!((lost(3), without(&plain.defenders[1])), (40, 40));

    // Half of the stock divided by 1.5, once, although the guest has it too.
    assert_eq!(rules.loot_share, 3_333);
    assert_eq!(row.get::<_, i64>("loot"), 300_000 * 3_333 / 10_000);
    front.check_shares(&report).await;
    let after = front.all_holdings().await;
    assert_eq!(
        (after.metal, after.crystal, after.deuterium),
        (before.metal, before.crystal, before.deuterium)
    );
    assert_eq!(after.ships, before.ships - ships_lost(world).await);
}

/// CMB-020: with the same fleets, settings and seed, the simulator has the result
/// of the battle that was fought.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_simulator_gives_the_result_of_the_real_battle() {
    let front = Front::create().await;
    let world = &front.world;
    for (key, value) in [
        ("combat.rapid_fire_enabled", "false"),
        ("combat.debris_field_percentage", "0.4"),
        ("combat.loot_percentage", "0.6"),
        ("combat.max_battle_rounds", "8"),
        ("combat.damage_multiplier", "1.2"),
        ("defense.rebuild_chance", "0.5"),
        ("fleet.cargo_multiplier", "1.5"),
    ] {
        let changed = world
            .client
            .execute(
                "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
                &[&key, &value],
            )
            .await
            .unwrap();
        assert_eq!(changed, 1, "{key}");
    }
    for (player, levels) in [
        (&world.attacker, [7, 5, 6]),
        (&front.second, [5, 4, 5]),
        (&world.defender, [4, 4, 4]),
        (&front.friend, [1, 6, 2]),
    ] {
        world
            .client
            .execute(
                "UPDATE research SET weapons_technology = $2, shielding_technology = $3,
                        armor_technology = $4 WHERE user_id = $1",
                &[&player.user_id, &levels[0], &levels[1], &levels[2]],
            )
            .await
            .unwrap();
    }
    front.guard(&[("cruiser", 40)], 7_200).await;
    world
        .stock(
            world.defender.planet_id,
            "heavy_laser = 300, metal = 300000, crystal = 90000, deuterium = 0",
        )
        .await;
    buy(world, &world.attacker, "officer-admiral").await;
    for code in ["officer-engineer", "booster-protection"] {
        buy(world, &world.defender, code).await;
    }
    front.joint(&[("cruiser", 100), ("large_cargo", 50)]).await;
    front.arrive().await;
    assert_eq!(world.tick().await.arrivals, 1);
    let row = world
        .client
        .query_one(
            "SELECT battle_input, battle_seed, winner, defense_rebuilt,
                    loot_metal::BIGINT AS metal, loot_crystal::BIGINT AS crystal,
                    (SELECT jsonb_agg(losses ORDER BY side, slot)
                     FROM combat_report_participants WHERE report_id = report.id) AS losses
             FROM combat_reports AS report",
            &[],
        )
        .await
        .unwrap();
    let input = row.get::<_, serde_json::Value>("battle_input");
    let real: Battle = serde_json::from_value(input["battle"].clone()).unwrap();
    let rules: CombatRules = serde_json::from_value(input["rules"].clone()).unwrap();
    let seed: [u8; 32] = row.get::<_, Vec<u8>>("battle_seed").try_into().unwrap();

    // What somebody would enter who knows both sides.
    let fleet = |of: &Combatant, admiral, engineer| SimulatedFleet {
        units: of
            .units
            .iter()
            .map(|(unit, count)| (unit.key().to_string(), *count))
            .collect(),
        technology: of.technology,
        cargo: of.cargo_loaded,
        admiral,
        engineer,
    };
    let prepared = world
        .database
        .prepare_simulation(&SimulatedBattle {
            attackers: vec![
                fleet(&real.attackers[0], true, false),
                fleet(&real.attackers[1], false, false),
            ],
            defenders: vec![
                fleet(&real.defenders[0], false, true),
                fleet(&real.defenders[1], false, false),
            ],
            stock: real.stock,
            protection: true,
        })
        .await
        .unwrap();
    assert_eq!(prepared.rules, rules);
    assert!(!rules.rapid_fire);
    assert_eq!((rules.max_rounds, rules.loot_share), (8, 4_000));
    assert_eq!(prepared.battle, real);
    assert_eq!(real.attackers[0].technology.weapons, 7);
    assert_eq!(real.attackers[0].cargo_multiplier_milli, 1_500);

    let simulated = prepared.fight(&seed).unwrap();
    assert_eq!(simulated, resolve_battle(&real, &rules, &seed).unwrap());
    assert_eq!(
        serde_json::to_value(simulated.outcome).unwrap(),
        row.get::<_, String>("winner")
    );
    assert_eq!(simulated.loot.metal, row.get::<_, i64>("metal"));
    assert_eq!(simulated.loot.crystal, row.get::<_, i64>("crystal"));
    let losses = row.get::<_, serde_json::Value>("losses");
    let sides = simulated.attackers.iter().chain(&simulated.defenders);
    for (part, stored) in sides.zip(losses.as_array().unwrap()) {
        for (unit, outcome) in &part.units {
            assert_eq!(
                outcome.lost,
                stored[unit.key()].as_i64().unwrap_or(0),
                "{unit}"
            );
        }
    }
    let again = simulated.defenders[0].units[&Unit::HeavyLaser].rebuilt;
    assert!(again > 0);
    let stored = row.get::<_, serde_json::Value>("defense_rebuilt");
    assert_eq!(stored["heavy_laser"], again);
    // Whatever the seed is, this attack succeeds.
    assert!(simulated.loot.metal > 0 && ships_lost(world).await > 0);
}

async fn ships_lost(world: &World) -> i64 {
    world
        .number(
            "SELECT SUM(lost.value::BIGINT)::BIGINT
             FROM combat_report_participants AS part, jsonb_each_text(part.losses) AS lost
             WHERE lost.key IN ('cruiser', 'large_cargo')",
        )
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bash_limit_tracks_each_joint_attacker_and_the_actual_war_interval() {
    let front = Front::create().await;
    let world = &front.world;
    world.setting("fair_play.bash_enabled", "true").await;
    world.setting("fair_play.bash_limit", "1").await;
    let ships = &[("cruiser", 2)];
    let (group, _, _) = front.joint(ships).await;
    for player in [&world.attacker, &front.second] {
        refused(
            world
                .launch(front.order(player, "again", "attack", ships))
                .await,
            "repeated attack limit reached",
        );
    }
    world
        .launch(front.order(&front.reserve, "before", "attack", ships))
        .await
        .unwrap();
    front.invite(group, "Reserve").await.unwrap();
    refused(
        world
            .launch(front.joining(&front.reserve, "joining", group, ships))
            .await,
        "repeated attack limit reached",
    );
    world.client.batch_execute(&format!(
        "INSERT INTO alliance_wars (attacker_alliance_id,defender_alliance_id,status,started_at,ends_at)
        VALUES ({SETTLERS},{RAIDERS},'active',now(),now()+interval '3 days')"
    )).await.unwrap();
    let attack = front.order(&world.attacker, "again", "attack", ships);
    world.database.preview_fleet(attack.clone()).await.unwrap();
    world.setting("fair_play.bash_exempt_wars", "false").await;
    refused(world.launch(attack).await, "repeated attack limit reached");
}
