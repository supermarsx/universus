//! The original one-attacker, one-defender interface, kept for its existing
//! callers. New code should use [`crate::resolve_battle`].
//!
//! Everything here is an adapter over the same engine. The older functions
//! cannot return an error, so they **panic** on an unknown unit or an
//! impossible technology level; each has a `try_` variant that returns the
//! error instead. Counts of zero or less are ignored, as they always were.

use std::collections::HashMap;

use game_economy::{Unit, UnitClass};
use game_fleet::ships::{self, ShipDef};
use serde::{Deserialize, Serialize};

use crate::battle::{
    basis_points, outcome, share_loot, strength, BattleOutcome, CombatError, PlanetStock,
    MAX_ROUNDS, MAX_TECHNOLOGY_LEVEL,
};
use crate::engine::{self, Fight, Group, Limits, SideLog};
use crate::rng::BattleRng;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Input parameters for a combat simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CombatInput {
    pub attacker_ships: HashMap<String, i32>,
    pub defender_ships: HashMap<String, i32>,
    pub defender_defenses: HashMap<String, i32>,
    pub attacker_tech: HashMap<String, i32>,
    pub defender_tech: HashMap<String, i32>,
    pub planet_metal: i64,
    pub planet_crystal: i64,
    pub planet_deuterium: i64,
    pub seed: String,
    pub universe: String,
    /// Explicit maximum round count. `None`, 0 or less falls back to the OGame
    /// default of 6 rounds; more than [`crate::MAX_ROUNDS`] is cut to that.
    pub max_rounds: Option<i32>,
}

/// Outcome of a combat simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CombatResult {
    /// One of `"attacker"`, `"defender"`, or `"draw"`.
    pub winner: String,
    pub rounds: Vec<RoundResult>,
    pub attacker_losses: HashMap<String, i32>,
    pub defender_losses: HashMap<String, i32>,
    pub loot: Loot,
    pub debris: Debris,
}

/// Stats for a single combat round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundResult {
    pub round_number: i32,
    pub attacker_shots: i32,
    pub defender_shots: i32,
    pub attacker_destroyed: i32,
    pub defender_destroyed: i32,
    pub attacker_remaining: i32,
    pub defender_remaining: i32,
}

/// Resources looted by the attacker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loot {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

/// Debris field created from destroyed ships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Debris {
    pub metal: i64,
    pub crystal: i64,
}

/// Full combat report suitable for delivery to players.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombatReport {
    pub attacker_initial: HashMap<String, i32>,
    pub defender_initial: HashMap<String, i32>,
    pub attacker_tech_levels: TechLevels,
    pub defender_tech_levels: TechLevels,
    pub rounds: Vec<RoundDetail>,
    pub result: CombatResult,
    pub defense_rebuilt: HashMap<String, i32>,
}

/// Technology levels that affect combat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TechLevels {
    pub weapons: i32,
    pub shielding: i32,
    pub armor: i32,
}

/// Detailed per-round information for a combat report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoundDetail {
    pub round_number: i32,
    pub attacker_forces: HashMap<String, UnitRoundStats>,
    pub defender_forces: HashMap<String, UnitRoundStats>,
}

/// Aggregated stats for a unit type in a single round.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitRoundStats {
    pub count: i32,
    pub weapon_total: f64,
    pub shield_total: f64,
    pub hull_total: f64,
}

/// Extended combat simulation configuration.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CombatConfig {
    pub debris: DebrisConfig,
    pub defense_rebuild: DefenseRebuildConfig,
}

/// Configuration for combat debris percentages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DebrisConfig {
    /// Fraction of metal cost that becomes debris (default 0.30 = 30%).
    pub metal_fraction: f64,
    /// Fraction of crystal cost that becomes debris (default 0.30 = 30%).
    pub crystal_fraction: f64,
    /// Whether defense structures contribute to debris.
    pub defense_to_debris: bool,
}

impl Default for DebrisConfig {
    fn default() -> Self {
        Self {
            metal_fraction: 0.30,
            crystal_fraction: 0.30,
            defense_to_debris: false,
        }
    }
}

/// Configuration for defense rebuild chances after combat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DefenseRebuildConfig {
    /// Probability (0.0-1.0) that a destroyed defense is rebuilt for free.
    pub rebuild_chance: f64,
}

impl Default for DefenseRebuildConfig {
    fn default() -> Self {
        Self {
            rebuild_chance: 0.70,
        }
    }
}

// ---------------------------------------------------------------------------
// Default round count per OGame spec
// ---------------------------------------------------------------------------

/// OGame standard max rounds.
pub const DEFAULT_MAX_ROUNDS: i32 = 6;

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// Run a battle with default settings.
///
/// Besides the real units, this and the other functions seeded by a string
/// accept the placeholder names `fighter`, `defender` and `turret` from
/// `game-fleet`'s asset file, which the old engine services still use.
///
/// # Panics
/// On an unknown unit. Use [`try_simulate_combat`] for untrusted input.
pub fn simulate_combat(req: &CombatInput) -> CombatResult {
    simulate_combat_with_config(req, &CombatConfig::default())
}

/// Run a battle with custom debris and rebuild settings.
///
/// # Panics
/// As [`simulate_combat`].
pub fn simulate_combat_with_config(req: &CombatInput, config: &CombatConfig) -> CombatResult {
    generate_combat_report(req, config).result
}

/// Run a battle from a full 256-bit seed supplied out-of-band.
///
/// # Panics
/// On any unit missing from `game-economy`.
pub fn simulate_combat_with_seed_256(
    req: &CombatInput,
    config: &CombatConfig,
    seed: &[u8; 32],
) -> CombatResult {
    generate_combat_report_with_seed_256(req, config, seed).result
}

