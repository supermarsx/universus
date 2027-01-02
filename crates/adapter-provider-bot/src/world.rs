//! What a computer player is like, and what it knows.

use std::collections::{BTreeMap, BTreeSet};

use game_economy::{Building, Cost, Technology, Unit};

/// Administrative limits on what a bot may do. Old configurations retain
/// ordinary play and can use earned badges and owned portraits. Spending,
/// alliances and daily rewards still require explicit opt-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct Capabilities {
    pub colonize: bool,
    pub attack: bool,
    pub expedition: bool,
    pub defend: bool,
    pub spy: bool,
    pub recycle: bool,
    pub trade: bool,
    pub daily: bool,
    pub badges: bool,
    pub avatar: bool,
    pub shop: bool,
    pub alliance_create: bool,
    pub alliance_join: bool,
    pub daily_shop_budget: i64,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            colonize: true,
            attack: true,
            expedition: true,
            defend: true,
            spy: true,
            recycle: true,
            trade: true,
            daily: false,
            badges: true,
            avatar: true,
            shop: false,
            alliance_create: false,
            alliance_join: false,
            daily_shop_budget: 0,
        }
    }
}

/// Metal, crystal and deuterium.
pub type Amounts = [i64; 3];

/// What a unit of metal, crystal and deuterium is worth, at 3 : 2 : 1.
pub const WORTH: Amounts = [2, 3, 6];

pub fn worth(amounts: &Amounts) -> i64 {
    amounts.iter().zip(WORTH).fold(0, |sum, (amount, worth)| {
        sum.saturating_add(amount.saturating_mul(worth))
    })
}

pub fn amounts(cost: &Cost) -> Amounts {
    [cost.metal, cost.crystal, cost.deuterium]
}

/// How a bot prefers to play (BOT-002).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Personality {
    Aggressive,
    Defensive,
    Trader,
    Explorer,
    Miner,
    Balanced,
}

impl Personality {
    pub const ALL: [Self; 6] = [
        Self::Aggressive,
        Self::Defensive,
        Self::Trader,
        Self::Explorer,
        Self::Miner,
        Self::Balanced,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aggressive => "aggressive",
            Self::Defensive => "defensive",
            Self::Trader => "trader",
            Self::Explorer => "explorer",
            Self::Miner => "miner",
            Self::Balanced => "balanced",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.as_str() == name)
    }

    /// Whether this one attacks other players at all.
    pub const fn raids(self) -> bool {
        matches!(self, Self::Aggressive | Self::Balanced)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    pub personality: Personality,
    /// 1 (makes many mistakes) to 10.
    pub difficulty: u8,
    pub seed: i64,
}

pub const DAY_SECONDS: i64 = 24 * 60 * 60;

/// When a bot is awake (UTC), and how much it does then (BOT-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub active_from_hour: u8,
    /// 24 is always.
    pub active_hours: u8,
    pub actions_per_hour: u16,
}

impl Schedule {
    pub fn is_active(&self, second_of_day: i64) -> bool {
        self.seconds_since_waking(second_of_day) < i64::from(self.active_hours) * 3_600
    }

    fn seconds_since_waking(&self, second_of_day: i64) -> i64 {
        (second_of_day - i64::from(self.active_from_hour) * 3_600).rem_euclid(DAY_SECONDS)
    }

    /// Time until the next turn: about an even share of the hour, or the next
    /// waking hour.
    pub fn seconds_to_next_turn(&self, second_of_day: i64, seed: i64, turn: i64) -> i64 {
        let share = 3_600 / i64::from(self.actions_per_hour.max(1));
        // Between three and five quarters of the share, the even share on
        // average, so that bots do not all move at once.
        let pause = (share * 3 / 4 + dice(seed, turn, 1) as i64 % (share / 2 + 1)).max(1);
        if self.is_active(second_of_day) && self.is_active(second_of_day + pause) {
            return pause;
        }
        let waking = DAY_SECONDS - self.seconds_since_waking(second_of_day);
        waking + dice(seed, turn, 2) as i64 % share.max(1)
    }
}

