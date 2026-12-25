//! Two or three registered players with stocked planets, for fleet tests.
#![allow(dead_code)]

use std::collections::BTreeMap;

use platform_db::{
    AccountCreateInput, Database, FleetLaunchInput, FleetMissionRow, FleetSourceKind,
    FleetWriteError,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

#[derive(Clone)]
pub struct Player {
    pub id: String,
    pub user_id: i32,
    pub planet_id: i32,
    pub coordinates: (i32, i32, i32),
}

pub struct World {
    pub db: TestDatabase,
    pub client: Client,
    pub database: Database,
    pub universe_id: i64,
    pub attacker: Player,
    pub defender: Player,
    pub outsider: Player,
}

/// Everything a player can lose on a planet and in fleets that started there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holdings {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub ships: i64,
}

const HELD_SHIPS: &str = "small_cargo + large_cargo + light_fighter + heavy_fighter + cruiser
    + battleship + battlecruiser + bomber + destroyer + deathstar + recycler
    + espionage_probe + colony_ship + salvager + surveyor";

impl World {
    pub async fn create() -> Self {
        Self::create_on(TestDatabase::create().await).await
    }

    pub async fn create_on(db: TestDatabase) -> Self {
        let client = db.client().await;
        let database = db.database();
        let mut players = Vec::new();
        let mut universe_id = None;
        for name in ["Raider", "Settler", "Bystander"] {
            let account = database
                .register_account_with_starting_state(AccountCreateInput {
                    username: name.to_string(),
                    email: format!("{}@example.test", name.to_ascii_lowercase()),
                    password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
                })
                .await
                .expect("register player");
            universe_id = account.universe_id;
            let user_id = account.id.parse::<i32>().unwrap();
            platform_testkit::verify_address(&client, user_id).await;
            // Neighbours, so that flights are short and always cost the same.
            client
                .execute(
                    "UPDATE planets AS home SET galaxy = 1, system = 1, position = (
                     SELECT MIN(place) FROM generate_series(1, 15) AS place
                     WHERE NOT EXISTS (
                         SELECT 1 FROM planets AS other
                         WHERE other.universe_id = home.universe_id AND other.galaxy = 1
                           AND other.system = 1 AND other.position = place))
                 WHERE user_id = $1",
                    &[&user_id],
                )
                .await
                .unwrap();
            let planet = client
                .query_one(
                    "SELECT id, galaxy, system, position FROM planets WHERE user_id = $1",
                    &[&user_id],
                )
                .await
                .unwrap();
            players.push(Player {
                id: account.id,
                user_id,
                planet_id: planet.get("id"),
                coordinates: (
                    planet.get("galaxy"),
                    planet.get("system"),
                    planet.get("position"),
                ),
            });
        }
        client
            .batch_execute(
                "UPDATE planets SET metal = 1000000, crystal = 1000000, deuterium = 100000000,
                        metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                        last_resource_update = clock_timestamp();
                 INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
                 UPDATE research SET computer_technology = 200;
                 UPDATE config_parameters SET current_value = 'false'
                 WHERE parameter_key = 'combat.noob_protection_enabled';
                 UPDATE config_parameters SET current_value = '1000'
                 WHERE parameter_key = 'fleet.max_active_per_planet';",
            )
            .await
            .unwrap();
        let outsider = players.pop().unwrap();
        let defender = players.pop().unwrap();
        let attacker = players.pop().unwrap();
        Self {
            db,
            client,
            database,
            universe_id: universe_id.unwrap(),
            attacker,
            defender,
            outsider,
        }
    }

    /// The same world in a database of its own. Connections to this one end.
    pub async fn copy(&self) -> Self {
        let db = self.db.copy().await;
        Self {
            client: db.client().await,
            database: db.database(),
            db,
            universe_id: self.universe_id,
            attacker: self.attacker.clone(),
            defender: self.defender.clone(),
            outsider: self.outsider.clone(),
        }
    }

    /// Put a player's planet in the same system as the attacker, `slots` away.
    pub async fn move_next_to_attacker(&mut self, slots: i32) {
        let (galaxy, system, _) = self.attacker.coordinates;
        self.client
            .batch_execute(&format!(
                "UPDATE planets SET galaxy = 8, system = 400, position = id % 15 + 1;
                 UPDATE planets SET galaxy = {galaxy}, system = {system}, position = 5
                 WHERE id = {};
                 UPDATE planets SET galaxy = {galaxy}, system = {system}, position = 5 + {slots}
                 WHERE id = {};",
                self.attacker.planet_id, self.defender.planet_id
            ))
            .await
            .unwrap();
        self.attacker.coordinates = (galaxy, system, 5);
        self.defender.coordinates = (galaxy, system, 5 + slots);
    }

    /// Save a rule setting without the administration interface.
    pub async fn setting(&self, key: &str, value: &str) {
        let updated = self
            .client
            .execute(
                "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
                &[&key, &value],
            )
            .await
            .unwrap();
        assert_eq!(updated, 1, "{key}");
    }

    pub async fn research(&self, player: &Player, levels: &str) {
        self.client
            .batch_execute(&format!(
                "UPDATE research SET {levels} WHERE user_id = {}",
                player.user_id
            ))
            .await
            .unwrap();
    }

    pub async fn number(&self, sql: &str) -> i64 {
        self.client.query_one(sql, &[]).await.unwrap().get(0)
    }

    pub async fn stock(&self, planet_id: i32, units: &str) {
        self.client
            .batch_execute(&format!(
                "UPDATE planets SET {units} WHERE id = {planet_id}"
            ))
            .await
            .unwrap();
    }

    pub async fn moon_for(&self, player: &Player, diameter: i32) -> i32 {
        self.client
            .query_one(
                "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
                 VALUES ($1, $2, $3, 'Moon', $4, 1) RETURNING id",
                &[
                    &player.planet_id,
                    &player.user_id,
                    &self.universe_id,
                    &diameter,
                ],
            )
            .await
            .unwrap()
            .get("id")
    }

    pub fn mission(
        &self,
        command: &str,
        mission: &str,
        target_kind: &str,
        ships: &[(&str, i64)],
    ) -> FleetLaunchInput {
        let target = self.defender.coordinates;
        FleetLaunchInput {
            user_id: self.attacker.id.clone(),
            universe_id: self.universe_id,
            command_id: command.to_string(),
            mission_type: mission.to_string(),
            source_kind: FleetSourceKind::Planet,
            origin_planet_id: self.attacker.planet_id.to_string(),
            origin_moon_id: None,
            target_kind: target_kind.to_string(),
            target_galaxy: target.0,
            target_system: target.1,
            target_position: target.2,
            acs_group_id: None,
            ships: ships
                .iter()
                .map(|(kind, count)| (kind.to_string(), *count))
                .collect::<BTreeMap<_, _>>(),
            cargo_metal: 0,
            cargo_crystal: 0,
            cargo_deuterium: 0,
            speed_percent: 100,
            hold_seconds: 0,
        }
    }

    pub async fn launch(&self, input: FleetLaunchInput) -> Result<FleetMissionRow, String> {
        self.database
            .launch_fleet(input)
            .await
            .map(|launched| launched.mission)
            .map_err(|error: FleetWriteError| format!("{error:?}"))
    }

    pub async fn fleet(&self, fleet_id: &str) -> FleetMissionRow {
        self.database
            .fleet_mission_for_user(&self.attacker.id, self.universe_id, fleet_id)
            .await
            .unwrap()
            .expect("own fleet")
    }

    /// Let the current phase of every fleet in flight end now.
    pub async fn make_due(&self) {
        self.client
            .batch_execute(
                "UPDATE fleets SET phase_due_at = departed_at
                 WHERE status IN ('outbound', 'holding', 'returning')",
            )
            .await
            .unwrap();
        // Launch times are whole seconds, rounded, so up to half a second ahead.
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    }

    pub async fn tick(&self) -> platform_db::FleetProcessResult {
        self.database
            .process_due_fleet_missions("test-worker", 100, 30)
            .await
            .unwrap()
    }

    /// Notification types with their metadata, oldest first.
    pub async fn notices(&self, player: &Player) -> Vec<(String, serde_json::Value)> {
        self.client
            .query(
                "SELECT kind.type_name, COALESCE(notice.metadata, '{}'::jsonb) AS metadata
                 FROM notifications AS notice
                 JOIN notification_types AS kind ON kind.id = notice.notification_type_id
                 WHERE notice.user_id = $1 ORDER BY notice.id",
                &[&player.user_id],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| (row.get("type_name"), row.get("metadata")))
            .collect()
    }

    pub async fn holdings(&self, player: &Player) -> Holdings {
        let row = self
            .client
            .query_one(
                &format!(
                    "SELECT
                        (p.metal + COALESCE(m.metal, 0) + f.metal)::BIGINT AS metal,
                        (p.crystal + COALESCE(m.crystal, 0) + f.crystal)::BIGINT AS crystal,
                        (p.deuterium + COALESCE(m.deuterium, 0) + f.deuterium)::BIGINT AS deuterium,
                        (p.ships + COALESCE(m.ships, 0) + s.ships)::BIGINT AS ships
                     FROM (SELECT SUM(metal) AS metal, SUM(crystal) AS crystal,
                                  SUM(deuterium) AS deuterium, SUM({HELD_SHIPS}) AS ships
                           FROM planets WHERE user_id = $1) AS p,
                          (SELECT SUM(metal) AS metal, SUM(crystal) AS crystal,
                                  SUM(deuterium) AS deuterium, SUM({HELD_SHIPS}) AS ships
                           FROM moons WHERE user_id = $1 AND destroyed_at IS NULL) AS m,
                          (SELECT COALESCE(SUM(cargo_metal), 0) AS metal,
                                  COALESCE(SUM(cargo_crystal), 0) AS crystal,
                                  COALESCE(SUM(cargo_deuterium), 0) AS deuterium
                           FROM fleets WHERE user_id = $1) AS f,
                          (SELECT COALESCE(SUM(current_count), 0) AS ships
                           FROM fleet_mission_ships
                           JOIN fleets ON fleets.id = fleet_id WHERE user_id = $1) AS s"
                ),
                &[&player.user_id],
            )
            .await
            .unwrap();
        Holdings {
            metal: row.get("metal"),
            crystal: row.get("crystal"),
            deuterium: row.get("deuterium"),
            ships: row.get("ships"),
        }
    }
}
