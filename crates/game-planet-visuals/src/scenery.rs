//! What a page must know of a planet's two views to lay living things over them:
//! where the planet stands, from where the light comes, what the sky is like and
//! how long the day is. Nothing is drawn for it.

use crate::globe::{GlobeFamily, GlobePhase};
use crate::pictures::{PictureSpec, MOON_ARCHETYPES};
use crate::vista::{horizon_share, orbital_disc, surface_sun_is_right};
use crate::RenderSize;

/// A body's local light cycle. The stored seed and kind are stable across
/// picture sizes and development stages, so everyone sees the same local hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayCycle {
    pub length_seconds: u32,
    /// How far the day was at the beginning of the Unix time.
    pub offset_seconds: u32,
    pub tidally_locked: bool,
    pub moon: bool,
}

impl DayCycle {
    /// Colonies have a roughly Earth-length day, between 20 and 30 hours.
    pub fn of(seed: u64) -> Self {
        Self::between_hours(seed, 20, 30)
    }

    fn between_hours(seed: u64, min: u64, max: u64) -> Self {
        let length = min * 3600 + mixed(seed) % ((max - min) * 3600 + 1);
        Self {
            length_seconds: length as u32,
            // Draw longitude separately so fast rotation does not imply dawn.
            tidally_locked: false,
            moon: false,
            offset_seconds: (mixed(seed ^ 0xDA7) % length) as u32,
        }
    }
}

/// SplitMix64: neighbouring seeds have unrelated days.
fn mixed(seed: u64) -> u64 {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Both views, in shares of the width and height of the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scenery {
    /// The middle of the planet from orbit.
    pub disc_x: f32,
    pub disc_y: f32,
    /// In heights of the picture.
    pub disc_radius: f32,
    pub ringed: bool,
    /// Where the ground of the landscape ends, from the top.
    pub horizon: f32,
    /// Whether the sun of the landscape is on the right.
    pub sun_right: bool,
    /// How much of the sky clouds cover, 0 for worlds without weather.
    pub clouds: f32,
    /// Whether there is ground, and not only a deck of clouds.
    pub solid: bool,
}

impl PictureSpec {
    pub fn day_cycle(&self) -> DayCycle {
        // A public moon icon omits its parent. Use the same slower cycle
        // there as in the owner's wide surface and orbital views.
        if MOON_ARCHETYPES.contains(&self.archetype) {
            DayCycle {
                moon: true,
                ..DayCycle::between_hours(self.seed, 36, 96)
            }
        } else {
            DayCycle {
                tidally_locked: matches!(
                    self.archetype,
                    "tidally-locked-eyeball" | "twilight-belt"
                ),
                ..DayCycle::of(self.seed)
            }
        }
    }

    /// The same for both sizes of the views, day and night, and every stage of
    /// construction.
    pub fn scenery(&self) -> Scenery {
        const SIZE: RenderSize = RenderSize {
            width: 1280,
            height: 480,
        };
        let profile = self.profile();
        let family = GlobeFamily::of(&profile);
        let spec = family.spec(&profile, GlobePhase::Day.sun());
        let disc = orbital_disc(&profile, SIZE);
        let deck = matches!(family, GlobeFamily::GasGiant | GlobeFamily::IceGiant);
        Scenery {
            disc_x: disc.x / SIZE.width as f32,
            disc_y: disc.y / SIZE.height as f32,
            disc_radius: disc.radius / SIZE.height as f32,
            ringed: profile.ringed,
            horizon: horizon_share(SIZE, deck),
            sun_right: surface_sun_is_right(&profile),
            clouds: if spec.air.is_visible() {
                spec.clouds.coverage.clamp(0.0, 1.0)
            } else {
                0.0
            },
            solid: !deck,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pictures::PictureKind;

    fn spec(archetype: &'static str, seed: u64) -> PictureSpec {
        PictureSpec {
            kind: PictureKind::Orbit1280,
            archetype,
            parent: None,
            seed,
            phase: GlobePhase::Day,
            development: 0,
        }
    }

    #[test]
    fn tidal_lock_is_independent_of_seed() {
        for key in ["tidally-locked-eyeball", "twilight-belt"] {
            for seed in 0..10 {
                let day = spec(key, seed).day_cycle();
                assert!(day.tidally_locked && !day.moon);
            }
        }
    }
    #[test]
    fn a_day_follows_from_the_seed_and_no_two_neighbours_share_it() {
        let days = (0..500).map(DayCycle::of).collect::<Vec<_>>();
        for (seed, day) in days.iter().enumerate() {
            assert_eq!(*day, DayCycle::of(seed as u64));
            assert!((20 * 3600..=30 * 3600).contains(&day.length_seconds));
            assert!(day.offset_seconds < day.length_seconds);
        }
        let lengths = days
            .iter()
            .map(|day| day.length_seconds)
            .collect::<std::collections::BTreeSet<_>>();
        assert!(lengths.len() > 480, "{}", lengths.len());
        let short = days.iter().filter(|day| day.length_seconds < 25 * 3600);
        assert!((200..300).contains(&short.count()));
        // Fixed: a change would move the sun over every planet at once.
        assert_eq!(
            DayCycle::of(1),
            DayCycle {
                length_seconds: 79_723,
                offset_seconds: 17_405,
                tidally_locked: false,
                moon: false
            }
        );
    }

    #[test]
    fn slow_moon_days_match_in_the_map_and_surface_views() {
        for key in MOON_ARCHETYPES {
            for seed in 0..100 {
                let mut moon = spec(key, seed);
                moon.kind = PictureKind::Globe128;
                let day = moon.day_cycle();
                assert!(day.moon && !day.tidally_locked);
                assert!((36 * 3600..=96 * 3600).contains(&day.length_seconds));
                assert!(day.offset_seconds < day.length_seconds);
                moon.kind = PictureKind::Surface1920;
                moon.phase = GlobePhase::Night;
                moon.development = 4;
                moon.parent = Some("earth-like");
                assert_eq!(day, moon.day_cycle());
                assert_eq!(spec("earth-like", seed).day_cycle(), DayCycle::of(seed));
            }
        }
    }

    #[test]
    fn weather_and_ground_are_those_of_the_kind() {
        for (key, clouds, solid) in [
            ("earth-like", true, true),
            ("mercury-like", false, true),
            ("captured-moon", false, true),
            ("banded-gas-giant", true, false),
        ] {
            let scenery = spec(key, 7).scenery();
            assert_eq!(scenery.solid, solid, "{key}");
            if solid {
                assert_eq!(scenery.clouds > 0.0, clouds, "{key}");
            }
            assert!((0.3..0.5).contains(&scenery.horizon), "{key}");
            assert!((0.6..0.8).contains(&scenery.disc_x), "{key}");
        }
    }
}
