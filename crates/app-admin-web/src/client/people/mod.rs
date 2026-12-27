//! Script parts of the people, privacy, safety and audit pages.
//!
//! They share one function scope inside that of the site: `common.js` opens it
//! and `audit.js` closes it.

pub(super) const SCRIPT: &str = concat!(
    include_str!("common.js"),
    include_str!("players.js"),
    include_str!("gifts.js"),
    include_str!("tokens.js"),
    include_str!("building_orders.js"),
    include_str!("player.js"),
    include_str!("repairs.js"),
    include_str!("reports.js"),
    include_str!("anticheat.js"),
    include_str!("removals.js"),
    include_str!("privacy.js"),
    include_str!("approvals.js"),
    include_str!("audit.js"),
);
