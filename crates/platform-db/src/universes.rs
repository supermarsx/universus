//! Universe records, their settings and life cycle, and statistics.

mod access;
pub use access::*;
mod characters;
mod feed;
mod landing;
mod lobby;
mod merge;

pub use landing::*;
use merge::is_merging;
pub use merge::*;

use game_universe::{
    validate_fleet_speed_milli, validate_name, validate_notice, validate_seed, validate_speed,
    InvalidSetting, LocalizedText, UniverseState,
};
use serde_json::{json, Value};
use tokio_postgres::error::SqlState;
use tokio_postgres::types::Json;
use tokio_postgres::{GenericClient, Row, Transaction};

use crate::{Database, DbResult, GameplayWriteError};

const WRITE_ATTEMPTS: usize = 3;

// Only these reviewed gameplay parameters may be published before
// sign-up. A new parameter must be reviewed before it joins the public list.
const REGISTRATION_RULES: &[&str] = &[
    "gameplay.overall_construction",
    "gameplay.overall_fleet",
    "gameplay.overall_multiplier",
    "gameplay.overall_production",
    "gameplay.overall_research",
    "resources.production_multiplier",
    "resources.metal_multiplier",
    "resources.crystal_multiplier",
    "resources.deuterium_multiplier",
    "resources.starting_metal",
    "resources.starting_crystal",
    "resources.starting_deuterium",
    "buildings.time_multiplier",
    "buildings.cost_multiplier",
    "research.time_multiplier",
    "research.cost_multiplier",
    "buildings.max_queue_size",
    "buildings.demolition_enabled",
    "ships.max_units_per_order",
    "ships.max_waiting_orders",
    "universe.max_galaxies",
    "universe.max_systems",
    "universe.max_planets",
    "fleet.speed_multiplier",
    "fleet.ship_speed_multiplier",
    "fleet.fuel_consumption_multiplier",
    "fleet.cargo_multiplier",
    "fleet.max_active_per_planet",
    "fleet.espionage_launches_per_minute",
    "fleet.espionage_launches_per_target",
    "fleet.expedition_alien_percent",
    "fleet.expedition_max_crystal",
    "fleet.expedition_max_deuterium",
    "fleet.expedition_pirate_percent",
    "fleet.expedition_hourly_bonus",
    "fleet.expedition_max_dark_matter",
    "fleet.expedition_max_ships",
    "fleet.expedition_max_metal",
    "fleet.expedition_outcomes",
    "gameplay.multiplier_schedule",
    "combat.noob_protection_enabled",
    "combat.noob_protection_points",
    "combat.noob_protection_multiplier",
    "combat.max_battle_rounds",
    "combat.rapid_fire_enabled",
    "combat.damage_multiplier",
    "combat.shield_absorption",
    "combat.armor_reduction",
    "combat.debris_field_percentage",
    "combat.loot_percentage",
    "defense.rebuild_chance",
    "missiles.range_per_drive_level",
    "missiles.range_reduction",
    "missiles.flight_base_seconds",
    "missiles.flight_seconds_per_system",
    "fleet.acs_enabled",
    "fleet.acs_attack_enabled",
    "fleet.acs_defend_enabled",
    "fleet.acs_pacts_enabled",
    "fleet.acs_max_hold_seconds",
    "fleet.acs_max_holding_fleets",
    "fleet.acs_max_invitations",
    "fleet.acs_max_participants",
    "fleet.acs_max_delay_percent",
    "fleet.depot_deuterium_per_hour",
    "moon.chance_cap_percent",
    "moon.chance_unit",
    "moon.min_diameter",
    "moon.max_diameter",
    "moon.base_diameter",
    "moon.diameter_per_percent",
    "moon.diameter_jitter",
    "moon.base_fields",
    "moon.fields_per_lunar_base",
    "moon.max_lunar_base",
    "moon.scan_cost_deuterium",
    "moon.scan_cooldown_seconds",
    "moon.daily_scan_limit",
    "moon.jump_gate_cooldown_seconds",
    "moon.destroy_factor",
    "moon.deathstar_loss_factor",
    "moon.destroy_launch_pause_seconds",
    "fleet.min_destroy_flight_seconds",
    "access.chat_min_age_hours",
    "access.trade_min_age_hours",
    "access.attack_min_age_hours",
    "vacation.enabled",
    "vacation.attack_window_minutes",
    "vacation.max_pending_minutes",
];

