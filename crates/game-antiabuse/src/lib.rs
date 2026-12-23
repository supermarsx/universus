//! Anti-cheat rules (ANT-001 to ANT-007, ANT-019).
//!
//! Everything here is a pure function of numbers that were read from the
//! database: no clock, no storage, no account. `platform_db` loads the numbers,
//! keeps the findings and carries out bans.
#![forbid(unsafe_code)]

mod careful;
mod facts;
mod history;
mod rhythm;
mod rules;
mod signals;
mod treasury;
mod ways;

pub use careful::*;
pub use facts::*;
pub use history::*;
pub use rhythm::*;
pub use rules::*;
pub use signals::*;
pub use treasury::*;
pub use ways::*;
