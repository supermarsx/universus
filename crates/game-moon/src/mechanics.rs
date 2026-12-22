//! Moon rules as written in `specification/spec-moon-mechanics.md`.
//!
//! Section numbers below refer to that file. Every number an operator may tune
//! (section 14) is a field of [`MoonRules`], whose defaults are the
//! specification's. All rolls come from a caller-supplied seed, so a battle
//! resolved twice gives the same result.

use std::fmt;

use game_economy::{
    missing_requirements, Building, Cost, Location, Requirement, RulesError, Technology, Unit,
    UnitClass,
};
use serde::{Deserialize, Serialize};

/// The tuning knobs of section 14.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MoonRules {
    /// Debris (metal + crystal) per percent of moon chance.
    pub chance_unit: i64,
    pub chance_cap_percent: i32,
    pub base_diameter: i32,
    pub diameter_per_percent: i32,
    pub diameter_jitter: i32,
    pub min_diameter: i32,
    pub max_diameter: i32,
    pub base_fields: i32,
    /// Fields each lunar base level adds, before it takes one itself.
    pub fields_per_lunar_base: i32,
    pub max_lunar_base: i32,
    pub scan_cost_deuterium: i64,
    pub scan_cooldown_seconds: i64,
    pub jump_gate_cooldown_seconds: i64,
    /// Coefficient A of section 6.
    pub destroy_factor: f64,
    /// Coefficient B of section 6.
    pub deathstar_loss_factor: f64,
}

impl Default for MoonRules {
    fn default() -> Self {
        Self {
            chance_unit: 100_000,
            chance_cap_percent: 20,
            base_diameter: 2_000,
            diameter_per_percent: 250,
            diameter_jitter: 200,
            min_diameter: 2_000,
            max_diameter: 12_000,
            base_fields: 1,
            fields_per_lunar_base: 3,
            max_lunar_base: 10,
            scan_cost_deuterium: 5_000,
            scan_cooldown_seconds: 3,
            jump_gate_cooldown_seconds: 3_600,
            destroy_factor: 1.0,
            deathstar_loss_factor: 1.0,
        }
    }
}

/// SplitMix64. The older code in this crate cuts the seed to 32 bits.
struct Rolls(u64);

impl Rolls {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1), with 53 bits.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// True with a chance of `percent`. 0 never happens and 100 always does.
    fn percent(&mut self, percent: f64) -> bool {
        self.unit() * 100.0 < percent
    }
}

// --- Creation (section 2) ---------------------------------------------------

/// A moon that a battle has just created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewMoon {
    pub diameter: i32,
    /// Fields at creation, before any lunar base.
    pub fields: i32,
}

/// Whole-percent chance that this much debris forms a moon.
pub fn moon_chance_percent(debris_metal: i64, debris_crystal: i64, rules: &MoonRules) -> i32 {
    let debris = debris_metal.max(0).saturating_add(debris_crystal.max(0));
    let percent = debris / rules.chance_unit.max(1);
    percent.min(i64::from(rules.chance_cap_percent.clamp(0, 100))) as i32
}

/// Smallest and largest diameter possible at a given chance.
pub fn diameter_range(chance_percent: i32, rules: &MoonRules) -> (i32, i32) {
    let centre = i64::from(rules.base_diameter)
        + i64::from(rules.diameter_per_percent) * i64::from(chance_percent);
    let jitter = i64::from(rules.diameter_jitter.max(0));
    let low = i64::from(rules.min_diameter);
    let high = i64::from(rules.max_diameter).max(low);
    (
        (centre - jitter).clamp(low, high) as i32,
        (centre + jitter).clamp(low, high) as i32,
    )
}

