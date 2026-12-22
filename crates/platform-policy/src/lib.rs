#![forbid(unsafe_code)]
//! Decides whether an MCP tool may be called, and counts calls.
//!
//! [`Policy`] is the document that staff edit. It can only narrow what a person
//! may do: the route behind a tool checks its own permission as well.
//! [`RateLimiter`] is shared with the HTTP routes of the API gateway.

mod document;
mod evaluate;
mod limiter;

pub use document::*;
pub use evaluate::*;
pub use limiter::*;