#[derive(Debug, Clone, PartialEq)]
pub struct UniverseRow {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub speed: i32,
    /// The switch. New accounts also need the state `online`.
    pub approval_required: bool,
    pub signup_announcement: String,
    pub paid_boosts: String,
    pub public_rules: Value,
    pub season: Option<Value>,
    pub registration_open: bool,
    pub created_at: i64,
    pub launch_at: Option<i64>,
    pub launch_pending: bool,
    pub play_hours: Value,
    pub next_open_at: Option<i64>,
    pub preregistration_open: bool,
    pub invitation_only: bool,
    pub show_selector_when_single: bool,
    pub state: UniverseState,
    pub seed: i64,
    pub fleet_speed_multiplier_milli: i32,
    pub announcement: Option<Value>,
    pub maintenance_notice: Option<Value>,
    pub maintenance_started_at_unix: Option<i64>,
    pub merged_into: Option<i64>,
    /// Set while a merge is announced: nothing new starts.
    pub landing_until_unix: Option<i64>,
    pub landing_notice: Option<Value>,
    pub player_count: i64,
}

impl UniverseRow {
    pub fn announced_merge(&self) -> Option<MergeAnnouncement> {
        landing::announcement(self)
    }

    pub fn accepts_registrations(&self) -> bool {
        self.state == UniverseState::Online
            && if self.launch_pending {
                self.preregistration_open
            } else {
                self.registration_open
            }
    }
}

#[derive(Clone)]
pub struct UniverseCreateInput {
    pub name: String,
    pub speed: i64,
    pub registration_open: bool,
    /// Chosen at random without one.
    pub seed: Option<i64>,
}

/// The member of staff who acts, for the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UniverseActor {
    pub user_id: i32,
    pub universe_id: Option<i64>,
}

impl UniverseActor {
    /// Somebody with a shell on the server, who need not have an account. The
    /// history then names nobody.
    pub const HOST: Self = Self {
        user_id: 0,
        universe_id: None,
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UniverseChange {
    Rename(String),
    Description(String),
    PlayHours(Value),
    /// Only before the universe has planets.
    Seed(i64),
    /// Production until now is credited at the old speed when a planet is next
    /// read (`production_rate_changes`). Flights and orders keep their times.
    Speed {
        speed: Option<i64>,
        fleet_speed_multiplier_milli: Option<i64>,
    },
    Registration(bool),
    Season {
        ladder_id: i32,
        price: i32,
    },
    SignupPolicy {
        announcement: String,
        approval_required: bool,
        registration_open: bool,
        preregistration_open: bool,
    },
    RegistrationReview {
        user_id: i32,
        approve: bool,
    },
    Access {
        launch_at: Option<i64>,
        preregistration_open: bool,
        invitation_only: bool,
        show_selector_when_single: bool,
    },
    IssueInvitation {
        expires_at: i64,
        max_uses: i32,
        token_hash: Vec<u8>,
    },
    RevokeInvitation {
        id: i64,
    },
    /// An empty text removes the announcement.
    Announcement(LocalizedText),
    /// `notice` is used when maintenance starts.
    State {
        next: UniverseState,
        notice: LocalizedText,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UniverseWriteError {
    NotFound,
    Invalid(String),
    Conflict(String),
    /// Nothing was changed because others kept using the rows. Try again.
    Busy,
    Database(String),
}

impl From<InvalidSetting> for UniverseWriteError {
    fn from(error: InvalidSetting) -> Self {
        Self::Invalid(error.0)
    }
}

impl From<tokio_postgres::Error> for UniverseWriteError {
    fn from(error: tokio_postgres::Error) -> Self {
        match error.code() {
            Some(
                &SqlState::T_R_DEADLOCK_DETECTED
                | &SqlState::T_R_SERIALIZATION_FAILURE
                | &SqlState::LOCK_NOT_AVAILABLE,
            ) => Self::Busy,
            _ => Self::Database(error.as_db_error().map_or_else(
                || error.to_string(),
                |error| format!("{} ({})", error.message(), error.code().code()),
            )),
        }
    }
}

impl From<GameplayWriteError> for UniverseWriteError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::Retryable(_) => Self::Busy,
            other => Self::Database(format!("{other:?}")),
        }
    }
}

#[derive(Clone)]
pub struct UniverseStatsRow {
    pub universe_id: i64,
    pub players: i64,
    pub active_players: i64,
    pub occupied_planets: i64,
    pub fleets_in_flight: i64,
    pub active_wars: i64,
}

// ---------------------------------------------------------------------------
// The checks other modules make
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationUniverseError {
    /// The universe asked for does not exist.
    Unknown,
    /// It exists and takes no new accounts now.
    Closed {
        name: String,
        state: UniverseState,
    },
    /// No universe was asked for and none is open.
    NoneOpen,
    InvalidInvitation,
    Database(String),
}

impl std::fmt::Display for RegistrationUniverseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidInvitation => {
                formatter.write_str("A valid invitation for this universe is required")
            }
            Self::Unknown => formatter.write_str("This universe does not exist"),
            Self::Closed { name, .. } => {
                write!(formatter, "Registration for {name} is closed")
            }
            Self::NoneOpen => formatter.write_str("No universe is open for registration"),
            Self::Database(error) => formatter.write_str(error),
        }
    }
}

