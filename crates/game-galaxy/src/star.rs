//! The star of a system.
//!
//! It is not stored: universe, galaxy and system give the same star for good.
//! It changes no number of the game. The temperature of a planet follows from
//! its position alone (PLN-003), so a brighter star has wider orbits instead of
//! hotter planets.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StarClass {
    RedDwarf,
    Orange,
    Yellow,
    YellowWhite,
    White,
    BlueWhite,
    RedGiant,
}

impl StarClass {
    /// One letter, as astronomers use them; a giant gets its own.
    pub const fn letter(self) -> char {
        match self {
            StarClass::RedDwarf => 'M',
            StarClass::Orange => 'K',
            StarClass::Yellow => 'G',
            StarClass::YellowWhite => 'F',
            StarClass::White => 'A',
            StarClass::BlueWhite => 'B',
            StarClass::RedGiant => 'R',
        }
    }
}

struct Range {
    class: StarClass,
    /// How many of 100 systems have one.
    share: u64,
    /// Surface in kelvin.
    kelvin: (u32, u32),
    /// Radius in thousandths of the sun's.
    radius: (u32, u32),
}

/// Real stars are mostly red dwarfs. Here the others are more frequent, so that
/// neighbouring systems look different.
const RANGES: [Range; 7] = [
    range(StarClass::RedDwarf, 24, (2_900, 3_700), (250, 550)),
    range(StarClass::Orange, 24, (3_900, 5_100), (650, 850)),
    range(StarClass::Yellow, 20, (5_300, 5_950), (900, 1_100)),
    range(StarClass::YellowWhite, 13, (6_050, 7_200), (1_150, 1_500)),
    range(StarClass::White, 8, (7_600, 9_800), (1_600, 2_200)),
    range(StarClass::BlueWhite, 4, (11_000, 17_000), (2_600, 4_200)),
    range(StarClass::RedGiant, 7, (3_400, 4_400), (9_000, 26_000)),
];

const fn range(class: StarClass, share: u64, kelvin: (u32, u32), radius: (u32, u32)) -> Range {
    Range {
        class,
        share,
        kelvin,
        radius,
    }
}

/// Middle temperature of the positions 1 to 15 in degrees Celsius: halfway
/// between the coldest minimum and the hottest maximum of
/// `database/sql/steps/124_planet_traits.sql`.
const MIDDLE_CELSIUS: [i32; 15] = [
    220, 170, 120, 70, 60, 50, 40, 30, 20, 10, 0, -10, -50, -90, -130,
];

const SUN_KELVIN: f64 = 5_772.0;
/// A dark ball one astronomical unit from the sun is this warm.
const KELVIN_AT_EARTH: f64 = 278.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Star {
    pub class: StarClass,
    /// Surface temperature in kelvin.
    pub kelvin: u32,
    /// Radius in thousandths of the sun's.
    pub radius: u32,
}

impl Star {
    pub fn of(universe: i64, galaxy: i32, system: i32) -> Star {
        let mut state = 0x756e_6976_6572_7375_u64;
        for part in [universe, i64::from(galaxy), i64::from(system)] {
            state = mixed(state ^ part.cast_unsigned());
        }
        let mut chance = state % 100;
        let mut chosen = &RANGES[0];
        for range in &RANGES {
            chosen = range;
            if chance < range.share {
                break;
            }
            chance -= range.share;
        }
        // Hotter stars of a class are the larger ones, give or take a little.
        let size = mixed(state) % 1_001;
        let beside = (size + mixed(state ^ 1) % 201)
            .saturating_sub(100)
            .min(1_000);
        let between =
            |(from, to): (u32, u32), part: u64| from + (u64::from(to - from) * part / 1_000) as u32;
        Star {
            class: chosen.class,
            kelvin: between(chosen.kelvin, size),
            radius: between(chosen.radius, beside),
        }
    }

    /// Light in units of the sun's.
    pub fn luminosity(&self) -> f64 {
        let radius = f64::from(self.radius) / 1_000.0;
        let warmth = f64::from(self.kelvin) / SUN_KELVIN;
        radius * radius * warmth * warmth * warmth * warmth
    }

