//! Authoritative durable fleet persistence and mission processing.
//!
//! Every launch fact is derived server-side and committed in the same
//! transaction as ship, fuel, and cargo deduction. Mission phase effects are
//! protected by persisted leases, generation checks, exact-once markers, and
//! an append-only event timeline.

pub(crate) mod acs;
pub(crate) mod arrival;
pub(crate) mod attempts;
mod bash;
mod colonize;
mod combat;
pub(crate) mod config;
mod depot;
mod espionage;
mod expedition;
mod harvest;
mod incoming;
pub(crate) mod launch;
mod missions;
mod moon_hooks;
pub(crate) mod notices;
pub(crate) mod returns;
mod simulator;
pub(crate) mod trade;
mod transfer;
pub(crate) mod types;
mod unit_stats;

pub use types::*;

// Nothing public in these yet beyond `Database` methods; types added later are
// exported without another edit here.
#[allow(unused_imports)]
pub use acs::*;
#[allow(unused_imports)]
pub use arrival::*;
#[allow(unused_imports)]
pub use colonize::*;
#[allow(unused_imports)]
pub use combat::*;
#[allow(unused_imports)]
pub use config::*;
#[allow(unused_imports)]
pub use depot::*;
#[allow(unused_imports)]
pub use espionage::*;
#[allow(unused_imports)]
pub use expedition::*;
#[allow(unused_imports)]
pub use harvest::*;
#[allow(unused_imports)]
pub use incoming::*;
#[allow(unused_imports)]
pub use launch::*;
#[allow(unused_imports)]
pub use missions::*;
#[allow(unused_imports)]
pub use moon_hooks::*;
#[allow(unused_imports)]
pub use notices::*;
#[allow(unused_imports)]
pub use returns::*;
pub use simulator::*;
#[allow(unused_imports)]
pub use trade::*;
pub use unit_stats::*;