/// The universe a new account goes to (UNI-005): the wanted one, or the first
/// that is open. Holds a share lock, so registration cannot close before the
/// transaction ends.
pub async fn registration_universe(
    transaction: &Transaction<'_>,
    wanted: Option<i64>,
) -> Result<i64, RegistrationUniverseError> {
    registration_with_invitation(transaction, wanted, None).await
}

pub(crate) async fn registration_with_invitation(
    transaction: &Transaction<'_>,
    wanted: Option<i64>,
    invitation: Option<&[u8]>,
) -> Result<i64, RegistrationUniverseError> {
    let row = transaction
        .query_opt(
            "SELECT id, name, state, invitation_only,
                season_access(id,0) <> 'ended' AND CASE WHEN launch_at > statement_timestamp() THEN preregistration_open ELSE registration_open END AS allowed
             FROM universes
             WHERE id > 0
               AND CASE WHEN $1::BIGINT IS NULL
                        THEN state = 'online' AND NOT invitation_only AND season_access(id,0) <> 'ended'
                             AND CASE WHEN launch_at > statement_timestamp() THEN preregistration_open ELSE registration_open END
                        ELSE id = $1 END
             ORDER BY (launch_at > statement_timestamp()) IS TRUE, id LIMIT 1 FOR SHARE",
            &[&wanted],
        )
        .await
        .map_err(|error| RegistrationUniverseError::Database(error.to_string()))?;
    let Some(row) = row else {
        return Err(match wanted {
            Some(_) => RegistrationUniverseError::Unknown,
            None => RegistrationUniverseError::NoneOpen,
        });
    };
    let state = state_of(&row).map_err(RegistrationUniverseError::Database)?;
    if row.get::<_, bool>("allowed") && state == UniverseState::Online {
        let id: i64 = row.get("id");
        if row.get::<_, bool>("invitation_only") {
            let hash = invitation.ok_or(RegistrationUniverseError::InvalidInvitation)?;
            let changed = transaction
                .execute(
                    "UPDATE universe_invitations SET uses=uses+1
                 WHERE universe_id=$1 AND token_hash=$2 AND NOT revoked
                   AND expires_at > clock_timestamp() AND uses < max_uses",
                    &[&id, &hash],
                )
                .await
                .map_err(|error| RegistrationUniverseError::Database(error.to_string()))?;
            if changed != 1 {
                return Err(RegistrationUniverseError::InvalidInvitation);
            }
        }
        Ok(id)
    } else {
        Err(RegistrationUniverseError::Closed {
            name: row.get("name"),
            state,
        })
    }
}

/// What a universe adds to the balance settings of a new flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UniverseFlightSettings {
    pub speed: i32,
    pub fleet_speed_multiplier_milli: i32,
}

