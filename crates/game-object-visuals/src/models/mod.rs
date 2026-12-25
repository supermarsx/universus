//! What everything looks like, and which pictures there are of it.

mod buildings;
mod defences;
mod grounds;
pub mod icons;
mod industry;
mod kit;
mod research;
mod resources;
mod ships;
pub mod small;
mod works;

use crate::render::{Air, Model, View};

/// How a thing is shown on the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ship,
    /// Stays in orbit and has no nose.
    Station,
    Missile,
    /// Stands on the ground of a planet, in three stages, by day and by night.
    Building,
    /// The same on a moon.
    MoonBuilding,
    /// The same above a planet.
    Dock,
    /// Stands on the ground of a planet, by day and by night.
    Defence,
    Resource,
    /// A device of the laboratory.
    Research,
    /// The tools of somebody one can hire.
    Officer,
    /// Land and sky without a building.
    Ground,
    /// Only for the view of the home world: something that stands there.
    Prop,
    /// The same in orbit.
    Piece,
}

const PLANET_GROUNDS: &[&str] = &[
    "ground_desert",
    "ground_green",
    "ground_ice",
    "ground_rock",
    "ground_lava",
];

impl Kind {
    pub const fn stages(self) -> u32 {
        match self {
            Kind::Building | Kind::MoonBuilding | Kind::Dock => 3,
            _ => 1,
        }
    }

    pub const fn has_night(self) -> bool {
        !matches!(
            self,
            Kind::Ship
                | Kind::Station
                | Kind::Missile
                | Kind::Resource
                | Kind::Research
                | Kind::Officer
        )
    }

    /// The grounds over which its picture is laid; none for what stands alone.
    pub const fn grounds(self) -> &'static [&'static str] {
        match self {
            Kind::Building | Kind::Defence => PLANET_GROUNDS,
            Kind::MoonBuilding => &["ground_moon"],
            Kind::Dock => &["ground_orbit"],
            _ => &[],
        }
    }

    /// The view for its page.
    pub const fn view(self, night: bool) -> View {
        let base = View {
            yaw: 0.0,
            pitch: 0.0,
            margin: 0.04,
            night,
            air: Air::Studio,
            photograph: false,
            layer: false,
            halo: true,
            standing: false,
            far: 5.0,
            lens: 0.0,
            dark: false,
        };
        match self {
            Kind::Ship => View {
                yaw: -142.0,
                pitch: 24.0,
                ..base
            },
            Kind::Station => View {
                yaw: -58.0,
                pitch: 14.0,
                ..base
            },
            Kind::Missile => View {
                yaw: -150.0,
                pitch: 30.0,
                ..base
            },
            Kind::Building | Kind::MoonBuilding | Kind::Dock | Kind::Defence | Kind::Ground => {
                View {
                    yaw: -27.0,
                    pitch: 10.5,
                    margin: 0.015,
                    air: Air::Sky,
                    photograph: true,
                    layer: !matches!(self, Kind::Ground),
                    far: 2.3,
                    ..base
                }
            }
            Kind::Resource => View {
                yaw: -28.0,
                pitch: 22.0,
                ..base
            },
            Kind::Research => View {
                yaw: -32.0,
                pitch: 24.0,
                ..base
            },
            Kind::Officer => View {
                yaw: -22.0,
                pitch: 16.0,
                ..base
            },
            Kind::Prop => self.sprite(night),
            Kind::Piece => self.sprite(night),
        }
    }

    /// Something on the ground as a tiny thing on the globe, from high above.
    pub const fn from_orbit(self, night: bool) -> View {
        View {
            pitch: 52.0,
            standing: false,
            ..self.sprite(night)
        }
    }

    /// The view for the picture of a home world, where things are cut out.
    pub const fn sprite(self, night: bool) -> View {
        let base = View {
            yaw: 0.0,
            pitch: 0.0,
            margin: 0.04,
            night,
            air: Air::Studio,
            photograph: false,
            layer: false,
            halo: false,
            standing: false,
            far: 6.0,
            lens: 0.0,
            dark: false,
        };
        match self {
            Kind::Ship | Kind::Station | Kind::Missile | Kind::Piece | Kind::Dock => View {
                yaw: -12.0,
                pitch: 20.0,
                ..base
            },
            _ => View {
                yaw: -24.0,
                pitch: 3.0,
                air: Air::Sky,
                standing: true,
                ..base
            },
        }
    }
}

/// The view for icons: nearly from the front, filling the square.
pub const ICON_VIEW: View = View {
    yaw: -20.0,
    pitch: 15.0,
    margin: 0.03,
    night: false,
    air: Air::Studio,
    photograph: false,
    layer: false,
    halo: false,
    standing: false,
    far: 6.0,
    lens: 0.0,
    dark: false,
};

type Make = fn(u32) -> Model;

