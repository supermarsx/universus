//! Gameplay types and the id and error helpers its modules share.

use std::collections::BTreeMap;

use tokio_postgres::error::SqlState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayResourcesRow {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub energy: i64,
    pub dark_matter: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameplayEnergySources {
    pub solar_plant: i64,
    pub solar_satellite: i64,
    pub fusion_reactor: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GameplayResourceProjectionRow {
    /// Operating percentages for each mine and energy source on this planet.
    pub percentages: BTreeMap<String, i32>,
    /// Includes the base income.
    pub metal_per_hour: i64,
    /// Includes the base income.
    pub crystal_per_hour: i64,
    pub base_metal_per_hour: i64,
    pub base_crystal_per_hour: i64,
    /// Signed net change after fusion fuel consumption.
    pub deuterium_per_hour: i64,
    pub deuterium_gross_per_hour: i64,
    pub fusion_fuel_per_hour: i64,
    pub metal_storage: i64,
    pub crystal_storage: i64,
    pub deuterium_storage: i64,
    pub energy_supply: i64,
    pub energy_sources: GameplayEnergySources,
    pub energy_demand: i64,
    /// Signed surplus (positive) or deficit (negative).
    pub energy_net: i64,
    pub production_factor: f64,
    /// What the mines would make more with enough energy (ECO-013), unrounded.
    pub lost_to_energy: ExactResources,
    pub fusion_online: bool,
    /// Nothing is produced or consumed; every rate is 0.
    pub on_vacation: bool,
    /// The most one attack takes of a stock (CMB-010), before what a booster protects.
    pub loot_fraction: Option<f64>,
    pub forecast: ResourceForecast,
}

/// How a stock goes on from now if nothing changes, unrounded (ECO-010). Every
/// amount grows by its rate up to the storage, or falls to nothing.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceForecast {
    pub stock: ExactResources,
    pub per_hour: ExactResources,
    /// The rates once the fusion reactor has burned the last deuterium. `None`
    /// while the deuterium does not run down.
    pub drained_per_hour: Option<ExactResources>,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct ExactResources {
    pub metal: f64,
    pub crystal: f64,
    pub deuterium: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayPlanetRow {
    pub id: String,
    pub user_id: String,
    pub universe_id: i64,
    pub name: String,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    /// Highest temperature, which the production formulas use.
    pub temperature: i32,
    pub temperature_min: i32,
    /// Building fields before terraformers.
    pub fields_base: i32,
    pub diameter: i32,
    /// Picture family, a key of `game_planet_visuals::GlobeFamily`.
    pub planet_type: String,
    /// Archetype key of `game-planet-visuals`.
    pub visual_archetype: String,
    pub visual_seed: i64,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub energy: i64,
    pub buildings: BTreeMap<String, i32>,
    pub ships: BTreeMap<String, i64>,
    pub defences: BTreeMap<String, i64>,
    pub missiles: BTreeMap<String, i64>,
}

/// Fields a terraformer level adds, before the one it uses.
pub const FIELDS_PER_TERRAFORMER: i32 = 5;

impl GameplayPlanetRow {
    /// Each building level uses one field.
    pub fn used_fields(&self) -> i32 {
        self.buildings.values().sum()
    }

    pub fn total_fields(&self) -> i32 {
        let terraformer = self.buildings.get("terraformer").copied().unwrap_or(0);
        total_fields(self.fields_base, terraformer)
    }
}

pub(crate) fn total_fields(fields_base: i32, terraformer: i32) -> i32 {
    fields_base.saturating_add(terraformer.saturating_mul(FIELDS_PER_TERRAFORMER))
}

/// Whether one more level of `building` fits on a planet. A terraformer brings
/// its own fields, so it can still be built on a full planet.
///
/// `open` holds the levels in the building queue. They count as used, but a
/// terraformer in the queue gives room only to further terraformers.
pub fn building_fits(used: i32, total: i32, open: &BTreeMap<String, i32>, building: &str) -> bool {
    let queued = open.values().sum::<i32>();
    let extra = if building == "terraformer" {
        (open.get(building).copied().unwrap_or(0) + 1) * FIELDS_PER_TERRAFORMER
    } else {
        0
    };
    i64::from(used) + i64::from(queued) < i64::from(total) + i64::from(extra)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayResearchRow {
    pub user_id: String,
    pub levels: BTreeMap<String, i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayScoreRow {
    pub user_id: String,
    pub total_score: i64,
    pub economy_score: i64,
    pub research_score: i64,
    pub military_score: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayProfileMetaRow {
    /// Among the players of the same universe; `None` for who is not ranked.
    pub rank: Option<i64>,
    pub alliance_tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GameplayQueueRow {
    pub id: String,
    pub planet_id: String,
    pub item_type: String,
    pub target_level: Option<i32>,
    /// Only a demolition can have a target of level zero.
    pub is_demolition: bool,
    pub quantity: Option<i64>,
    /// Units already on the planet; `None` for buildings and research.
    pub delivered: Option<i64>,
    pub next_unit_in_seconds: Option<i64>,
    /// For a waiting unit order this includes the orders before it.
    pub finishes_in_seconds: i64,
    pub status: String,
}

/// What a cancelled order returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayCancelledOrder {
    pub id: String,
    pub planet_id: String,
    /// Set if the order was for the moon of that planet.
    pub moon_id: Option<String>,
    pub item_type: String,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    /// Units finished before the cancellation. They stay on the planet.
    pub delivered: Option<i64>,
}

/// An order that could not be completed, for staff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayFailedOrder {
    pub kind: GameplayCompletionKind,
    pub is_demolition: bool,
    pub id: String,
    pub user_id: String,
    pub planet_id: String,
    /// Set if the order was for the moon of that planet.
    pub moon_id: Option<String>,
    pub item_type: String,
    pub target_level: Option<i32>,
    pub quantity: Option<i64>,
    pub delivered: Option<i64>,
    pub reason: String,
    /// The cost of what was not delivered.
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    /// False while the cost still has to be returned; that is retried.
    pub refunded: bool,
}

/// An order that is still open although completing or starting it went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameplayDelayedOrder {
    pub kind: GameplayCompletionKind,
    pub is_demolition: bool,
    pub id: String,
    pub user_id: String,
    pub planet_id: String,
    /// Set if the order is for the moon of that planet.
    pub moon_id: Option<String>,
    pub item_type: String,
    /// Tries to complete it so far. 0 if it could not start.
    pub attempts: i32,
    pub next_attempt_at_unix: Option<i64>,
    pub reason: String,
}

/// A fully priced queue request produced by the game-domain/economy layer.
/// The repository revalidates ownership, current level, affordability, and
/// the single-active-queue invariant atomically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayQueueInput {
    pub user_id: String,
    pub planet_id: String,
    pub item_type: String,
    pub target_level: Option<i32>,
    pub quantity: Option<i64>,
    /// Trusted server-side callers must derive these costs and the duration
    /// from canonical game-domain/game-economy definitions. The repository
    /// validates structural invariants and non-negativity, but deliberately
    /// does not duplicate economic formulas and must never receive raw client
    /// prices.
    pub metal_cost: i64,
    pub crystal_cost: i64,
    pub deuterium_cost: i64,
    /// Energy is a capacity requirement and is not deducted.
    pub energy_required: i64,
    pub duration_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameplayWriteError {
    NotFound,
    UniverseFull,
    QueueBusy,
    InsufficientResources,
    StaleState,
    Invalid(String),
    /// Refused because of something else that is under way.
    Conflict(String),
    /// A serialization failure, deadlock or lock timeout aborted the whole transaction.
    /// No resources or queue state committed, so the operation may be retried.
    Retryable(String),
    Database(String),
}

impl GameplayWriteError {
    /// Callers may safely retry only errors for which the complete transaction
    /// was rolled back. Invalid domain state and a full universe are terminal.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameplayCompletionKind {
    Building,
    Research,
    /// Ships, defences and missiles.
    Shipyard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayCompletion {
    pub kind: GameplayCompletionKind,
    pub is_demolition: bool,
    pub queue_id: String,
    pub user_id: String,
    /// For an order on a moon, the planet below it.
    pub planet_id: String,
    pub item_type: String,
    pub target_level: Option<i32>,
    pub quantity: Option<i64>,
    /// Points gained with this step. Units delivered earlier in the same order
    /// have already given theirs.
    pub score_delta: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameplayProcessResult {
    pub buildings: usize,
    pub research: usize,
    /// Finished orders of ships, defences or missiles.
    pub ships: usize,
    pub failed: usize,
    /// Durable completion facts committed in the same transaction as the
    /// inventory and score changes. Workers can publish these after commit;
    /// replaying the worker cannot apply the queue twice.
    pub completions: Vec<GameplayCompletion>,
}

/// The server's message. `Display` of the driver's error leaves it out.
pub(crate) fn describe_db_error(error: &tokio_postgres::Error) -> String {
    match error.as_db_error() {
        Some(cause) => format!("{} ({})", cause.message(), cause.code().code()),
        None => error.to_string(),
    }
}

pub(crate) fn map_write_db_error(error: tokio_postgres::Error) -> GameplayWriteError {
    if is_retryable_transaction_error(&error) {
        GameplayWriteError::Retryable(describe_db_error(&error))
    } else {
        GameplayWriteError::Database(describe_db_error(&error))
    }
}

fn is_retryable_transaction_error(error: &tokio_postgres::Error) -> bool {
    matches!(
        error.code(),
        Some(
            &SqlState::T_R_DEADLOCK_DETECTED
                | &SqlState::T_R_SERIALIZATION_FAILURE
                | &SqlState::LOCK_NOT_AVAILABLE
        )
    )
}

pub(crate) fn parse_optional_id(value: &str) -> Option<i32> {
    value.parse::<i32>().ok()
}

pub(crate) fn parse_id(value: &str) -> Result<i32, GameplayWriteError> {
    value
        .parse::<i32>()
        .map_err(|_| GameplayWriteError::NotFound)
}

pub(crate) fn lookup_column(
    entries: &[(&'static str, &'static str)],
    item_type: &str,
) -> Option<&'static str> {
    entries
        .iter()
        .find_map(|(name, column)| (*name == item_type).then_some(*column))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_planet_takes_only_a_terraformer() {
        let open = |entries: &[(&str, i32)]| {
            entries
                .iter()
                .map(|(key, count)| (key.to_string(), *count))
                .collect::<BTreeMap<_, _>>()
        };
        assert!(building_fits(162, 163, &open(&[]), "metal_mine"));
        assert!(!building_fits(
            162,
            163,
            &open(&[("shipyard", 1)]),
            "metal_mine"
        ));
        assert!(!building_fits(163, 163, &open(&[]), "metal_mine"));
        assert!(building_fits(163, 163, &open(&[]), "terraformer"));
        let queued = open(&[("terraformer", 1)]);
        assert!(!building_fits(163, 163, &queued, "metal_mine"));
        assert!(building_fits(163, 163, &queued, "terraformer"));
        // The level uses one of the five fields it brings.
        assert!(building_fits(
            164,
            total_fields(163, 1),
            &open(&[]),
            "metal_mine"
        ));
    }

    #[test]
    fn retry_contract_only_marks_rolled_back_transaction_conflicts() {
        assert!(GameplayWriteError::Retryable("serialization".to_string()).is_retryable());
        assert!(!GameplayWriteError::UniverseFull.is_retryable());
        assert!(!GameplayWriteError::InsufficientResources.is_retryable());
    }
}