impl UniverseFlightSettings {
    /// The multiplier of this universe on top of the general one, both in
    /// thousandths, within what the flight planner accepts.
    pub fn combined_fleet_speed_milli(self, general_milli: i32) -> i32 {
        let product =
            i64::from(self.fleet_speed_multiplier_milli) * i64::from(general_milli) / 1_000;
        product.clamp(1, 1_000_000) as i32
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UniverseFlightError {
    NotFound,
    /// Nothing may be launched in this state.
    NotOnline(UniversePlayAccess),
    /// Nor while everything lands for a merge.
    Merging(Box<MergeAnnouncement>),
    Database(String),
}

/// Read inside the launch transaction. The share lock lets a launch finish
/// before a speed change, maintenance or the announcement of a merge takes effect.
pub async fn universe_flight_settings<C>(
    client: &C,
    universe_id: i64,
) -> Result<UniverseFlightSettings, UniverseFlightError>
where
    C: GenericClient + Sync,
{
    let row = client
        .query_opt(
            "SELECT speed, fleet_speed_multiplier_milli, state, maintenance_notice, landing_notice,
                    (launch_at > statement_timestamp()) IS TRUE AS pending,
                    EXTRACT(EPOCH FROM landing_until)::BIGINT AS landing_until
             FROM universes WHERE id = $1 FOR SHARE",
            &[&universe_id],
        )
        .await
        .map_err(|error| UniverseFlightError::Database(error.to_string()))?
        .ok_or(UniverseFlightError::NotFound)?;
    match state_of(&row).map_err(UniverseFlightError::Database)? {
        UniverseState::Online if row.get::<_, bool>("pending") => Err(
            UniverseFlightError::NotOnline(UniversePlayAccess::NotOpenYet),
        ),
        UniverseState::Online if row.get::<_, Option<i64>>("landing_until").is_some() => {
            Err(UniverseFlightError::Merging(Box::new(MergeAnnouncement {
                until_unix: row.get("landing_until"),
                notice: row.get("landing_notice"),
            })))
        }
        UniverseState::Online => Ok(UniverseFlightSettings {
            speed: row.get("speed"),
            fleet_speed_multiplier_milli: row.get("fleet_speed_multiplier_milli"),
        }),
        state => Err(UniverseFlightError::NotOnline(play_access(state, &row))),
    }
}

/// Whether players may act in a universe now (UNI-006).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UniversePlayAccess {
    Open,
    OutsideHours { next_open_at: i64 },
    Maintenance { notice: Option<Value> },
    NotOpenYet,
    Closed,
    Unknown,
}

fn play_access(state: UniverseState, row: &tokio_postgres::Row) -> UniversePlayAccess {
    match state {
        UniverseState::Online if row.get::<_, bool>("pending") => UniversePlayAccess::NotOpenYet,
        UniverseState::Online => UniversePlayAccess::Open,
        UniverseState::Maintenance => UniversePlayAccess::Maintenance {
            notice: row.get("maintenance_notice"),
        },
        UniverseState::Creating => UniversePlayAccess::NotOpenYet,
        UniverseState::Closed => UniversePlayAccess::Closed,
    }
}

impl Database {
    /// Not for staff, who keep working in every state.
    pub async fn universe_play_access(&self, universe_id: i64) -> DbResult<UniversePlayAccess> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT state, maintenance_notice, (launch_at > statement_timestamp()) IS TRUE AS pending,
                        universe_next_open_at(play_hours, statement_timestamp()) AS next_open_at
                 FROM universes WHERE id = $1",
                &[&universe_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let Some(row) = row else {
            return Ok(UniversePlayAccess::Unknown);
        };
        let access = play_access(state_of(&row)?, &row);
        if access == UniversePlayAccess::Open {
            if let Some(next_open_at) = row.get("next_open_at") {
                return Ok(UniversePlayAccess::OutsideHours { next_open_at });
            }
        }
        Ok(access)
    }

    pub async fn list_universes(&self) -> DbResult<Vec<UniverseRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        universe_rows(&**client, None).await
    }

    pub async fn get_universe(&self, id: i64) -> DbResult<Option<UniverseRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        Ok(universe_rows(&**client, Some(id)).await?.pop())
    }

    /// A new universe is `creating`: it takes no players until it goes online.
    pub async fn create_universe(
        &self,
        input: UniverseCreateInput,
        actor: UniverseActor,
    ) -> Result<UniverseRow, UniverseWriteError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        let row = apply_universe_creation(&transaction, &input, "", &Value::Null, actor).await?;
        transaction.commit().await?;
        Ok(row)
    }

    pub async fn change_universe(
        &self,
        id: i64,
        change: UniverseChange,
        actor: UniverseActor,
    ) -> Result<UniverseRow, UniverseWriteError> {
        for _ in 1..WRITE_ATTEMPTS {
            match self.try_change_universe(id, &change, actor).await {
                Err(UniverseWriteError::Busy) => {}
                result => return result,
            }
        }
        self.try_change_universe(id, &change, actor).await
    }

    async fn try_change_universe(
        &self,
        id: i64,
        change: &UniverseChange,
        actor: UniverseActor,
    ) -> Result<UniverseRow, UniverseWriteError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        let row = apply_universe_change(&transaction, id, change, actor).await?;
        transaction.commit().await?;
        Ok(row)
    }

    /// Counts for one universe (UNI-007). A player is active who logged in
    /// within seven days. Erased accounts are not players. An alliance is in
    /// the universe of its founder.
    pub async fn universe_stats(&self, id: i64) -> DbResult<UniverseStatsRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT
                    $1::BIGINT AS universe_id,
                    (SELECT COUNT(*) FROM users
                     WHERE universe_id = $1 AND privacy_erased_at IS NULL) AS players,
                    (SELECT COUNT(*) FROM users
                     WHERE universe_id = $1 AND privacy_erased_at IS NULL
                       AND last_login > now() - INTERVAL '7 days') AS active_players,
                    (SELECT COUNT(*) FROM planets
                     WHERE universe_id = $1) AS occupied_planets,
                    (SELECT COUNT(*) FROM fleets
                     WHERE universe_id = $1
                       AND status IN ('outbound', 'holding', 'returning')) AS fleets_in_flight,
                    (SELECT COUNT(*) FROM alliance_wars AS war
                     JOIN alliances AS alliance ON alliance.id = war.attacker_alliance_id
                     JOIN users AS founder ON founder.id = alliance.founder_id
                     WHERE war.status = 'active'
                       AND founder.universe_id = $1) AS active_wars",
                &[&id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(UniverseStatsRow {
            universe_id: row.get("universe_id"),
            players: row.get("players"),
            active_players: row.get("active_players"),
            occupied_planets: row.get("occupied_planets"),
            fleets_in_flight: row.get("fleets_in_flight"),
            active_wars: row.get("active_wars"),
        })
    }
}