/// A number that depends on nothing but its arguments (SplitMix64). It has 31
/// bits, so that it fits every signed type.
pub(crate) fn dice(seed: i64, turn: i64, use_: u64) -> u32 {
    let mut value = (seed as u64)
        .wrapping_add((turn as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(use_.wrapping_mul(0xD1B5_4A32_D192_ED03));
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((value ^ (value >> 31)) >> 33) as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
}

/// Something that can be ordered now: its prerequisites are met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer<T> {
    pub item: T,
    /// Next level, or one unit.
    pub cost: Cost,
}

#[derive(Debug, Clone)]
pub struct Planet {
    pub id: i32,
    pub place: Place,
    pub stock: Amounts,
    pub capacity: Amounts,
    pub per_hour: Amounts,
    /// Surplus, or below zero what is missing.
    pub energy: i64,
    pub max_temperature: i32,
    pub levels: BTreeMap<Building, i32>,
    /// Ships and defences standing here.
    pub units: BTreeMap<Unit, i64>,
    /// Buildings under construction or waiting.
    pub building: Vec<Building>,
    /// Units ordered and not yet delivered.
    pub producing: BTreeMap<Unit, i64>,
    pub buildings: Vec<Offer<Building>>,
    /// Only on the planet that research runs on.
    pub research: Vec<Offer<Technology>>,
    pub shipyard: Vec<Offer<Unit>>,
    /// Seconds until the next hostile fleet arrives, if one is on its way.
    pub attack_in: Option<i64>,
}

impl Planet {
    pub fn level(&self, building: Building) -> i32 {
        self.levels.get(&building).copied().unwrap_or(0)
    }

    pub fn count(&self, unit: Unit) -> i64 {
        self.units.get(&unit).copied().unwrap_or(0)
    }
}

/// An own fleet in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fleet {
    pub mission: String,
    pub target: Place,
    pub ships: BTreeMap<Unit, i64>,
}

/// The planet of another player that this bot may attack by every rule that it
/// can know.
#[derive(Debug, Clone)]
pub struct Target {
    pub place: Place,
    pub report: Option<Report>,
}

/// The newest espionage report on a planet. Units that the probes did not see
/// are `None`, not empty.
#[derive(Debug, Clone)]
pub struct Report {
    pub age_seconds: i64,
    pub stock: Amounts,
    pub ships: Option<BTreeMap<Unit, i64>>,
    pub defences: Option<BTreeMap<Unit, i64>>,
}

/// A trade that another player offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketOffer {
    pub id: i64,
    /// Index into [`Amounts`].
    pub gives: usize,
    pub gives_amount: i64,
    pub wants: usize,
    pub wants_amount: i64,
}

#[derive(Debug, Clone, Default)]
pub struct PairHistory {
    pub supply: i64,
    pub demand: i64,
    pub open_count: i64,
    pub ask_milli: Option<i64>,
    pub recent_trades: i64,
    pub previous_trades: i64,
    pub recent_price_milli: Option<i64>,
    pub previous_price_milli: Option<i64>,
    pub own_sales: i64,
    pub own_expired: i64,
    pub own_cancelled: i64,
    pub fee_percent_milli: i64,
    pub ratio_factor_milli: i64,
}

#[derive(Debug, Clone)]
pub struct StandingOffer {
    pub planet_id: i32,
    pub terms: MarketOffer,
    pub age: i64,
    pub since_change: i64,
    pub remaining: i64,
    pub fee: i64,
    pub reserved: i64,
}

#[derive(Debug, Clone, Default)]
pub struct World {
    /// In the order of their ids; the first is the home planet.
    pub planets: Vec<Planet>,
    pub technologies: BTreeMap<Technology, i32>,
    pub researching: bool,
    pub fleets: Vec<Fleet>,
    pub free_fleet_slots: i64,
    pub free_expedition_slots: i64,
    pub free_colony_slots: i64,
    pub targets: Vec<Target>,
    /// Debris fields nearby with their metal and crystal.
    pub debris: Vec<(Place, i64)>,
    pub empty_places: Vec<Place>,
    /// Last position of a system, where expeditions fly to.
    pub expedition_position: i32,
    pub market: Vec<MarketOffer>,
    pub own_listings: i64,
    pub standing: Vec<StandingOffer>,
    pub market_history: BTreeMap<(usize, usize), PairHistory>,
    /// Fuel for (origin, offer), with 0 for typical and -1 for reserve per large cargo.
    pub market_fuel: BTreeMap<(i32, i64), i64>,
    /// Seconds an expedition stays.
    pub expedition_hold_seconds: i64,
    pub max_units_per_order: i64,
    /// Orders that the game refused lately, as [`crate::Action::key`].
    pub avoid: BTreeSet<String>,
}

impl World {
    pub fn technology(&self, technology: Technology) -> i32 {
        self.technologies.get(&technology).copied().unwrap_or(0)
    }
}
