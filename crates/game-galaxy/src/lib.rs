//! Galaxy map rules: which coordinates exist and which free one is nearest.
//! The map itself is in the database; nothing here holds planets.
#![forbid(unsafe_code)]

mod star;

use std::fmt;

use serde::{Deserialize, Serialize};

pub use star::{Star, StarClass};

/// Size of a universe. Every coordinate counts from 1. The slot behind the last
/// position is the expedition target and never holds a planet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalaxyConfig {
    pub max_galaxies: i32,
    pub max_systems: i32,
    pub max_positions: i32,
}

impl Default for GalaxyConfig {
    fn default() -> Self {
        Self {
            max_galaxies: 9,
            max_systems: 499,
            max_positions: 15,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Coordinates {
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
}

impl Coordinates {
    pub const fn new(galaxy: i32, system: i32, position: i32) -> Self {
        Self {
            galaxy,
            system,
            position,
        }
    }
}

impl fmt::Display for Coordinates {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "[{}:{}:{}]",
            self.galaxy, self.system, self.position
        )
    }
}

/// A coordinate that does not exist in the universe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfBounds {
    pub field: &'static str,
    pub value: i32,
    pub max: i32,
}

impl fmt::Display for OutOfBounds {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} must be between 1 and {}, not {}",
            self.field, self.max, self.value
        )
    }
}

impl std::error::Error for OutOfBounds {}

fn within(field: &'static str, value: i32, max: i32) -> Result<(), OutOfBounds> {
    if (1..=max).contains(&value) {
        Ok(())
    } else {
        Err(OutOfBounds { field, value, max })
    }
}

pub fn validate_system(galaxy: i32, system: i32, config: &GalaxyConfig) -> Result<(), OutOfBounds> {
    within("galaxy", galaxy, config.max_galaxies)?;
    within("system", system, config.max_systems)
}

pub fn validate_coordinates(at: Coordinates, config: &GalaxyConfig) -> Result<(), OutOfBounds> {
    validate_system(at.galaxy, at.system, config)?;
    within("position", at.position, config.max_positions)
}

/// Flight distance to another system (FLT-005).
fn system_distance(from: Coordinates, galaxy: i32, system: i32) -> i64 {
    let galaxies = i64::from((from.galaxy - galaxy).abs());
    if galaxies > 0 {
        20_000 * galaxies
    } else {
        2_700 + 95 * i64::from((from.system - system).abs())
    }
}

