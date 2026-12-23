//! Durable, tenant-scoped privacy and communications repository.
//!
//! The repository always requires both `universe_id` and `user_id`; request
//! identifiers alone are never treated as authorization. Regulatory evidence
//! is append-only in PostgreSQL, and raw export delivery tokens are returned
//! once while only their SHA-256 digests are persisted.

mod admin;
mod delivery;
mod erasure;
mod export;
mod holds;
mod inventory;
mod jobs;
mod requests;
mod restriction;
mod retention;
mod staff;
mod types;

pub use export::*;
pub use holds::*;
pub use inventory::*;
pub use jobs::*;
pub use retention::*;
pub use staff::*;
pub use types::*;

// Nothing public in these yet beyond `Database` methods; types added later are
// exported without another edit here.
#[allow(unused_imports)]
pub use admin::*;
#[allow(unused_imports)]
pub use delivery::*;
#[allow(unused_imports)]
pub use erasure::*;
#[allow(unused_imports)]
pub use requests::*;
#[allow(unused_imports)]
pub use restriction::*;
