//! Durable non-fleet gameplay persistence.
//!
//! This module intentionally contains no request-time DDL and no in-memory
//! fallback. Callers choose that policy at their application boundary. Every
//! mutating operation verifies ownership and performs affordability checks,
//! resource deduction, and queue insertion in one PostgreSQL transaction.
//!
//! Lock order in every transaction: planet, research row, queue rows, score.
//! Taking a queue row before its planet can deadlock with a completion.

mod buildings;
mod defenses;
mod effects;
mod queue;
mod readiness;
mod registration;
mod research;
mod score;
mod settings;
mod settle;
mod shipyard;
mod types;
mod vacation;

pub use buildings::*;
pub use registration::*;
pub use research::*;
pub use shipyard::*;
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