/// Serialize creates and renames so neither can take the same name.
async fn available_name(
    transaction: &Transaction<'_>,
    proposed: &str,
    current: Option<i64>,
) -> Result<String, UniverseWriteError> {
    let name = validate_name(proposed)?;
    // Names that differ only in case are the same to a player.
    transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended('universus:universe-names', 0))",
            &[],
        )
        .await?;
    let taken = transaction
        .query_opt(
            "SELECT 1 FROM universes WHERE lower(btrim(name)) = lower($1)
                AND id IS DISTINCT FROM $2::BIGINT LIMIT 1",
            &[&name, &current],
        )
        .await?;
    if taken.is_some() {
        return Err(UniverseWriteError::Conflict(format!(
            "There is already a universe named {name}"
        )));
    }
    Ok(name)
}

fn public_description(description: &str) -> Result<String, UniverseWriteError> {
    let text = description.replace("\r\n", "\n");
    if text.chars().count() > 1000 || text.chars().any(|c| c.is_control() && c != '\n') {
        return Err(UniverseWriteError::Invalid(
            "Use at most 1000 plain-text characters for the description".into(),
        ));
    }
    Ok(text.trim().to_owned())
}

/// Validate the same document for creation and edits. The database supplies
/// the timezone list as well as the clock used to evaluate the schedule.
async fn validate_play_hours(
    tx: &Transaction<'_>,
    value: &Value,
) -> Result<(), UniverseWriteError> {
    if value.is_null() {
        return Ok(());
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Schedule {
        time_zone: String,
        windows: Vec<Window>,
        #[serde(default, rename = "pauseGameplay")]
        _pause_gameplay: bool,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Window {
        days: Vec<u8>,
        start: String,
        end: String,
    }
    fn valid_time(s: &str) -> bool {
        matches!(
            s.as_bytes(),
            [b'0'..=b'1', b'0'..=b'9', b':', b'0'..=b'5', b'0'..=b'9']
                | [b'2', b'0'..=b'3', b':', b'0'..=b'5', b'0'..=b'9']
        )
    }
    let invalid = || UniverseWriteError::Invalid("play_hours".into());
    let schedule: Schedule = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
    if !(1..=32).contains(&schedule.windows.len())
        || !(1..=100).contains(&schedule.time_zone.len())
        || !schedule
            .time_zone
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_+-".contains(&c))
    {
        return Err(invalid());
    }
    for window in schedule.windows {
        if !(1..=7).contains(&window.days.len())
            || window
                .days
                .iter()
                .enumerate()
                .any(|(i, day)| !(1..=7).contains(day) || window.days[..i].contains(day))
            || !valid_time(&window.start)
            || (!valid_time(&window.end) && window.end != "24:00")
            || window.start == window.end
        {
            return Err(invalid());
        }
    }
    if tx
        .query_opt(
            "SELECT 1 FROM pg_timezone_names WHERE name=$1 LIMIT 1",
            &[&schedule.time_zone],
        )
        .await?
        .is_none()
    {
        return Err(invalid());
    }
    Ok(())
}

/// Creates a universe as part of the caller's transaction, and records it.
pub(crate) async fn apply_universe_creation(
    transaction: &Transaction<'_>,
    input: &UniverseCreateInput,
    description: &str,
    play_hours: &Value,
    actor: UniverseActor,
) -> Result<UniverseRow, UniverseWriteError> {
    let description = public_description(description)?;
    validate_play_hours(transaction, play_hours).await?;
    let name = available_name(transaction, &input.name, None).await?;
    let speed = validate_speed(input.speed)?;
    let seed = input.seed.map(validate_seed).transpose()?;
    let id = transaction
        .query_one(
            "INSERT INTO universes (name, speed, registration_open, state, seed, description, play_hours)
             VALUES ($1, $2, $3, 'creating',
                     COALESCE($4, floor(random() * 9007199254740991)::BIGINT), $5, NULLIF($6::JSONB, 'null'::JSONB))
             RETURNING id",
            &[&name, &speed, &input.registration_open, &seed, &description, play_hours],
        )
        .await?
        .get::<_, i64>("id");
    let row = one_universe(transaction, id).await?;
    let after = json!({
        "name": row.name, "description": row.description, "speed": row.speed, "seed": row.seed,
        "registrationOpen": row.registration_open, "playHours": row.play_hours,
    });
    record_change(transaction, id, "created", actor, None, Some(after)).await?;
    Ok(row)
}

pub(crate) async fn lock_editable_universe(
    transaction: &Transaction<'_>,
    id: i64,
) -> Result<UniverseRow, UniverseWriteError> {
    transaction
        .query_opt("SELECT id FROM universes WHERE id = $1 FOR UPDATE", &[&id])
        .await?
        .ok_or(UniverseWriteError::NotFound)?;
    let current = one_universe(transaction, id).await?;
    if current.merged_into.is_some() {
        return Err(UniverseWriteError::Conflict(
            "This universe was merged into another".to_string(),
        ));
    }
    if is_merging(transaction, id).await? {
        return Err(UniverseWriteError::Conflict(
            "A merge with this universe is running".to_string(),
        ));
    }
    Ok(current)
}

/// Changes a universe as part of the caller's transaction, and records it.
pub(crate) async fn apply_universe_change(
    transaction: &Transaction<'_>,
    id: i64,
    change: &UniverseChange,
    actor: UniverseActor,
) -> Result<UniverseRow, UniverseWriteError> {
    let current = lock_editable_universe(transaction, id).await?;
    if current.season.is_some()
        && matches!(
            change,
            UniverseChange::Speed { .. } | UniverseChange::Seed(_) | UniverseChange::Season { .. }
        )
    {
        return Err(UniverseWriteError::Conflict(
            "Published season rules are fixed".into(),
        ));
    }
    if let UniverseChange::Access { launch_at, .. } = change {
        if current.season.is_some() && current.launch_at != *launch_at {
            return Err(UniverseWriteError::Conflict(
                "The launch follows the season calendar".into(),
            ));
        }
    }
    let (action, before, after) = match change {
        UniverseChange::Season { ladder_id, price } => {
            if transaction.query_opt(
                "SELECT 1 FROM event_rule_periods WHERE universe_id=$1 AND ends_at>statement_timestamp() LIMIT 1",
                &[&id],
            ).await?.is_some() {
                return Err(UniverseWriteError::Conflict("Disable scheduled rule events before publishing a season".into()));
            }
            if current.player_count != 0
                || !(0..=50000).contains(price)
                || current.state == UniverseState::Closed
            {
                return Err(UniverseWriteError::Invalid(
                    "Choose an empty universe and a valid pass price".into(),
                ));
            }
            let keys = crate::config::BALANCE_KEYS
                .iter()
                .copied()
                .filter(|k| !k.starts_with("universe."))
                .chain(["gameplay.multiplier_schedule"])
                .collect::<Vec<_>>();
            let start = transaction
                .query_opt(
                    "SELECT EXTRACT(epoch FROM start_time)::bigint FROM ladders
                 WHERE id=$1 AND universe_id=$2 AND cancelled_at IS NULL AND closed_at IS NULL
                   AND start_time > now() AT TIME ZONE 'UTC' FOR UPDATE",
                    &[ladder_id, &id],
                )
                .await?
                .ok_or_else(|| {
                    UniverseWriteError::Invalid(
                        "Choose a scheduled season for this universe".into(),
                    )
                })?
                .get::<_, i64>(0);
            transaction.execute(
                "UPDATE universes SET season_id=$2, season_price=$3, launch_at=to_timestamp($4::BIGINT::DOUBLE PRECISION),
                    preregistration_open=TRUE, game_settings_revision=game_settings_revision+1,
                    game_settings=COALESCE((SELECT jsonb_object_agg(parameter_key,current_value)
                     FROM config_parameters WHERE parameter_key=ANY($5) AND retired_at IS NULL AND NOT is_secret), '{}'::jsonb)
                     || game_settings || jsonb_build_object('gameplay.paid_boosts', paid_boosts_policy(id)),updated_at=now()
                 WHERE id=$1", &[&id,ladder_id,price,&start,&keys]).await?;
            (
                "season",
                Value::Null,
                json!({"ladderId":ladder_id,"price":price,"launchAt":start,"paidBoosts":current.paid_boosts}),
            )
        }
        UniverseChange::PlayHours(schedule) => {
            validate_play_hours(transaction, schedule).await?;
            transaction.execute(
                "UPDATE universes SET play_hours=NULLIF($2::JSONB, 'null'::JSONB), updated_at=now() WHERE id=$1",
                &[&id,schedule],
            ).await?;
            transaction
                .query_one("SELECT live_universe_changed($1)", &[&id])
                .await?;
            ("play_hours", current.play_hours, schedule.clone())
        }
        UniverseChange::Description(proposed) => {
            let description = public_description(proposed)?;
            transaction
                .execute(
                    "UPDATE universes SET description = $2, updated_at = now() WHERE id = $1",
                    &[&id, &description],
                )
                .await?;
            (
                "description",
                json!(current.description),
                json!(description),
            )
        }
        UniverseChange::Rename(proposed) => {
            let name = available_name(transaction, proposed, Some(id)).await?;
            transaction
                .execute(
                    "UPDATE universes SET name = $2, updated_at = now() WHERE id = $1",
                    &[&id, &name],
                )
                .await?;
            ("renamed", json!(current.name), json!(name))
        }
        UniverseChange::SignupPolicy { .. }
        | UniverseChange::RegistrationReview { .. }
        | UniverseChange::Access { .. }
        | UniverseChange::IssueInvitation { .. }
        | UniverseChange::RevokeInvitation { .. } => {
            access::apply_access(transaction, &current, change).await?
        }
        UniverseChange::Seed(seed) => {
            let seed = validate_seed(*seed)?;
            let has_planets = transaction
                .query_opt(
                    "SELECT 1 FROM planets WHERE universe_id = $1 LIMIT 1",
                    &[&id],
                )
                .await?
                .is_some();
            if has_planets {
                return Err(UniverseWriteError::Conflict(
                    "The seed is fixed once a universe has planets".to_string(),
                ));
            }
            transaction
                .execute(
                    "UPDATE universes SET seed = $2, updated_at = now() WHERE id = $1",
                    &[&id, &seed],
                )
                .await?;
            ("seed", json!(current.seed), json!(seed))
        }
        UniverseChange::Speed {
            speed,
            fleet_speed_multiplier_milli,
        } => {
            let speed = speed
                .map(validate_speed)
                .transpose()?
                .unwrap_or(current.speed);
            let fleet = fleet_speed_multiplier_milli
                .map(validate_fleet_speed_milli)
                .transpose()?
                .unwrap_or(current.fleet_speed_multiplier_milli);
            transaction
                .execute(
                    "UPDATE universes
                     SET speed = $2, fleet_speed_multiplier_milli = $3, updated_at = now()
                     WHERE id = $1",
                    &[&id, &speed, &fleet],
                )
                .await?;
            (
                "speed",
                json!({"speed": current.speed,
                       "fleetSpeedMultiplierMilli": current.fleet_speed_multiplier_milli}),
                json!({"speed": speed, "fleetSpeedMultiplierMilli": fleet}),
            )
        }
        UniverseChange::Registration(open) => {
            transaction
                .execute(
                    "UPDATE universes SET registration_open = $2, updated_at = now()
                     WHERE id = $1",
                    &[&id, open],
                )
                .await?;
            (
                "registration",
                json!(current.registration_open),
                json!(open),
            )
        }
        UniverseChange::Announcement(texts) => {
            let texts = validate_notice(texts.clone())?.map(|texts| json!(texts));
            transaction
                .execute(
                    "UPDATE universes SET announcement = $2, updated_at = now() WHERE id = $1",
                    &[&id, &texts],
                )
                .await?;
            ("announcement", json!(current.announcement), json!(texts))
        }
        UniverseChange::State { next, notice } => {
            if !current.state.can_become(*next) {
                return Err(UniverseWriteError::Conflict(format!(
                    "A universe that is {} cannot become {next}",
                    current.state
                )));
            }
            let notice = validate_notice(notice.clone())?
                .filter(|_| *next == UniverseState::Maintenance)
                .map(|texts| json!(texts));
            transaction
                .execute(
                    "UPDATE universes
                     SET state = $2, maintenance_notice = $3,
                         maintenance_started_at =
                             CASE WHEN $2 = 'maintenance' THEN now() END,
                         closed_at = CASE WHEN $2 = 'closed' THEN now() END,
                         updated_at = now()
                     WHERE id = $1",
                    &[&id, &next.as_str(), &notice],
                )
                .await?;
            (
                "state",
                json!({"state": current.state.as_str()}),
                json!({"state": next.as_str(), "notice": notice}),
            )
        }
    };
    record_change(transaction, id, action, actor, Some(before), Some(after)).await?;
    one_universe(transaction, id).await
}

fn state_of(row: &Row) -> Result<UniverseState, String> {
    let state = row.get::<_, &str>("state");
    UniverseState::parse(state).ok_or_else(|| format!("unknown universe state {state}"))
}

async fn universe_rows<C: GenericClient + Sync>(
    client: &C,
    id: Option<i64>,
) -> DbResult<Vec<UniverseRow>> {
    // Number 0 stands for the universes on other shards.
    let rows = client
        .query(
            "SELECT id, name, description, speed, registration_open AND season_access(id,0)<>'ended' AS registration_open, approval_required, signup_announcement, state, seed,
                    paid_boosts_policy(id) AS paid_boosts, season_details(id) AS season,
                    COALESCE((SELECT jsonb_object_agg(parameter_key, effective::jsonb)
                       FROM config_parameters AS p
                       CROSS JOIN LATERAL (SELECT COALESCE(active_event_rules(universes.id) ->> p.parameter_key, universes.game_settings ->> p.parameter_key,
                                                          p.current_value) AS effective) AS setting
                       WHERE p.parameter_key = ANY($2) AND p.is_public AND NOT p.is_secret
                         AND p.retired_at IS NULL
                         AND ((p.data_type = 'boolean' AND effective IN ('true', 'false'))
                           OR (p.data_type='json' AND p.parameter_key IN ('gameplay.multiplier_schedule','fleet.expedition_outcomes'))
                           OR (p.data_type = 'number' AND effective ~ '^-?(0|[1-9][0-9]{0,17})([.][0-9]{1,9})?$'))
                    ), '{}'::jsonb) AS public_rules,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at,
                    EXTRACT(EPOCH FROM launch_at)::BIGINT AS launch_at,
                    COALESCE(play_hours, 'null'::jsonb) AS play_hours,
                    universe_next_open_at(play_hours,statement_timestamp()) AS next_open_at,
                    (launch_at > statement_timestamp()) IS TRUE AS launch_pending,
                    preregistration_open, invitation_only, show_selector_when_single,
                    fleet_speed_multiplier_milli, announcement, maintenance_notice,
                    EXTRACT(EPOCH FROM maintenance_started_at)::BIGINT AS maintenance_started_at,
                    merged_into, landing_notice,
                    EXTRACT(EPOCH FROM landing_until)::BIGINT AS landing_until,
                    (SELECT COUNT(*) FROM users
                     WHERE users.universe_id = universes.id
                       AND users.privacy_erased_at IS NULL) AS player_count
             FROM universes
             WHERE id > 0 AND ($1::BIGINT IS NULL OR id = $1)
             ORDER BY id",
            &[&id, &REGISTRATION_RULES],
        )
        .await
        .map_err(|error| error.to_string())?;
    rows.iter()
        .map(|row| {
            Ok(UniverseRow {
                id: row.get("id"),
                name: row.get("name"),
                speed: row.get("speed"),
                approval_required: row.get("approval_required"),
                description: row.get("description"),
                signup_announcement: row.get("signup_announcement"),
                paid_boosts: row.get("paid_boosts"),
                public_rules: row.get("public_rules"),
                season: row.get("season"),
                registration_open: row.get("registration_open"),
                created_at: row.get("created_at"),
                launch_at: row.get("launch_at"),
                launch_pending: row.get("launch_pending"),
                play_hours: row.get("play_hours"),
                next_open_at: row.get("next_open_at"),
                preregistration_open: row.get("preregistration_open"),
                invitation_only: row.get("invitation_only"),
                show_selector_when_single: row.get("show_selector_when_single"),
                state: state_of(row)?,
                seed: row.get("seed"),
                fleet_speed_multiplier_milli: row.get("fleet_speed_multiplier_milli"),
                announcement: row.get("announcement"),
                maintenance_notice: row.get("maintenance_notice"),
                maintenance_started_at_unix: row.get("maintenance_started_at"),
                merged_into: row.get("merged_into"),
                landing_until_unix: row.get("landing_until"),
                landing_notice: row.get("landing_notice"),
                player_count: row.get("player_count"),
            })
        })
        .collect()
}

pub(crate) async fn one_universe(
    transaction: &Transaction<'_>,
    id: i64,
) -> Result<UniverseRow, UniverseWriteError> {
    universe_rows(transaction, Some(id))
        .await
        .map_err(UniverseWriteError::Database)?
        .pop()
        .ok_or(UniverseWriteError::NotFound)
}

pub(crate) async fn record_change(
    transaction: &Transaction<'_>,
    universe_id: i64,
    action: &str,
    actor: UniverseActor,
    before: Option<Value>,
    after: Option<Value>,
) -> Result<(), UniverseWriteError> {
    transaction
        .execute(
            "INSERT INTO universe_changes
                (universe_id, action, actor_user_id, actor_universe_id,
                 before_value, after_value)
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[
                &universe_id,
                &action,
                &Some(actor.user_id).filter(|id| *id != UniverseActor::HOST.user_id),
                &actor.universe_id,
                &before.map(Json),
                &after.map(Json),
            ],
        )
        .await?;
    Ok(())
}