/// Run a battle and report every round and the rebuilt defences.
///
/// # Panics
/// As [`simulate_combat`].
pub fn generate_combat_report(req: &CombatInput, config: &CombatConfig) -> CombatReport {
    accept(run(req, config, &seed_bytes(&req.seed), true))
}

/// Report from a full 256-bit seed supplied out-of-band. `req.seed` is ignored.
///
/// # Panics
/// On any unit missing from `game-economy`.
pub fn generate_combat_report_with_seed_256(
    req: &CombatInput,
    config: &CombatConfig,
    seed: &[u8; 32],
) -> CombatReport {
    accept(try_generate_combat_report_with_seed_256(req, config, seed))
}

/// [`simulate_combat`] for untrusted input: real units only, and an error
/// instead of a panic.
pub fn try_simulate_combat(req: &CombatInput) -> Result<CombatResult, CombatError> {
    try_generate_combat_report(req, &CombatConfig::default()).map(|report| report.result)
}

/// [`generate_combat_report`] with real units only, and an error instead of a
/// panic.
pub fn try_generate_combat_report(
    req: &CombatInput,
    config: &CombatConfig,
) -> Result<CombatReport, CombatError> {
    run(req, config, &seed_bytes(&req.seed), false)
}

/// [`generate_combat_report_with_seed_256`] with an error instead of a panic.
pub fn try_generate_combat_report_with_seed_256(
    req: &CombatInput,
    config: &CombatConfig,
    seed: &[u8; 32],
) -> Result<CombatReport, CombatError> {
    run(req, config, seed, false)
}

fn accept(report: Result<CombatReport, CombatError>) -> CombatReport {
    match report {
        Ok(report) => report,
        Err(error) => panic!("combat refused: {error}"),
    }
}

// ---------------------------------------------------------------------------
// Adapter
// ---------------------------------------------------------------------------

enum Kind {
    Real(Unit),
    Placeholder(ShipDef),
}

impl Kind {
    fn resolve(
        name: &str,
        placeholders: Option<&HashMap<String, ShipDef>>,
    ) -> Result<Self, CombatError> {
        match Unit::parse(name) {
            Ok(unit) => Ok(Self::Real(unit)),
            Err(error) => placeholders
                .and_then(|units| units.get(name))
                .map(|unit| Self::Placeholder(unit.clone()))
                .ok_or_else(|| error.into()),
        }
    }

    /// Weapon, shield and hull before technology.
    fn strengths(&self) -> (f64, f64, f64) {
        match self {
            Self::Real(unit) => {
                let spec = unit.spec();
                (spec.weapon, spec.shield, spec.hull())
            }
            Self::Placeholder(unit) => (
                unit.weapon.unwrap_or(0.0),
                unit.shield.unwrap_or(0.0),
                unit.hull.unwrap_or(0.0),
            ),
        }
    }

    fn cargo(&self) -> i64 {
        match self {
            Self::Real(unit) => unit.spec().cargo,
            Self::Placeholder(unit) => unit.cargo.unwrap_or(0),
        }
    }

    /// Metal and crystal price.
    fn price(&self) -> (i64, i64) {
        match self {
            Self::Real(unit) => (unit.spec().cost.metal, unit.spec().cost.crystal),
            Self::Placeholder(unit) => {
                (unit.metal_cost.unwrap_or(0), unit.crystal_cost.unwrap_or(0))
            }
        }
    }

    fn rapid_fire(&self, target: &Entry) -> u64 {
        match (self, &target.kind) {
            (Self::Real(unit), Kind::Real(target)) => {
                u64::from(unit.spec().rapid_fire_against(*target))
            }
            (Self::Placeholder(unit), _) => unit
                .rapid_fire
                .as_ref()
                .and_then(|table| table.get(&target.name))
                .map_or(1, |value| u64::from(value.unsigned_abs().max(1))),
            _ => 1,
        }
    }
}

/// One unit type of one side, under the name the caller used.
struct Entry {
    name: String,
    kind: Kind,
    count: i32,
    is_defense: bool,
}

