//! Script parts of the gameplay pages.

pub(super) const SHARED: &str = concat!(include_str!("shared.js"),);

pub(super) const VIEWS: &str = concat!(
    include_str!("overview.js"),
    include_str!("buildings.js"),
    include_str!("research.js"),
    include_str!("shipyard.js"),
    include_str!("fleet.js"),
    include_str!("galaxy.js"),
);
