#![forbid(unsafe_code)]
//! What the MCP servers offer, without the servers themselves.
//!
//! * [`tools`]: every tool, as data. A tool is a route of the API gateway or of
//!   the admin API with a name and typed arguments, so it can never do more
//!   than that route.
//! * [`judge`]: whether a call goes ahead. The gateway and the policy test of
//!   the admin API ask the same function.
//! * [`oauth`]: the rules for clients that ask a player for access.
//! * [`mark_untrusted`]: keeps text written by players apart from the rest.

mod judge;
pub mod oauth;
pub mod tools;
mod untrusted;

pub use judge::*;
pub use tools::{all_tools, find_tool, scopes, tools_of, Kind, Param, Place, Tool};
pub use untrusted::*;