/// One roll per battle: whether the debris forms a moon, and how large.
pub fn roll_moon(
    debris_metal: i64,
    debris_crystal: i64,
    seed: u64,
    rules: &MoonRules,
) -> Option<NewMoon> {
    let chance = moon_chance_percent(debris_metal, debris_crystal, rules);
    let mut rolls = Rolls(seed);
    if !rolls.percent(f64::from(chance)) {
        return None;
    }
    // The jitter is rolled before clamping, as in the specification's formula.
    let centre =
        f64::from(rules.base_diameter) + f64::from(rules.diameter_per_percent) * f64::from(chance);
    let jitter = f64::from(rules.diameter_jitter.max(0));
    let offset = (rolls.unit() * (2.0 * jitter + 1.0)).floor() - jitter;
    let low = f64::from(rules.min_diameter);
    let high = f64::from(rules.max_diameter).max(low);
    Some(NewMoon {
        diameter: (centre + offset).clamp(low, high) as i32,
        fields: moon_fields(0, 0, rules).total,
    })
}

// --- Fields and buildings (sections 2.1 and 4) --------------------------------

/// Building space on a moon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoonFields {
    pub total: i32,
    pub used: i32,
}

impl MoonFields {
    pub const fn free(self) -> i32 {
        let free = self.total - self.used;
        if free > 0 {
            free
        } else {
            0
        }
    }
}

/// `used` is the sum of all building levels on the moon, lunar base included.
/// Diameter does not matter: the specification grants fields only through the
/// lunar base.
pub fn moon_fields(lunar_base_level: i32, used: i32, rules: &MoonRules) -> MoonFields {
    MoonFields {
        total: rules.base_fields.saturating_add(
            rules
                .fields_per_lunar_base
                .saturating_mul(lunar_base_level.max(0)),
        ),
        used,
    }
}

/// Why a building cannot be started on a moon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoonBuildError {
    /// Mines, power plants, silos and the like (section 3 and 4.6, D10).
    NotOnMoons(Building),
    MaxLevel(i32),
    NoFreeField(MoonFields),
    Missing(Vec<Requirement>),
    Rules(RulesError),
}

impl fmt::Display for MoonBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOnMoons(building) => write!(f, "{building} cannot be built on a moon"),
            Self::MaxLevel(level) => write!(f, "maximum level {level} reached"),
            Self::NoFreeField(fields) => {
                write!(
                    f,
                    "no free field ({} of {} used)",
                    fields.used, fields.total
                )
            }
            Self::Missing(requirements) => {
                f.write_str("missing prerequisite: ")?;
                for (index, requirement) in requirements.iter().enumerate() {
                    if index > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{requirement}")?;
                }
                Ok(())
            }
            Self::Rules(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for MoonBuildError {}

/// Level and price of the next upgrade of `building`, if the moon allows it.
///
/// `building_level` gives this moon's own levels, not the planet's. If an order
/// is already queued, count it as built, so that its field is taken.
pub fn next_moon_building(
    building: Building,
    building_level: impl Fn(Building) -> i32,
    technology_level: impl Fn(Technology) -> i32,
    rules: &MoonRules,
) -> Result<(i32, Cost), MoonBuildError> {
    if !building.allowed_on(Location::Moon) {
        return Err(MoonBuildError::NotOnMoons(building));
    }
    let level = building_level(building).max(0).saturating_add(1);
    if building == Building::LunarBase && level > rules.max_lunar_base {
        return Err(MoonBuildError::MaxLevel(rules.max_lunar_base));
    }
    let used = Building::ALL
        .iter()
        .filter(|building| building.allowed_on(Location::Moon))
        .map(|building| building_level(*building).max(0))
        .fold(0_i32, i32::saturating_add);
    let fields = moon_fields(building_level(Building::LunarBase), used, rules);
    if fields.free() == 0 {
        return Err(MoonBuildError::NoFreeField(fields));
    }
    let missing = missing_requirements(building.requirements(), &building_level, technology_level);
    if !missing.is_empty() {
        return Err(MoonBuildError::Missing(missing));
    }
    let cost = building.cost(level).map_err(MoonBuildError::Rules)?;
    Ok((level, cost))
}

// --- Sensor phalanx (sections 4.2 and 5) --------------------------------------

/// One end of a flight, as far as the phalanx is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegEnd {
    Planet,
    Moon,
    /// Debris fields, empty coordinates and the expedition slot.
    Other,
}

