//! Durable non-fleet gameplay persistence.
//!
//! This module intentionally contains no request-time DDL and no in-memory
//! fallback. Callers choose that policy at their application boundary. Every
//! mutating operation verifies ownership and performs affordability checks,
//! resource deduction, and queue insertion in one PostgreSQL transaction.
//!
//! Lock order in every transaction: planet or moon, research row, queue rows, score.
//! Taking a queue row before its site can deadlock with a completion.

mod abandon;
pub(crate) mod buildings;
mod commands;
mod defenses;
mod demolition;
mod effects;
mod levels;
mod moon;
mod outlook;
pub(crate) mod planet_names;
mod production;
pub(crate) mod queue;
pub mod quotes;
mod readiness;
mod registration;
mod relocation;
mod research;
mod score;
mod scrap;
pub(crate) mod settings;
pub(crate) mod settle;
mod storage_alerts;
mod shipyard;
pub(crate) mod site;
mod types;
pub(crate) mod vacation;

pub use abandon::*;
pub use buildings::*;
pub use commands::{OrderAnswer, OrderCommand, OrderPlace};
pub use demolition::GameplayBuildingControls;
pub use levels::*;
pub use moon::*;
pub use outlook::{EnergyOutlook, EnergyWay, MineOutput, NextLevel};
pub use registration::*;
pub use relocation::*;
pub use research::*;
pub use shipyard::*;
pub use site::*;
pub use types::*;

// Nothing public in these yet beyond `Database` methods; types added later are
// exported without another edit here.
#[allow(unused_imports)]
pub use defenses::*;
#[allow(unused_imports)]
pub use effects::*;
#[allow(unused_imports)]
pub use queue::*;
#[allow(unused_imports)]
pub use readiness::*;
#[allow(unused_imports)]
pub use score::*;
pub use settings::*;
#[allow(unused_imports)]
pub use settle::*;
#[allow(unused_imports)]
pub use vacation::*;