fn entries(
    counts: &HashMap<String, i32>,
    listed_as_defense: bool,
    placeholders: Option<&HashMap<String, ShipDef>>,
) -> Result<Vec<Entry>, CombatError> {
    let mut entries = Vec::new();
    for (name, &count) in counts {
        let kind = Kind::resolve(name, placeholders)?;
        let is_defense = match &kind {
            Kind::Real(unit) if !unit.spec().fights() => continue,
            Kind::Real(unit) => unit.class() == UnitClass::Defence,
            Kind::Placeholder(_) => listed_as_defense,
        };
        if count > 0 {
            entries.push(Entry {
                name: name.clone(),
                kind,
                count,
                is_defense,
            });
        }
    }
    // The map's own order differs between runs.
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

fn groups(
    entries: &[Entry],
    enemies: &[Entry],
    tech: &TechLevels,
) -> Result<Vec<Group>, CombatError> {
    for level in [tech.weapons, tech.shielding, tech.armor] {
        if level > MAX_TECHNOLOGY_LEVEL {
            return Err(CombatError::InvalidTechnology(level));
        }
    }
    Ok(entries
        .iter()
        .map(|entry| {
            let (weapon, shield, hull) = entry.kind.strengths();
            Group {
                count: u64::from(entry.count.unsigned_abs()),
                weapon: strength(weapon, tech.weapons),
                shield: strength(shield, tech.shielding),
                hull: strength(hull, tech.armor),
                rapid_fire: enemies
                    .iter()
                    .map(|enemy| entry.kind.rapid_fire(enemy))
                    .collect(),
            }
        })
        .collect())
}

fn run(
    req: &CombatInput,
    config: &CombatConfig,
    seed: &[u8; 32],
    allow_placeholders: bool,
) -> Result<CombatReport, CombatError> {
    let metal_share = basis_points(config.debris.metal_fraction)?;
    let crystal_share = basis_points(config.debris.crystal_fraction)?;
    let rebuild_chance = basis_points(config.defense_rebuild.rebuild_chance)?;

    let placeholders = allow_placeholders.then(ships::load_default_ships);
    let attack = entries(&req.attacker_ships, false, placeholders.as_ref())?;
    let mut defence = entries(&req.defender_ships, false, placeholders.as_ref())?;
    defence.extend(entries(
        &req.defender_defenses,
        true,
        placeholders.as_ref(),
    )?);

    let attacker_tech = extract_tech_levels(&req.attacker_tech);
    let defender_tech = extract_tech_levels(&req.defender_tech);
    let attack_groups = groups(&attack, &defence, &attacker_tech)?;
    let defence_groups = groups(&defence, &attack, &defender_tech)?;
    let max_rounds = match req.max_rounds {
        Some(rounds) if rounds > 0 => rounds.unsigned_abs().min(MAX_ROUNDS),
        _ => DEFAULT_MAX_ROUNDS.unsigned_abs(),
    };

    let mut rng = BattleRng::from_seed(seed);
    let fight = engine::fight(
        &attack_groups,
        &defence_groups,
        max_rounds,
        &Limits::default(),
        &mut rng,
    );

    let outcome = outcome(&fight);
    let attackers_lost = lost(&attack, &fight.attackers_left);
    let defenders_lost = lost(&defence, &fight.defenders_left);

    let mut defense_rebuilt = HashMap::new();
    for (entry, lost) in defence.iter().zip(&defenders_lost) {
        if entry.is_defense {
            let rebuilt = rng.binomial(*lost, u128::from(rebuild_chance), 10_000);
            if rebuilt > 0 {
                *defense_rebuilt.entry(entry.name.clone()).or_insert(0) += count(rebuilt);
            }
        }
    }

    let mut debris = (0_i128, 0_i128);
    for (entry, lost) in attack
        .iter()
        .chain(&defence)
        .zip(attackers_lost.iter().chain(&defenders_lost))
    {
        if !entry.is_defense || config.debris.defense_to_debris {
            let (metal, crystal) = entry.kind.price();
            debris.0 += i128::from(metal) * i128::from(*lost);
            debris.1 += i128::from(crystal) * i128::from(*lost);
        }
    }
    let part = |amount: i128, share: u32| {
        i64::try_from(amount * i128::from(share) / 10_000).unwrap_or(i64::MAX)
    };

    let hold: i64 = attack
        .iter()
        .zip(&fight.attackers_left)
        .map(|(entry, left)| entry.kind.cargo() * *left as i64)
        .sum();
    let stock = PlanetStock {
        metal: req.planet_metal.max(0),
        crystal: req.planet_crystal.max(0),
        deuterium: req.planet_deuterium.max(0),
    };
    let loot_share = match outcome {
        BattleOutcome::Attacker => 5_000,
        _ => 0,
    };
    let loot = share_loot(&stock, loot_share, &[hold]).remove(0);

    let (rounds, round_results) = rounds(
        &fight,
        (&attack, &attack_groups),
        (&defence, &defence_groups),
    );
    Ok(CombatReport {
        attacker_initial: req.attacker_ships.clone(),
        defender_initial: merge_unit_counts(&req.defender_ships, &req.defender_defenses),
        attacker_tech_levels: attacker_tech,
        defender_tech_levels: defender_tech,
        rounds,
        result: CombatResult {
            winner: match outcome {
                BattleOutcome::Attacker => "attacker",
                BattleOutcome::Defender => "defender",
                BattleOutcome::Draw => "draw",
            }
            .to_string(),
            rounds: round_results,
            attacker_losses: by_name(&attack, &attackers_lost),
            defender_losses: by_name(&defence, &defenders_lost),
            loot,
            debris: Debris {
                metal: part(debris.0, metal_share),
                crystal: part(debris.1, crystal_share),
            },
        },
        defense_rebuilt,
    })
}

/// The old report's counters are 32-bit.
fn count(value: u64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

fn lost(entries: &[Entry], left: &[u64]) -> Vec<u64> {
    entries
        .iter()
        .zip(left)
        .map(|(entry, left)| u64::from(entry.count.unsigned_abs()) - left)
        .collect()
}

fn by_name(entries: &[Entry], counts: &[u64]) -> HashMap<String, i32> {
    let mut totals = HashMap::new();
    for (entry, value) in entries.iter().zip(counts) {
        if *value > 0 {
            let total = totals.entry(entry.name.clone()).or_insert(0_i32);
            *total = total.saturating_add(count(*value));
        }
    }
    totals
}

type Lineup<'a> = (&'a [Entry], &'a [Group]);

fn rounds(
    fight: &Fight,
    attack: Lineup<'_>,
    defence: Lineup<'_>,
) -> (Vec<RoundDetail>, Vec<RoundResult>) {
    let remaining = |log: &SideLog| count(log.counts.iter().sum::<u64>() - log.lost);
    fight
        .rounds
        .iter()
        .zip(1..)
        .map(|((attacking, defending), round_number)| {
            let detail = RoundDetail {
                round_number,
                attacker_forces: snapshot_forces(attack, attacking),
                defender_forces: snapshot_forces(defence, defending),
            };
            let result = RoundResult {
                round_number,
                attacker_shots: count(attacking.shots),
                defender_shots: count(defending.shots),
                attacker_destroyed: count(attacking.lost),
                defender_destroyed: count(defending.lost),
                attacker_remaining: remaining(attacking),
                defender_remaining: remaining(defending),
            };
            (detail, result)
        })
        .unzip()
}

fn snapshot_forces(
    (entries, groups): Lineup<'_>,
    log: &SideLog,
) -> HashMap<String, UnitRoundStats> {
    let points = |thousandths: u128| thousandths as f64 / 1_000.0;
    let mut map: HashMap<String, UnitRoundStats> = HashMap::new();
    for (index, (entry, group)) in entries.iter().zip(groups).enumerate() {
        let standing = log.counts[index];
        if standing == 0 {
            continue;
        }
        let stats = map.entry(entry.name.clone()).or_insert(UnitRoundStats {
            count: 0,
            weapon_total: 0.0,
            shield_total: 0.0,
            hull_total: 0.0,
        });
        stats.count = stats.count.saturating_add(count(standing));
        stats.weapon_total += points(u128::from(standing) * u128::from(group.weapon));
        stats.shield_total += points(u128::from(standing) * u128::from(group.shield));
        stats.hull_total += points(log.hulls[index]);
    }
    map
}

/// Spread a text seed over 256 bits: FNV-1a, then a SplitMix64 sequence.
fn seed_bytes(seed: &str) -> [u8; 32] {
    let mut state = seed.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let mut bytes = [0_u8; 32];
    for chunk in bytes.chunks_exact_mut(8) {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut word = state;
        word = (word ^ (word >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        word = (word ^ (word >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        chunk.copy_from_slice(&(word ^ (word >> 31)).to_le_bytes());
    }
    bytes
}

fn merge_unit_counts(
    primary: &HashMap<String, i32>,
    secondary: &HashMap<String, i32>,
) -> HashMap<String, i32> {
    let mut merged = primary.clone();
    for (unit_type, count) in secondary {
        let total = merged.entry(unit_type.clone()).or_insert(0);
        *total = total.saturating_add(*count);
    }
    merged
}

fn extract_tech_levels(tech: &HashMap<String, i32>) -> TechLevels {
    TechLevels {
        weapons: tech_level(
            tech,
            &[
                "weapons_technology",
                "weapon_technology",
                "weapons",
                "weapon",
            ],
        ),
        shielding: tech_level(
            tech,
            &[
                "shielding_technology",
                "shield_technology",
                "shielding",
                "shield",
            ],
        ),
        armor: tech_level(
            tech,
            &["armor_technology", "armour_technology", "armor", "armour"],
        ),
    }
}

fn tech_level(tech: &HashMap<String, i32>, keys: &[&str]) -> i32 {
    for key in keys {
        if let Some(level) = tech.get(*key) {
            return (*level).max(0);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_req(seed: &str) -> CombatInput {
        let mut attacker_ships = HashMap::new();
        attacker_ships.insert("fighter".to_string(), 100);
        attacker_ships.insert("bomber".to_string(), 10);

        let mut defender_ships = HashMap::new();
        defender_ships.insert("defender".to_string(), 50);

        let mut defender_defenses = HashMap::new();
        defender_defenses.insert("turret".to_string(), 5);

        CombatInput {
            attacker_ships,
            defender_ships,
            defender_defenses,
            attacker_tech: HashMap::new(),
            defender_tech: HashMap::new(),
            planet_metal: 10_000,
            planet_crystal: 5_000,
            planet_deuterium: 1_000,
            seed: seed.to_string(),
            universe: "default".to_string(),
            max_rounds: None,
        }
    }

    fn make_simple_req(atk_count: i32, def_count: i32, seed: &str) -> CombatInput {
        let mut attacker_ships = HashMap::new();
        attacker_ships.insert("fighter".to_string(), atk_count);

        let mut defender_ships = HashMap::new();
        defender_ships.insert("defender".to_string(), def_count);

        CombatInput {
            attacker_ships,
            defender_ships,
            defender_defenses: HashMap::new(),
            attacker_tech: HashMap::new(),
            defender_tech: HashMap::new(),
            planet_metal: 5_000,
            planet_crystal: 2_500,
            planet_deuterium: 500,
            seed: seed.to_string(),
            universe: "default".to_string(),
            max_rounds: None,
        }
    }

    fn empty_req(seed: &str) -> CombatInput {
        let mut req = make_simple_req(0, 0, seed);
        req.attacker_ships.clear();
        req.defender_ships.clear();
        req
    }

    // -----------------------------------------------------------------------
    // Determinism
    // -----------------------------------------------------------------------

    #[test]
    fn deterministic_same_seed() {
        let r1 = simulate_combat(&make_req("seed1"));
        let r2 = simulate_combat(&make_req("seed1"));
        assert_eq!(r1.winner, r2.winner);
        assert_eq!(r1.rounds.len(), r2.rounds.len());
        assert_eq!(r1.attacker_losses, r2.attacker_losses);
        assert_eq!(r1.defender_losses, r2.defender_losses);
        assert_eq!(r1.loot, r2.loot);
        assert_eq!(r1.debris, r2.debris);
    }

    #[test]
    fn different_seed_may_differ() {
        let r1 = simulate_combat(&make_req("alpha"));
        let r2 = simulate_combat(&make_req("beta"));
        // At least one field should differ across many seeds
        let differ = r1.winner != r2.winner
            || r1.rounds.len() != r2.rounds.len()
            || r1.attacker_losses != r2.attacker_losses
            || r1.defender_losses != r2.defender_losses;
        assert!(differ, "different seeds should produce different results");
    }

    // -----------------------------------------------------------------------
    // Round limits
    // -----------------------------------------------------------------------

    #[test]
    fn default_max_rounds_is_6() {
        assert_eq!(DEFAULT_MAX_ROUNDS, 6);
    }

    #[test]
    fn max_rounds_capped_at_6_by_default() {
        let req = make_req("max-rounds-default");
        let r = simulate_combat(&req);
        assert!(
            r.rounds.len() <= 6,
            "default should be at most 6 rounds, got {}",
            r.rounds.len()
        );
    }

    #[test]
    fn explicit_max_rounds_limits_rounds() {
        let mut req = make_req("explicit-1");
        req.max_rounds = Some(1);
        let r = simulate_combat(&req);
        assert!(
            r.rounds.len() <= 1,
            "explicit max_rounds=1 should cap to 1 round"
        );
    }

    #[test]
    fn explicit_max_rounds_3() {
        let mut req = make_req("explicit-3");
        req.max_rounds = Some(3);
        let r = simulate_combat(&req);
        assert!(
            r.rounds.len() <= 3,
            "explicit max_rounds=3 should cap to 3 rounds"
        );
    }

    #[test]
    fn max_rounds_zero_falls_back_to_default() {
        let mut req = make_req("fallback-seed");
        req.max_rounds = Some(0);
        let r = simulate_combat(&req);
        assert!(
            r.rounds.len() <= 6,
            "max_rounds=0 should fall back to 6-round default"
        );
    }

    #[test]
    fn max_rounds_negative_falls_back_to_default() {
        let mut req = make_req("fallback-negative");
        req.max_rounds = Some(-5);
        let r = simulate_combat(&req);
        assert!(
            r.rounds.len() <= 6,
            "negative max_rounds should fall back to default"
        );
    }

    // -----------------------------------------------------------------------
    // Winner outcomes
    // -----------------------------------------------------------------------

    #[test]
    fn winner_is_valid_string() {
        let r = simulate_combat(&make_req("winner-check"));
        assert!(
            r.winner == "attacker" || r.winner == "defender" || r.winner == "draw",
            "unexpected winner: {}",
            r.winner
        );
    }

    #[test]
    fn overwhelming_attacker_wins() {
        let req = make_simple_req(500, 1, "overwhelming");
        let r = simulate_combat(&req);
        assert_eq!(r.winner, "attacker", "500 vs 1 should be attacker win");
    }

    #[test]
    fn overwhelming_defender_wins() {
        let req = make_simple_req(1, 500, "defender-wins");
        let r = simulate_combat(&req);
        assert_eq!(r.winner, "defender", "1 vs 500 should be defender win");
    }

    #[test]
    fn draw_possible_with_equal_forces_and_low_rounds() {
        // With max_rounds=1 and equal forces, a draw is very likely
        let mut req = make_simple_req(50, 50, "draw-test");
        req.max_rounds = Some(1);
        let r = simulate_combat(&req);
        // Either both survive (draw) or one side wins in 1 round
        assert!(
            r.winner == "attacker" || r.winner == "defender" || r.winner == "draw",
            "winner must be valid"
        );
    }

    #[test]
    fn no_ships_attacker_loses() {
        let req = make_simple_req(0, 10, "no-atk");
        let r = simulate_combat(&req);
        assert_eq!(r.winner, "defender");
        assert!(r.rounds.is_empty());
    }

    #[test]
    fn no_ships_defender_wins_by_default() {
        let req = make_simple_req(10, 0, "no-def");
        let r = simulate_combat(&req);
        // Defender has 0 units, attacker has units → attacker wins immediately
        // But 0 rounds happen because defender is already empty
        assert_eq!(r.winner, "attacker");
        assert!(r.rounds.is_empty());
    }

    // -----------------------------------------------------------------------
    // Loot
    // -----------------------------------------------------------------------

    #[test]
    fn attacker_wins_gets_loot() {
        let req = make_simple_req(500, 1, "loot-test");
        let r = simulate_combat(&req);
        assert_eq!(r.winner, "attacker");
        assert!(
            r.loot.metal > 0 || r.loot.crystal > 0 || r.loot.deuterium > 0,
            "attacker should get some loot"
        );
    }

    #[test]
    fn defender_wins_no_loot() {
        let req = make_simple_req(1, 500, "no-loot");
        let r = simulate_combat(&req);
        assert_eq!(r.winner, "defender");
        assert_eq!(r.loot.metal, 0);
        assert_eq!(r.loot.crystal, 0);
        assert_eq!(r.loot.deuterium, 0);
    }

    #[test]
    fn loot_capped_at_50_percent() {
        let mut req = make_simple_req(500, 1, "loot-cap");
        req.planet_metal = 10_000;
        req.planet_crystal = 6_000;
        req.planet_deuterium = 4_000;
        let r = simulate_combat(&req);
        if r.winner == "attacker" {
            assert!(r.loot.metal <= 5_000, "metal loot capped at 50%");
            assert!(r.loot.crystal <= 3_000, "crystal loot capped at 50%");
            assert!(r.loot.deuterium <= 2_000, "deuterium loot capped at 50%");
        }
    }

    #[test]
    fn loot_zero_when_no_resources() {
        let mut req = make_simple_req(500, 1, "empty-planet");
        req.planet_metal = 0;
        req.planet_crystal = 0;
        req.planet_deuterium = 0;
        let r = simulate_combat(&req);
        assert_eq!(r.loot.metal, 0);
        assert_eq!(r.loot.crystal, 0);
        assert_eq!(r.loot.deuterium, 0);
    }

    // -----------------------------------------------------------------------
    // Debris
    // -----------------------------------------------------------------------

    #[test]
    fn debris_created_on_losses() {
        let req = make_simple_req(100, 100, "debris-test");
        let r = simulate_combat(&req);
        let total_losses: i32 =
            r.attacker_losses.values().sum::<i32>() + r.defender_losses.values().sum::<i32>();
        if total_losses > 0 {
            assert!(
                r.debris.metal > 0 || r.debris.crystal > 0,
                "debris should be created when ships are lost"
            );
        }
    }

    #[test]
    fn debris_default_config_30_percent() {
        let config = DebrisConfig::default();
        assert!((config.metal_fraction - 0.30).abs() < f64::EPSILON);
        assert!((config.crystal_fraction - 0.30).abs() < f64::EPSILON);
        assert!(!config.defense_to_debris);
    }

    #[test]
    fn debris_with_defense_to_debris_enabled() {
        let mut req = make_req("defense-debris");
        req.attacker_ships.insert("fighter".to_string(), 500);
        let config = CombatConfig {
            debris: DebrisConfig {
                metal_fraction: 0.30,
                crystal_fraction: 0.30,
                defense_to_debris: true,
            },
            defense_rebuild: DefenseRebuildConfig::default(),
        };
        let r1 = simulate_combat_with_config(&req, &config);

        let config_no_def = CombatConfig {
            debris: DebrisConfig {
                metal_fraction: 0.30,
                crystal_fraction: 0.30,
                defense_to_debris: false,
            },
            defense_rebuild: DefenseRebuildConfig::default(),
        };
        let r2 = simulate_combat_with_config(&req, &config_no_def);

        // With defense_to_debris=true, debris should be >= the other
        assert!(
            r1.debris.metal >= r2.debris.metal,
            "defense debris should increase total"
        );
    }

    // -----------------------------------------------------------------------
    // Losses
    // -----------------------------------------------------------------------

    #[test]
    fn losses_non_negative() {
        let r = simulate_combat(&make_req("loss-check"));
        for count in r.attacker_losses.values() {
            assert!(*count > 0, "loss entries should be positive");
        }
        for count in r.defender_losses.values() {
            assert!(*count > 0, "loss entries should be positive");
        }
    }

    #[test]
    fn losses_do_not_exceed_initial() {
        let req = make_simple_req(50, 50, "loss-cap");
        let r = simulate_combat(&req);
        for (typ, lost) in &r.attacker_losses {
            let initial = req.attacker_ships.get(typ).copied().unwrap_or(0);
            assert!(
                *lost <= initial,
                "losses ({}) cannot exceed initial ({})",
                lost,
                initial
            );
        }
    }

    // -----------------------------------------------------------------------
    // Round details
    // -----------------------------------------------------------------------

    #[test]
    fn round_numbers_are_sequential() {
        let r = simulate_combat(&make_req("round-seq"));
        for (i, round) in r.rounds.iter().enumerate() {
            assert_eq!(
                round.round_number,
                (i + 1) as i32,
                "round numbers should be 1-indexed sequential"
            );
        }
    }

    #[test]
    fn round_remaining_counts_decrease() {
        let r = simulate_combat(&make_req("round-decrease"));
        if r.rounds.len() >= 2 {
            let first = &r.rounds[0];
            let last = r.rounds.last().unwrap();
            // Total units should generally decrease
            let first_total = first.attacker_remaining + first.defender_remaining;
            let last_total = last.attacker_remaining + last.defender_remaining;
            assert!(
                last_total <= first_total,
                "unit counts should decrease over rounds"
            );
        }
    }

    // -----------------------------------------------------------------------
    // Technologies
    // -----------------------------------------------------------------------

    #[test]
    fn higher_tech_helps_attacker() {
        let mut req_low = make_simple_req(50, 50, "tech-compare");
        req_low.attacker_tech = HashMap::new();

        let mut req_high = make_simple_req(50, 50, "tech-compare");
        req_high
            .attacker_tech
            .insert("weapons_technology".to_string(), 10);
        req_high
            .attacker_tech
            .insert("shielding_technology".to_string(), 10);
        req_high
            .attacker_tech
            .insert("armor_technology".to_string(), 10);

        let r_low = simulate_combat(&req_low);
        let r_high = simulate_combat(&req_high);

        // With higher tech, attacker should lose fewer ships (or win more often)
        let low_losses: i32 = r_low.attacker_losses.values().sum();
        let high_losses: i32 = r_high.attacker_losses.values().sum();
        assert!(
            high_losses <= low_losses,
            "higher tech should reduce attacker losses: {} vs {}",
            high_losses,
            low_losses
        );
    }

    #[test]
    fn extract_tech_levels_uses_aliases() {
        let mut tech = HashMap::new();
        tech.insert("weapon".to_string(), 5);
        tech.insert("shield".to_string(), 3);
        tech.insert("armour".to_string(), 7);
        let levels = extract_tech_levels(&tech);
        assert_eq!(levels.weapons, 5);
        assert_eq!(levels.shielding, 3);
        assert_eq!(levels.armor, 7);
    }

    #[test]
    fn extract_tech_levels_defaults_to_zero() {
        let tech = HashMap::new();
        let levels = extract_tech_levels(&tech);
        assert_eq!(levels.weapons, 0);
        assert_eq!(levels.shielding, 0);
        assert_eq!(levels.armor, 0);
    }

    // -----------------------------------------------------------------------
    // Combat report
    // -----------------------------------------------------------------------

    #[test]
    fn combat_report_has_initial_forces() {
        let req = make_req("report-test");
        let config = CombatConfig::default();
        let report = generate_combat_report(&req, &config);
        assert_eq!(report.attacker_initial, req.attacker_ships);
        assert!(report.defender_initial.contains_key("defender"));
        assert!(report.defender_initial.contains_key("turret"));
    }

    #[test]
    fn combat_report_has_round_details() {
        let req = make_req("report-rounds");
        let config = CombatConfig::default();
        let report = generate_combat_report(&req, &config);
        assert!(
            !report.rounds.is_empty(),
            "report should have round details"
        );
        for rd in &report.rounds {
            assert!(rd.round_number >= 1);
            assert!(
                !rd.attacker_forces.is_empty() || !rd.defender_forces.is_empty(),
                "round detail should have forces"
            );
        }
    }

    #[test]
    fn combat_report_defense_rebuild() {
        let mut req = make_simple_req(500, 1, "rebuild-test");
        req.defender_defenses.insert("turret".to_string(), 10);
        let config = CombatConfig {
            debris: DebrisConfig::default(),
            defense_rebuild: DefenseRebuildConfig {
                rebuild_chance: 1.0, // 100% rebuild for test
            },
        };
        let report = generate_combat_report(&req, &config);
        // All destroyed turrets should be rebuilt
        let turret_losses = report
            .result
            .defender_losses
            .get("turret")
            .copied()
            .unwrap_or(0);
        let turret_rebuilt = report.defense_rebuilt.get("turret").copied().unwrap_or(0);
        assert_eq!(
            turret_rebuilt, turret_losses,
            "100% rebuild chance should rebuild all lost defenses"
        );
    }

    #[test]
    fn combat_report_zero_rebuild_chance() {
        let mut req = make_simple_req(500, 1, "no-rebuild");
        req.defender_defenses.insert("turret".to_string(), 10);
        let config = CombatConfig {
            debris: DebrisConfig::default(),
            defense_rebuild: DefenseRebuildConfig {
                rebuild_chance: 0.0,
            },
        };
        let report = generate_combat_report(&req, &config);
        let turret_rebuilt = report.defense_rebuilt.get("turret").copied().unwrap_or(0);
        assert_eq!(
            turret_rebuilt, 0,
            "0% rebuild chance should rebuild nothing"
        );
    }

    // -----------------------------------------------------------------------
    // RNG (Mulberry32)
    // -----------------------------------------------------------------------

    #[test]
    fn full_seed_report_replays_without_disclosing_seed() {
        let mut req = make_simple_req(0, 0, "legacy-field-is-not-authoritative");
        req.attacker_ships = HashMap::from([("light_fighter".to_string(), 40)]);
        req.defender_ships = HashMap::from([("light_fighter".to_string(), 35)]);
        let config = CombatConfig::default();
        let seed = [0xa5; 32];
        let first = generate_combat_report_with_seed_256(&req, &config, &seed);
        let replay = generate_combat_report_with_seed_256(&req, &config, &seed);
        assert_eq!(first, replay);

        let serialized = serde_json::to_string(&first).unwrap();
        assert!(!serialized.contains(&"a5".repeat(32)));
        assert!(!serialized.contains("legacy-field-is-not-authoritative"));
    }

    // -----------------------------------------------------------------------
    // Seed hashing (FNV-1a)
    // -----------------------------------------------------------------------

    #[test]
    fn calc_seed_deterministic() {
        assert_eq!(seed_bytes("hello"), seed_bytes("hello"));
    }

    #[test]
    fn calc_seed_different_inputs() {
        assert_ne!(seed_bytes("abc"), seed_bytes("def"));
    }

    #[test]
    fn calc_seed_never_zero() {
        // Empty string check
        let s = seed_bytes("");
        assert_ne!(s, [0; 32], "seed should never be zero");
    }

    // -----------------------------------------------------------------------
    // Edge cases
    // -----------------------------------------------------------------------

    #[test]
    fn empty_universe_falls_back_to_default() {
        let mut req = make_req("empty-uni");
        req.universe = "".to_string();
        let r = simulate_combat(&req);
        assert!(r.winner == "attacker" || r.winner == "defender" || r.winner == "draw");
    }

    #[test]
    fn whitespace_universe_falls_back_to_default() {
        let mut req = make_req("ws-uni");
        req.universe = "   ".to_string();
        let r = simulate_combat(&req);
        assert!(r.winner == "attacker" || r.winner == "defender" || r.winner == "draw");
    }

    #[test]
    fn both_sides_empty_defender_wins() {
        let req = make_simple_req(0, 0, "empty-both");
        let r = simulate_combat(&req);
        // No combat happens, defender "wins" by default
        assert_eq!(r.winner, "defender");
        assert!(r.rounds.is_empty());
    }

    #[test]
    fn large_battle_completes() {
        let req = make_simple_req(1000, 1000, "large-battle");
        let r = simulate_combat(&req);
        assert!(r.rounds.len() <= 6);
        assert!(r.winner == "attacker" || r.winner == "defender" || r.winner == "draw");
    }

    #[test]
    fn combat_config_default_values() {
        let config = CombatConfig::default();
        assert!((config.debris.metal_fraction - 0.30).abs() < f64::EPSILON);
        assert!((config.debris.crystal_fraction - 0.30).abs() < f64::EPSILON);
        assert!(!config.debris.defense_to_debris);
        assert!((config.defense_rebuild.rebuild_chance - 0.70).abs() < f64::EPSILON);
    }

    #[test]
    fn serialization_roundtrip_combat_input() {
        let req = make_req("serde-test");
        let json = serde_json::to_string(&req).unwrap();
        let parsed: CombatInput = serde_json::from_str(&json).unwrap();
        assert_eq!(req, parsed);
    }

    #[test]
    fn serialization_roundtrip_combat_result() {
        let r = simulate_combat(&make_req("serde-result"));
        let json = serde_json::to_string(&r).unwrap();
        let parsed: CombatResult = serde_json::from_str(&json).unwrap();
        assert_eq!(r, parsed);
    }

    #[test]
    fn serialization_roundtrip_combat_config() {
        let config = CombatConfig::default();
        let json = serde_json::to_string(&config).unwrap();
        let parsed: CombatConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(config, parsed);
    }

    // -----------------------------------------------------------------------
    // Merge unit counts
    // -----------------------------------------------------------------------

    #[test]
    fn merge_unit_counts_combines() {
        let mut a = HashMap::new();
        a.insert("fighter".to_string(), 10);
        let mut b = HashMap::new();
        b.insert("fighter".to_string(), 5);
        b.insert("turret".to_string(), 3);
        let merged = merge_unit_counts(&a, &b);
        assert_eq!(merged["fighter"], 15);
        assert_eq!(merged["turret"], 3);
    }

    #[test]
    fn merge_unit_counts_empty() {
        let a: HashMap<String, i32> = HashMap::new();
        let b: HashMap<String, i32> = HashMap::new();
        let merged = merge_unit_counts(&a, &b);
        assert!(merged.is_empty());
    }

    // -----------------------------------------------------------------------
    // Snapshot forces
    // -----------------------------------------------------------------------

    // -----------------------------------------------------------------------
    // Custom debris fractions
    // -----------------------------------------------------------------------

    #[test]
    fn custom_debris_fractions() {
        let mut req = make_simple_req(500, 50, "custom-debris");
        req.universe = "default".to_string();
        let config = CombatConfig {
            debris: DebrisConfig {
                metal_fraction: 0.50,
                crystal_fraction: 0.50,
                defense_to_debris: false,
            },
            defense_rebuild: DefenseRebuildConfig::default(),
        };
        let r50 = simulate_combat_with_config(&req, &config);

        let config_low = CombatConfig {
            debris: DebrisConfig {
                metal_fraction: 0.10,
                crystal_fraction: 0.10,
                defense_to_debris: false,
            },
            defense_rebuild: DefenseRebuildConfig::default(),
        };
        let r10 = simulate_combat_with_config(&req, &config_low);

        // Same battle, same losses, but 50% debris > 10% debris
        assert!(
            r50.debris.metal >= r10.debris.metal,
            "higher fraction should produce more debris"
        );
    }

    // -----------------------------------------------------------------------
    // Unknown units and the switch to the shared unit table
    // -----------------------------------------------------------------------

    #[test]
    fn unknown_units_are_an_error_everywhere() {
        for name in ["frigate", "", "light_fighter2"] {
            for side in 0..3 {
                let mut req = empty_req("unknown");
                let units = match side {
                    0 => &mut req.attacker_ships,
                    1 => &mut req.defender_ships,
                    _ => &mut req.defender_defenses,
                };
                *units = HashMap::from([(name.to_string(), 1)]);
                let expected = CombatError::UnknownUnit(name.to_string());
                assert_eq!(try_simulate_combat(&req), Err(expected.clone()));
                assert_eq!(
                    try_generate_combat_report_with_seed_256(
                        &req,
                        &CombatConfig::default(),
                        &[1; 32]
                    ),
                    Err(expected)
                );
            }
        }
    }

    #[test]
    #[should_panic(expected = "unknown unit in battle: frigate")]
    fn old_entry_points_refuse_unknown_units_loudly() {
        let mut req = empty_req("unknown");
        req.attacker_ships.insert("frigate".to_string(), 1);
        simulate_combat(&req);
    }

    #[test]
    fn placeholder_units_never_reach_an_authoritative_battle() {
        let req = make_simple_req(5, 5, "placeholder");
        assert!(try_simulate_combat(&req).is_err());
        assert!(
            try_generate_combat_report_with_seed_256(&req, &CombatConfig::default(), &[1; 32])
                .is_err()
        );
    }

    #[test]
    fn report_uses_the_shared_unit_table() {
        let mut req = empty_req("table");
        req.attacker_ships = HashMap::from([("destroyer".to_string(), 2)]);
        req.defender_defenses = HashMap::from([("rocketLauncher".to_string(), 3)]);
        req.attacker_tech.insert("weapons".to_string(), 5);
        let report = try_generate_combat_report(&req, &CombatConfig::default()).unwrap();
        let force = &report.rounds[0].attacker_forces["destroyer"];
        assert_eq!(force.count, 2);
        assert_eq!(force.weapon_total, 6_000.0);
        assert_eq!(force.shield_total, 1_000.0);
        assert_eq!(force.hull_total, 22_000.0);
        // Names come back as the caller spelled them, and destroyed defences
        // leave nothing behind.
        assert_eq!(report.result.defender_losses["rocketLauncher"], 3);
        assert_eq!(
            report.result.debris,
            Debris {
                metal: 0,
                crystal: 0
            }
        );
        let destroyed: i32 = report
            .result
            .rounds
            .iter()
            .map(|r| r.defender_destroyed)
            .sum();
        assert_eq!(destroyed, 3, "destroyed units used to be reported as 0");
    }

    /// An endless battle could once be requested by any player.
    #[test]
    fn round_requests_are_capped() {
        let mut req = empty_req("endless");
        req.attacker_ships = HashMap::from([("light_fighter".to_string(), 1)]);
        req.defender_defenses = HashMap::from([("large_shield_dome".to_string(), 1)]);
        req.max_rounds = Some(i32::MAX);
        assert!(try_simulate_combat(&req).unwrap().rounds.len() <= MAX_ROUNDS as usize);
    }
}