/// The free position with the shortest flight from `from`. Equal distances are
/// settled by the closest system number, then position, then the lower
/// coordinate, so the answer never depends on the order of the input.
pub fn nearest_free_position(
    from: Coordinates,
    config: &GalaxyConfig,
    is_free: impl Fn(Coordinates) -> bool,
) -> Option<Coordinates> {
    let mut positions = (1..=config.max_positions).collect::<Vec<_>>();
    positions.sort_by_key(|position| ((position - from.position).abs(), *position));
    let free_in = |galaxy, system| {
        positions
            .iter()
            .map(|position| Coordinates::new(galaxy, system, *position))
            .find(|candidate| is_free(*candidate))
    };
    if let Some(found) = free_in(from.galaxy, from.system) {
        return Some(found);
    }

    // Outwards in both directions. No distance within the galaxy equals one to
    // another galaxy, so the two walks only have to take turns.
    let reach = (from.system - 1).max(config.max_systems - from.system);
    let free_at = |galaxies: [i32; 2], away: i32| {
        let sides = [from.system - away, from.system + away];
        galaxies
            .into_iter()
            .enumerate()
            .filter(|(index, galaxy)| *index == 0 || *galaxy != galaxies[0])
            .flat_map(|(_, galaxy)| {
                let both = if away == 0 { 1 } else { 2 };
                sides.into_iter().take(both).map(move |side| (galaxy, side))
            })
            .filter(|(galaxy, system)| {
                (1..=config.max_galaxies).contains(galaxy)
                    && (1..=config.max_systems).contains(system)
            })
            .find_map(|(galaxy, system)| free_in(galaxy, system))
    };
    let mut away = 1;
    for galaxies in 1..config.max_galaxies {
        let ring = system_distance(from, from.galaxy + galaxies, from.system);
        while away <= reach && system_distance(from, from.galaxy, from.system + away) < ring {
            if let Some(found) = free_at([from.galaxy; 2], away) {
                return Some(found);
            }
            away += 1;
        }
        let both = [from.galaxy - galaxies, from.galaxy + galaxies];
        if let Some(found) = (0..=reach).find_map(|away| free_at(both, away)) {
            return Some(found);
        }
    }
    (away..=reach).find_map(|away| free_at([from.galaxy; 2], away))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const HOME: Coordinates = Coordinates::new(1, 100, 8);

    fn nearest(taken: &HashSet<Coordinates>) -> Option<Coordinates> {
        nearest_free_position(HOME, &GalaxyConfig::default(), |at| !taken.contains(&at))
    }

    fn system(galaxy: i32, system: i32) -> impl Iterator<Item = Coordinates> {
        (1..=15).map(move |position| Coordinates::new(galaxy, system, position))
    }

    #[test]
    fn only_coordinates_of_the_universe_are_valid() {
        let config = GalaxyConfig::default();
        for valid in [(1, 1, 1), (9, 499, 15)] {
            let at = Coordinates::new(valid.0, valid.1, valid.2);
            assert_eq!(validate_coordinates(at, &config), Ok(()));
        }
        for (at, field) in [
            ((0, 1, 1), "galaxy"),
            ((10, 1, 1), "galaxy"),
            ((1, 0, 1), "system"),
            ((1, 500, 1), "system"),
            ((1, 1, 0), "position"),
            ((1, 1, 16), "position"),
            ((i32::MIN, 1, 1), "galaxy"),
        ] {
            let error =
                validate_coordinates(Coordinates::new(at.0, at.1, at.2), &config).unwrap_err();
            assert_eq!(error.field, field);
        }
    }

    #[test]
    fn the_nearest_position_is_in_the_same_system_first() {
        let mut taken = HashSet::from([HOME]);
        assert_eq!(nearest(&taken), Some(Coordinates::new(1, 100, 7)));
        taken.insert(Coordinates::new(1, 100, 7));
        assert_eq!(nearest(&taken), Some(Coordinates::new(1, 100, 9)));
        taken.extend(system(1, 100).filter(|at| at.position != 15));
        assert_eq!(nearest(&taken), Some(Coordinates::new(1, 100, 15)));
    }

    #[test]
    fn a_full_system_leads_to_the_next_one() {
        let mut taken = system(1, 100).collect::<HashSet<_>>();
        assert_eq!(nearest(&taken), Some(Coordinates::new(1, 99, 8)));
        taken.extend(system(1, 99));
        assert_eq!(nearest(&taken), Some(Coordinates::new(1, 101, 8)));
    }

    /// Another galaxy costs 20,000, a system 183 away 20,085.
    #[test]
    fn another_galaxy_can_be_nearer_than_a_distant_system() {
        let taken = (1..=282)
            .flat_map(|number| system(1, number))
            .collect::<HashSet<_>>();
        assert_eq!(nearest(&taken), Some(Coordinates::new(2, 100, 8)));
        let taken = (1..=281)
            .flat_map(|number| system(1, number))
            .collect::<HashSet<_>>();
        assert_eq!(nearest(&taken), Some(Coordinates::new(1, 282, 8)));
    }

    /// The walk visits systems in the order in which sorting them would.
    #[test]
    fn the_walk_finds_what_a_sorted_search_finds() {
        let config = GalaxyConfig {
            max_galaxies: 6,
            max_systems: 499,
            max_positions: 3,
        };
        for seed in 0..300_i32 {
            let from = Coordinates::new(seed % 6 + 1, seed * 131 % 499 + 1, seed % 3 + 1);
            // Few places are free, so that the walk is long.
            let is_free = |at: Coordinates| {
                (at.galaxy * 7_919 + at.system * 104_729 + at.position * 31 + seed * 17)
                    % (seed * 40 + 1)
                    == 0
            };
            let sorted = (1..=6)
                .flat_map(|galaxy| (1..=499).map(move |system| (galaxy, system)))
                .flat_map(|(galaxy, system)| {
                    (1..=3).map(move |position| Coordinates::new(galaxy, system, position))
                })
                .filter(|at| is_free(*at))
                .min_by_key(|at| {
                    let home = (at.galaxy, at.system) == (from.galaxy, from.system);
                    (
                        !home,
                        system_distance(from, at.galaxy, at.system),
                        (at.system - from.system).abs(),
                        at.galaxy,
                        at.system,
                        (at.position - from.position).abs(),
                        at.position,
                    )
                });
            assert_eq!(
                nearest_free_position(from, &config, is_free),
                sorted,
                "{from:?}"
            );
        }
    }

    #[test]
    fn a_full_universe_has_no_free_position() {
        assert_eq!(
            nearest_free_position(HOME, &GalaxyConfig::default(), |_| false),
            None
        );
    }
}