/// Systems covered on each side, or `None` without a phalanx. Level 1 covers
/// only its own system, as the specification's formula gives; OGame gives it 1.
pub fn phalanx_reach(level: i32) -> Option<i32> {
    (level >= 1).then(|| level.saturating_mul(level) - 1)
}

/// Whether a phalanx covers a `(galaxy, system)`. Other galaxies never are.
pub fn phalanx_covers(level: i32, moon: (i32, i32), target: (i32, i32)) -> bool {
    phalanx_reach(level)
        .is_some_and(|reach| moon.0 == target.0 && moon.1.abs_diff(target.1) <= reach as u32)
}

/// Only legs between two planets can be scanned. Judge outbound and return legs
/// alike: a flight that touches a moon at either end is hidden both ways.
pub fn phalanx_sees(origin: LegEnd, destination: LegEnd) -> bool {
    origin == LegEnd::Planet && destination == LegEnd::Planet
}

/// Seconds until the phalanx may scan again.
pub fn scan_wait_seconds(last_scan_at: Option<i64>, now: i64, rules: &MoonRules) -> i64 {
    cooldown_left(last_scan_at, now, rules.scan_cooldown_seconds)
}

// --- Jump gate (section 4.3) ----------------------------------------------------

/// One gate of a jump, as stored by the server. Times are Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gate {
    pub moon_id: i64,
    pub owner_id: i64,
    pub level: i32,
    pub last_used_at: Option<i64>,
}

/// Why a jump is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumpError {
    SameMoon,
    NotOwned,
    NoGate {
        moon_id: i64,
    },
    CoolingDown {
        moon_id: i64,
        seconds: i64,
    },
    NoShips,
    /// Defences, satellites, unknown names or amounts below 1.
    CannotJump(String),
}

impl fmt::Display for JumpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SameMoon => f.write_str("a gate cannot jump to itself"),
            Self::NotOwned => f.write_str("both moons must belong to the same player"),
            Self::NoGate { moon_id } => write!(f, "moon {moon_id} has no jump gate"),
            Self::CoolingDown { moon_id, seconds } => {
                write!(f, "gate on moon {moon_id} is ready in {seconds} s")
            }
            Self::NoShips => f.write_str("no ships selected"),
            Self::CannotJump(name) => write!(f, "{name} cannot use a jump gate"),
        }
    }
}

impl std::error::Error for JumpError {}

/// Seconds until a gate is ready. 0 means ready.
pub fn gate_wait_seconds(gate: &Gate, now: i64, rules: &MoonRules) -> i64 {
    cooldown_left(gate.last_used_at, now, rules.jump_gate_cooldown_seconds)
}

/// Check a jump. If it is allowed, the caller moves the ships and nothing else
/// (resources stay behind, no fuel is used) and sets both gates' last use.
pub fn check_jump<'a>(
    from: &Gate,
    to: &Gate,
    ships: impl IntoIterator<Item = (&'a str, i64)>,
    now: i64,
    rules: &MoonRules,
) -> Result<(), JumpError> {
    if from.moon_id == to.moon_id {
        return Err(JumpError::SameMoon);
    }
    if from.owner_id != to.owner_id {
        return Err(JumpError::NotOwned);
    }
    for gate in [from, to] {
        if gate.level < 1 {
            return Err(JumpError::NoGate {
                moon_id: gate.moon_id,
            });
        }
        let seconds = gate_wait_seconds(gate, now, rules);
        if seconds > 0 {
            return Err(JumpError::CoolingDown {
                moon_id: gate.moon_id,
                seconds,
            });
        }
    }
    let mut any = false;
    for (name, count) in ships {
        let can_jump = Unit::parse(name).is_ok_and(|unit| {
            unit.class() == UnitClass::Ship && unit.spec().is_mobile() && count > 0
        });
        if !can_jump {
            return Err(JumpError::CannotJump(name.to_string()));
        }
        any = true;
    }
    if any {
        Ok(())
    } else {
        Err(JumpError::NoShips)
    }
}

