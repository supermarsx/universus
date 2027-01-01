//! Script parts of the gameplay pages.

pub(super) const SHARED: &str = concat!(
    include_str!("art.js"),
    include_str!("shared.js"),
    include_str!("forecast.js"),
    include_str!("energy.js"),
    include_str!("tips.js"),
    include_str!("details.js"),
);

pub(super) const VIEWS: &str = concat!(
    include_str!("../daytime.js"),
    include_str!("catalogue_light.js"),
    include_str!("homeworld.js"),
    include_str!("overview.js"),
    include_str!("buildings.js"),
    include_str!("research.js"),
    include_str!("bulk.js"),
    include_str!("shipyard.js"),
    include_str!("fleet.js"),
    include_str!("joint.js"),
    include_str!("addresses.js"),
    include_str!("galaxy.js"),
    include_str!("moons.js"),
    include_str!("missiles.js"),
    include_str!("reports.js"),
    include_str!("vacation.js"),
    include_str!("simulator_images.js"),
    include_str!("simulator_own.js"),
    include_str!("simulator_spy.js"),
    include_str!("simulator_strategy.js"),
    include_str!("simulator_expedition.js"),
    include_str!("simulator_flight.js"),
    include_str!("simulator_planners.js"),
    include_str!("simulator.js"),
);
