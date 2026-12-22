//! Fleet battles.
//!
//! [`resolve_battle`] is the interface to use: any number of attackers and
//! defenders, each with their own technology, one shared report. Unit values
//! come from `game-economy`; an unknown unit is an error.
//!
//! # Rules (specification section 8)
//!
//! - Every unit fires once per round at a random enemy unit, and again after a
//!   rapid-fire target with probability `(n - 1) / n`.
//! - Both sides fire simultaneously. Units destroyed in a round still fire in
//!   it, and still draw fire until it ends.
//! - A shot below 1% of the target's full shield does nothing. Otherwise the
//!   shield absorbs first and the hull takes the rest.
//! - After any shot that did not bounce, a unit whose hull is below 70%
//!   explodes with probability `1 - hull / full hull`.
//! - Shields are full again each round; hull damage stays.
//! - The shots of a round land in random order, drawn from the seed each round,
//!   whichever fleet or unit type fired them. The order matters: it decides
//!   whether heavy or light shots meet the fresh shields. In one close battle
//!   the defender wins 12% of the time, but only 6.5% if units fire in table
//!   order.
//!
//! # Determinism
//!
//! All arithmetic is on integers (thousandths of a point), nothing iterates a
//! hash map, and one thread consumes one random stream. The same input and
//! seed give the same report on every platform.
//!
//! # Size
//!
//! Up to [`EXACT_UNITS_PER_SIDE`] units a side, every unit's hull is tracked.
//! Beyond that a random sample stands for each group; see `engine`.

#![forbid(unsafe_code)]

mod battle;
mod engine;
mod legacy;
mod rng;

#[cfg(test)]
mod reference_tests;

pub use battle::{
    basis_points, hold_space, resolve_battle, strength_multiplier_milli, Battle, BattleOutcome,
    BattleReport, BattleRound, CombatError, CombatRules, CombatTechnology, Combatant,
    CombatantReport, PlanetStock, SideRound, UnitOutcome, MAX_CARGO_MULTIPLIER_MILLI, MAX_ROUNDS,
    MAX_STRENGTH_MULTIPLIER_MILLI, MAX_TECHNOLOGY_LEVEL, MAX_UNITS_PER_SIDE,
};
pub use engine::EXACT_UNITS_PER_SIDE;
pub use legacy::{
    generate_combat_report, generate_combat_report_with_seed_256, simulate_combat,
    simulate_combat_with_config, simulate_combat_with_seed_256, try_generate_combat_report,
    try_generate_combat_report_with_seed_256, try_simulate_combat, CombatConfig, CombatInput,
    CombatReport, CombatResult, Debris, DebrisConfig, DefenseRebuildConfig, Loot, RoundDetail,
    RoundResult, TechLevels, UnitRoundStats, DEFAULT_MAX_ROUNDS,
};