fn cooldown_left(last: Option<i64>, now: i64, cooldown: i64) -> i64 {
    last.map_or(0, |last| {
        last.saturating_add(cooldown).saturating_sub(now).max(0)
    })
}

// --- Destruction (section 6) -----------------------------------------------------

/// Result of a destruction attempt by the deathstars that survived the battle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestructionOutcome {
    pub moon_destroyed: bool,
    /// Always 0 when the moon was destroyed.
    pub deathstars_lost: i64,
    pub destroy_chance_percent: f64,
    /// Chance for each deathstar, applied only after a failure.
    pub loss_chance_percent: f64,
}

/// Percent chance that `deathstars` destroy a moon: `A * (100 - sqrt(d)) *
/// sqrt(n)`. The specification divides by 100 once more, which would leave a
/// single deathstar 0.37% instead of 36.8% against 4,000 km (D6).
pub fn destroy_chance_percent(deathstars: i64, diameter: i32, rules: &MoonRules) -> f64 {
    if deathstars < 1 {
        return 0.0;
    }
    let resistance = (100.0 - f64::from(diameter.max(0)).sqrt()).max(0.0);
    (rules.destroy_factor * resistance * (deathstars as f64).sqrt()).clamp(0.0, 100.0)
}

/// Percent chance that each deathstar is lost after a failure: `B * sqrt(d) /
/// 2`. The number of deathstars does not matter.
pub fn deathstar_loss_percent(diameter: i32, rules: &MoonRules) -> f64 {
    (rules.deathstar_loss_factor * f64::from(diameter.max(0)).sqrt() / 2.0).clamp(0.0, 100.0)
}

/// Fleets above this size have their losses drawn from the normal curve that
/// the individual rolls would follow, so that no fleet can stall the server.
const MAX_SINGLE_ROLLS: i64 = 1_000_000;

/// Resolve one attempt. Without deathstars nothing happens.
pub fn resolve_destruction(
    deathstars: i64,
    diameter: i32,
    seed: u64,
    rules: &MoonRules,
) -> DestructionOutcome {
    let deathstars = deathstars.max(0);
    let destroy_chance = destroy_chance_percent(deathstars, diameter, rules);
    let loss_chance = deathstar_loss_percent(diameter, rules);
    let mut rolls = Rolls(seed);
    let moon_destroyed = rolls.percent(destroy_chance);
    let deathstars_lost = if moon_destroyed {
        0
    } else if deathstars <= MAX_SINGLE_ROLLS {
        (0..deathstars)
            .filter(|_| rolls.percent(loss_chance))
            .count() as i64
    } else {
        let (n, p) = (deathstars as f64, loss_chance / 100.0);
        // Twelve uniforms minus 6 have mean 0 and variance 1. Unlike the
        // logarithm-based methods, this gives the same bits everywhere.
        let deviate = (0..12).map(|_| rolls.unit()).sum::<f64>() - 6.0;
        (n * p + deviate * (n * p * (1.0 - p)).sqrt())
            .round()
            .clamp(0.0, n) as i64
    };
    DestructionOutcome {
        moon_destroyed,
        deathstars_lost,
        destroy_chance_percent: destroy_chance,
        loss_chance_percent: loss_chance,
    }
}

#[cfg(test)]
mod tests {
    use super::Rolls;

    /// Published SplitMix64 output for seed 1234567.
    #[test]
    fn generator_matches_its_reference_vector() {
        let mut rolls = Rolls(1_234_567);
        assert_eq!(rolls.next_u64(), 6_457_827_717_110_365_317);
        assert_eq!(rolls.next_u64(), 3_203_168_211_198_807_973);
        assert_eq!(rolls.next_u64(), 9_817_491_932_198_370_423);
    }
}
