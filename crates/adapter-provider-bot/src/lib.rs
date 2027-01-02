//! What a computer player does next (BOT-001 to BOT-008).
//!
//! This crate only thinks. It gets what a person in the bot's place could know
//! and names one order; the caller gives that order through the functions that
//! people use, which check it once more. Nothing here reads a clock, a database
//! or a random source, so the same seed, turn and state give the same decision
//! (BOT-006).

mod decide;
mod pricing;
mod world;

pub use decide::{
    checks_market, decide, decide_with_capabilities, trade_carriers, Action, Decision,
};
pub use world::*;