pub type Subject = (&'static str, Kind, Make);

/// Everything there is, by the key that the game uses.
pub const SUBJECTS: &[Subject] = &[
    ("small_cargo", Kind::Ship, |_| ships::small_cargo()),
    ("large_cargo", Kind::Ship, |_| ships::large_cargo()),
    ("light_fighter", Kind::Ship, |_| ships::light_fighter()),
    ("heavy_fighter", Kind::Ship, |_| ships::heavy_fighter()),
    ("cruiser", Kind::Ship, |_| ships::cruiser()),
    ("battleship", Kind::Ship, |_| ships::battleship()),
    ("battlecruiser", Kind::Ship, |_| ships::battlecruiser()),
    ("bomber", Kind::Ship, |_| ships::bomber()),
    ("destroyer", Kind::Ship, |_| ships::destroyer()),
    ("deathstar", Kind::Station, |_| ships::deathstar()),
    ("recycler", Kind::Ship, |_| ships::recycler()),
    ("salvager", Kind::Ship, |_| ships::salvager()),
    ("surveyor", Kind::Ship, |_| ships::surveyor()),
    ("excavator", Kind::Station, |_| ships::excavator()),
    ("espionage_probe", Kind::Ship, |_| ships::espionage_probe()),
    ("colony_ship", Kind::Ship, |_| ships::colony_ship()),
    ("solar_satellite", Kind::Station, |_| {
        ships::solar_satellite()
    }),
    ("anti_ballistic_missile", Kind::Missile, |_| {
        ships::anti_ballistic_missile()
    }),
    ("interplanetary_missile", Kind::Missile, |_| {
        ships::interplanetary_missile()
    }),
    ("rocket_launcher", Kind::Defence, |_| {
        defences::rocket_launcher()
    }),
    ("light_laser", Kind::Defence, |_| defences::light_laser()),
    ("heavy_laser", Kind::Defence, |_| defences::heavy_laser()),
    ("gauss_cannon", Kind::Defence, |_| defences::gauss_cannon()),
    ("ion_cannon", Kind::Defence, |_| defences::ion_cannon()),
    ("plasma_turret", Kind::Defence, |_| {
        defences::plasma_turret()
    }),
    ("small_shield_dome", Kind::Defence, |_| {
        defences::small_shield_dome()
    }),
    ("large_shield_dome", Kind::Defence, |_| {
        defences::large_shield_dome()
    }),
    ("metal_mine", Kind::Building, buildings::metal_mine),
    ("crystal_mine", Kind::Building, industry::crystal_mine),
    (
        "deuterium_synthesizer",
        Kind::Building,
        industry::deuterium_synthesizer,
    ),
    ("solar_plant", Kind::Building, industry::solar_plant),
    ("fusion_reactor", Kind::Building, buildings::fusion_reactor),
    ("metal_storage", Kind::Building, industry::metal_storage),
    ("crystal_storage", Kind::Building, industry::crystal_storage),
    ("deuterium_tank", Kind::Building, industry::deuterium_tank),
    ("robotics_factory", Kind::Building, works::robotics_factory),
    ("shipyard", Kind::Building, buildings::shipyard),
    ("research_lab", Kind::Building, works::research_lab),
    ("nanite_factory", Kind::Building, works::nanite_factory),
    ("terraformer", Kind::Building, works::terraformer),
    ("missile_silo", Kind::Building, works::missile_silo),
    ("alliance_depot", Kind::Building, works::alliance_depot),
    ("space_dock", Kind::Dock, works::space_dock),
    ("lunar_base", Kind::MoonBuilding, works::lunar_base),
    ("sensor_phalanx", Kind::MoonBuilding, works::sensor_phalanx),
    ("jump_gate", Kind::MoonBuilding, works::jump_gate),
    ("metal", Kind::Resource, |_| resources::metal()),
    ("crystal", Kind::Resource, |_| resources::crystals()),
    ("deuterium", Kind::Resource, |_| resources::deuterium()),
    ("energy", Kind::Resource, |_| resources::energy()),
    ("dark_matter", Kind::Resource, |_| resources::dark_matter()),
    ("energy_technology", Kind::Research, |_| {
        research::energy_technology()
    }),
    ("laser_technology", Kind::Research, |_| {
        research::laser_technology()
    }),
    ("ion_technology", Kind::Research, |_| {
        research::ion_technology()
    }),
    ("hyperspace_technology", Kind::Research, |_| {
        research::hyperspace_technology()
    }),
    ("plasma_technology", Kind::Research, |_| {
        research::plasma_technology()
    }),
    ("combustion_drive", Kind::Research, |_| {
        research::combustion_drive()
    }),
    ("impulse_drive", Kind::Research, |_| {
        research::impulse_drive()
    }),
    ("hyperspace_drive", Kind::Research, |_| {
        research::hyperspace_drive()
    }),
    ("espionage_technology", Kind::Research, |_| {
        research::espionage_technology()
    }),
    ("computer_technology", Kind::Research, |_| {
        research::computer_technology()
    }),
    ("astrophysics", Kind::Research, |_| research::astrophysics()),
    ("intergalactic_research_network", Kind::Research, |_| {
        research::intergalactic_research_network()
    }),
    ("graviton_technology", Kind::Research, |_| {
        research::graviton_technology()
    }),
    ("weapons_technology", Kind::Research, |_| {
        research::weapons_technology()
    }),
    ("shielding_technology", Kind::Research, |_| {
        research::shielding_technology()
    }),
    ("armour_technology", Kind::Research, |_| {
        research::armour_technology()
    }),
    ("commander", Kind::Officer, |_| research::commander()),
    ("admiral", Kind::Officer, |_| research::admiral()),
    ("engineer", Kind::Officer, |_| research::engineer()),
    ("geologist", Kind::Officer, |_| research::geologist()),
    ("technocrat", Kind::Officer, |_| research::technocrat()),
    ("ground_desert", Kind::Ground, |_| grounds::desert()),
    ("ground_green", Kind::Ground, |_| grounds::green()),
    ("ground_ice", Kind::Ground, |_| grounds::ice()),
    ("ground_rock", Kind::Ground, |_| grounds::rocky()),
    ("ground_lava", Kind::Ground, |_| grounds::lava()),
    ("ground_moon", Kind::Ground, |_| grounds::moon()),
    ("ground_orbit", Kind::Ground, |_| grounds::orbit()),
    ("site_1", Kind::Prop, |_| works::site(1)),
    ("site_2", Kind::Prop, |_| works::site(2)),
    ("site_3", Kind::Prop, |_| works::site(3)),
    ("slip_empty", Kind::Prop, |_| works::slip(false)),
    ("slip_busy", Kind::Prop, |_| works::slip(true)),
    ("crane", Kind::Prop, |_| works::crane()),
    ("mast_crane", Kind::Prop, |_| works::mast_crane()),
    ("hull_1", Kind::Prop, |_| works::unfinished(1)),
    ("hull_2", Kind::Prop, |_| works::unfinished(2)),
    ("hull_3", Kind::Prop, |_| works::unfinished(3)),
    ("debris_metal_1", Kind::Piece, |_| {
        defences::wreck_of_metal(1)
    }),
    ("debris_metal_2", Kind::Piece, |_| {
        defences::wreck_of_metal(2)
    }),
    ("debris_metal_3", Kind::Piece, |_| {
        defences::wreck_of_metal(3)
    }),
    ("debris_metal_4", Kind::Piece, |_| {
        defences::wreck_of_metal(4)
    }),
    ("debris_crystal_1", Kind::Piece, |_| {
        defences::wreck_of_crystal(1)
    }),
    ("debris_crystal_2", Kind::Piece, |_| {
        defences::wreck_of_crystal(2)
    }),
    ("debris_crystal_3", Kind::Piece, |_| {
        defences::wreck_of_crystal(3)
    }),
    ("debris_crystal_4", Kind::Piece, |_| {
        defences::wreck_of_crystal(4)
    }),
    ("debris_deuterium_1", Kind::Piece, |_| {
        defences::wreck_of_deuterium(1)
    }),
    ("debris_deuterium_2", Kind::Piece, |_| {
        defences::wreck_of_deuterium(2)
    }),
    ("debris_deuterium_3", Kind::Piece, |_| {
        defences::wreck_of_deuterium(3)
    }),
    ("debris_deuterium_4", Kind::Piece, |_| {
        defences::wreck_of_deuterium(4)
    }),
    ("engine_flame", Kind::Piece, |_| defences::engine_flame()),
    ("weld", Kind::Piece, |_| defences::weld()),
];

/// Real size of a sprite: the metres of one unit of its model. Doors and
/// lamps of the buildings are made for 60; ships are modelled about two units
/// long, whatever their size.
pub fn metres_of_a_unit(key: &str, kind: Kind) -> f32 {
    match (key, kind) {
        ("espionage_probe", _) => 1.5,
        ("solar_satellite", _) => 8.0,
        ("light_fighter", _) => 9.0,
        ("heavy_fighter", _) => 12.0,
        ("small_cargo", _) => 25.0,
        ("large_cargo", _) => 50.0,
        ("bomber", _) => 60.0,
        ("recycler", _) => 65.0,
        ("salvager", _) => 170.0,
        ("surveyor", _) => 32.0,
        ("excavator", _) => 15.0,
        ("cruiser", _) => 80.0,
        ("colony_ship", _) => 110.0,
        ("battlecruiser", _) => 130.0,
        ("battleship", _) => 160.0,
        ("destroyer", _) => 200.0,
        ("deathstar", _) => 5_000.0,
        ("weld" | "engine_flame", _) => 4.0,
        ("small_shield_dome" | "large_shield_dome", _) => 60.0,
        (_, Kind::Defence) => 22.0,
        (_, Kind::Piece) => 10.0,
        _ => 60.0,
    }
}

pub fn subject(key: &str) -> Option<&'static Subject> {
    SUBJECTS.iter().find(|(name, _, _)| *name == key)
}