    /// Distance of a position in astronomical units: where this star makes a
    /// planet as warm as its position says. Positions after the fifteenth lie
    /// ever further out.
    pub fn orbit(&self, position: i32) -> f64 {
        let last = MIDDLE_CELSIUS.len() as i32;
        let place = position.clamp(1, last);
        let kelvin = f64::from(MIDDLE_CELSIUS[(place - 1) as usize]) + 273.15;
        let warmth = KELVIN_AT_EARTH / kelvin;
        let beyond = f64::from((position - last).max(0));
        self.luminosity().sqrt() * warmth * warmth * (1.0 + 0.3 * beyond)
    }
}

/// The step of splitmix64: neighbouring numbers give unrelated ones.
const fn mixed(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn all(universe: i64) -> impl Iterator<Item = Star> {
        (1..=9)
            .flat_map(move |galaxy| (1..=499).map(move |system| Star::of(universe, galaxy, system)))
    }

    #[test]
    fn a_system_keeps_its_star() {
        // Known values: a change here would change the sky of running universes.
        let known = [(1, 1, 1), (1, 9, 499), (42, 3, 250)].map(|(universe, galaxy, system)| {
            let star = Star::of(universe, galaxy, system);
            (star.class, star.kelvin, star.radius)
        });
        assert_eq!(
            known,
            [
                (StarClass::White, 7_883, 1_735),
                (StarClass::Yellow, 5_827, 1_044),
                (StarClass::RedDwarf, 3_453, 428),
            ]
        );
        assert!(all(1).zip(all(2)).filter(|(one, two)| one == two).count() < 50);
        let neighbours = (1..499)
            .filter(|system| Star::of(1, 1, *system) == Star::of(1, 1, system + 1))
            .count();
        assert!(neighbours < 5, "{neighbours}");
    }

    #[test]
    fn every_class_is_as_frequent_as_planned() {
        assert_eq!(RANGES.iter().map(|range| range.share).sum::<u64>(), 100);
        let mut found = BTreeMap::new();
        for star in all(7) {
            *found.entry(star.class).or_insert(0_u32) += 1;
        }
        for range in &RANGES {
            let share = f64::from(found[&range.class]) * 100.0 / (9.0 * 499.0);
            assert!(
                (share - range.share as f64).abs() < 2.5,
                "{:?}: {share}",
                range.class
            );
        }
    }

    #[test]
    fn stars_have_the_light_of_their_class() {
        for star in all(3) {
            let range = RANGES
                .iter()
                .find(|range| range.class == star.class)
                .unwrap();
            assert!((range.kelvin.0..=range.kelvin.1).contains(&star.kelvin));
            assert!((range.radius.0..=range.radius.1).contains(&star.radius));
            let light = star.luminosity();
            let expected = match star.class {
                StarClass::RedDwarf => 0.003..0.06,
                StarClass::Orange => 0.08..0.45,
                StarClass::Yellow => 0.55..1.4,
                StarClass::YellowWhite => 1.5..5.6,
                StarClass::White => 7.0..42.0,
                StarClass::BlueWhite => 85.0..1_400.0,
                StarClass::RedGiant => 9.0..240.0,
            };
            assert!(expected.contains(&light), "{star:?}: {light}");
        }
    }

    #[test]
    fn orbits_lie_in_order_and_fit_the_temperature() {
        for star in all(5) {
            let orbits: Vec<f64> = (1..=17).map(|position| star.orbit(position)).collect();
            assert!(orbits.windows(2).all(|two| two[0] < two[1]), "{star:?}");
            // The first planet is well outside its star; the sun's radius is
            // 0.00465 astronomical units.
            assert!(orbits[0] > 2.0 * 0.00465 * f64::from(star.radius) / 1_000.0);
        }
        let sun = Star {
            class: StarClass::Yellow,
            kelvin: 5_772,
            radius: 1_000,
        };
        assert!((sun.luminosity() - 1.0).abs() < 1e-9);
        // 10 degrees on average belong close to the orbit of the earth.
        assert!((0.9..1.0).contains(&sun.orbit(10)), "{}", sun.orbit(10));
    }
}
