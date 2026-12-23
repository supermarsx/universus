//! The pictures the game shows, each fully described by a [`PictureSpec`].
//!
//! The gateway names pictures, the worker draws them and the base set has one
//! per family. All three use this list, so none can know a view the others do
//! not.

use image::RgbaImage;

use crate::vista::{orbital_view_beside, surface_view_beside};
use crate::{
    known_planet_archetype_keys, render_globe, GlobeFamily, GlobePhase, GlobeScene,
    PlanetVisualProfile, ProfileSeedInput, RenderExecutionMode, RenderOptions, RenderSize,
    SurfaceScene, MAX_DEVELOPMENT,
};

const CATALOG_PREFIX: &str = "catalog.archetype.";

/// A view and its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureKind {
    Globe128,
    Globe512,
    Orbit1280,
    Orbit1920,
    Surface1280,
    Surface1920,
    Globe64,
    Globe256,
    Globe1024,
}

impl PictureKind {
    /// New ones go to the end: addresses that are already in use hold the place.
    pub const ALL: [Self; 9] = [
        Self::Globe128,
        Self::Globe512,
        Self::Orbit1280,
        Self::Orbit1920,
        Self::Surface1280,
        Self::Surface1920,
        Self::Globe64,
        Self::Globe256,
        Self::Globe1024,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Globe64 => "globe-64",
            Self::Globe128 => "globe-128",
            Self::Globe256 => "globe-256",
            Self::Globe512 => "globe-512",
            Self::Globe1024 => "globe-1024",
            Self::Orbit1280 => "orbit-1280",
            Self::Orbit1920 => "orbit-1920",
            Self::Surface1280 => "surface-1280",
            Self::Surface1920 => "surface-1920",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }

    pub const fn size(self) -> RenderSize {
        let (width, height) = match self {
            Self::Globe64 => (64, 64),
            Self::Globe128 => (128, 128),
            Self::Globe256 => (256, 256),
            Self::Globe512 => (512, 512),
            Self::Globe1024 => (1024, 1024),
            Self::Orbit1280 | Self::Surface1280 => (1280, 480),
            Self::Orbit1920 | Self::Surface1920 => (1920, 720),
        };
        RenderSize { width, height }
    }

    /// Whether the picture has transparent parts.
    pub const fn is_globe(self) -> bool {
        matches!(
            self,
            Self::Globe64 | Self::Globe128 | Self::Globe256 | Self::Globe512 | Self::Globe1024
        )
    }
}

/// Everything that decides what a picture shows, except the renderer version.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PictureSpec {
    pub kind: PictureKind,
    /// Key without the prefix `catalog.archetype.`.
    pub archetype: &'static str,
    /// Of a moon: the archetype of its planet, which the wide views show beside
    /// it. Without it some planet is there.
    pub parent: Option<&'static str>,
    pub seed: u64,
    pub phase: GlobePhase,
    /// 0 to [`MAX_DEVELOPMENT`].
    pub development: u8,
}

/// The renderer's own copy of an archetype key, with or without the prefix.
pub fn known_archetype(key: &str) -> Option<&'static str> {
    let key = key.strip_prefix(CATALOG_PREFIX).unwrap_or(key);
    known_planet_archetype_keys()
        .filter_map(|known| known.strip_prefix(CATALOG_PREFIX))
        .find(|known| *known == key)
}

/// Reads what [`PictureSpec::body`] wrote: the archetype and that of the planet.
pub fn known_body(body: &str) -> Option<(&'static str, Option<&'static str>)> {
    match body.split_once('@') {
        None => Some((known_archetype(body)?, None)),
        Some((moon, planet)) => Some((known_archetype(moon)?, Some(known_archetype(planet)?))),
    }
}

pub const MOON_ARCHETYPES: [&str; 3] = ["captured-moon", "exomoon", "dwarf-asteroid-like"];

/// The kind of moon a seed stands for.
pub fn moon_archetype(seed: u64) -> &'static str {
    // The low bits also place its craters; these are not used elsewhere.
    MOON_ARCHETYPES[((seed >> 40) % 8 / 3) as usize]
}

impl PictureSpec {
    /// The archetype, with a moon that of its planet too: `exomoon@ocean`.
    pub fn body(&self) -> String {
        match self.parent {
            None => self.archetype.to_string(),
            Some(planet) => format!("{}@{planet}", self.archetype),
        }
    }

    pub fn profile(&self) -> PlanetVisualProfile {
        PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(self.seed)
                .with_archetype_key(format!("{CATALOG_PREFIX}{}", self.archetype)),
        )
    }

    pub fn family(&self) -> GlobeFamily {
        GlobeFamily::of(&self.profile())
    }

    /// The same bytes for the same spec, whatever the number of threads.
    pub fn draw(&self, mode: RenderExecutionMode) -> RgbaImage {
        let (profile, size) = (self.profile(), self.kind.size());
        let development = self.development.min(MAX_DEVELOPMENT);
        match self.kind {
            PictureKind::Globe64
            | PictureKind::Globe128
            | PictureKind::Globe256
            | PictureKind::Globe512
            | PictureKind::Globe1024 => render_globe(
                &profile,
                size.width,
                RenderOptions::standard(),
                GlobeScene {
                    phase: self.phase,
                    development,
                },
                mode,
            ),
            PictureKind::Orbit1280 | PictureKind::Orbit1920 => {
                orbital_view_beside(&profile, self.parent, size, development, mode)
            }
            PictureKind::Surface1280 | PictureKind::Surface1920 => surface_view_beside(
                &profile,
                self.parent,
                size,
                SurfaceScene {
                    night: self.phase == GlobePhase::Night,
                    development,
                },
                mode,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_name_the_size_that_is_drawn() {
        for kind in PictureKind::ALL {
            assert_eq!(PictureKind::from_key(kind.key()), Some(kind));
            assert!(kind.key().ends_with(&kind.size().width.to_string()));
        }
        assert_eq!(PictureKind::from_key("globe-4096"), None);
    }

    #[test]
    fn img_003_every_size_of_the_specification_is_there() {
        let sizes = |globe: bool| {
            let mut sizes = PictureKind::ALL
                .into_iter()
                .filter(|kind| kind.is_globe() == globe)
                .map(|kind| (kind.size().width, kind.size().height))
                .collect::<Vec<_>>();
            sizes.sort_unstable();
            sizes
        };
        assert_eq!(
            sizes(true),
            [64, 128, 256, 512, 1024].map(|side| (side, side))
        );
        // Two banners, from orbit and from the surface.
        assert_eq!(
            sizes(false),
            [(1280, 480), (1280, 480), (1920, 720), (1920, 720)]
        );
        // The same planet at every size, and the smallest is really drawn.
        let picture = PictureSpec {
            kind: PictureKind::Globe64,
            archetype: "ocean",
            parent: None,
            seed: 7,
            phase: GlobePhase::Day,
            development: 0,
        }
        .draw(RenderExecutionMode::Automatic);
        assert_eq!(picture.dimensions(), (64, 64));
        assert_eq!(picture.get_pixel(0, 0)[3], 0);
        assert_eq!(picture.get_pixel(32, 32)[3], 255);
    }

    #[test]
    fn archetypes_are_found_with_and_without_the_prefix() {
        assert_eq!(known_archetype("ocean"), Some("ocean"));
        assert_eq!(known_archetype("catalog.archetype.ocean"), Some("ocean"));
        assert_eq!(known_archetype("ocean "), None);
    }

    #[test]
    fn every_moon_is_drawn_as_a_moon() {
        let mut seen = std::collections::BTreeSet::new();
        for index in 0..64_u64 {
            let seed = index << 38;
            let spec = PictureSpec {
                kind: PictureKind::Globe128,
                archetype: known_archetype(moon_archetype(seed)).unwrap(),
                parent: None,
                seed,
                phase: GlobePhase::Day,
                development: 0,
            };
            assert_eq!(spec.family(), GlobeFamily::Moon);
            seen.insert(spec.archetype);
        }
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn the_planet_beside_a_moon_is_its_own() {
        let spec = |kind, parent| PictureSpec {
            kind,
            archetype: "exomoon",
            parent,
            seed: 77,
            phase: GlobePhase::Day,
            development: 0,
        };
        for kind in [PictureKind::Orbit1280, PictureKind::Surface1280] {
            let [ocean, lava, again] = ["ocean", "lava-magma", "ocean"]
                .map(|planet| spec(kind, Some(planet)).draw(RenderExecutionMode::Automatic));
            assert!(ocean == again && ocean != lava, "{}", kind.key());
            // The moon itself stays: only a small part of the picture differs.
            let same = ocean.pixels().zip(lava.pixels()).filter(|(a, b)| a == b);
            assert!(same.count() * 10 > ocean.pixels().count() * 8);
        }
        for parent in [None, Some("ocean")] {
            let body = spec(PictureKind::Orbit1280, parent).body();
            assert_eq!(known_body(&body), Some(("exomoon", parent)));
        }
        assert_eq!(known_body("exomoon@cheese"), None);
        // `planet_images.archetype` has room for this.
        let longest = |keys: &mut dyn Iterator<Item = &'static str>| keys.map(str::len).max();
        let planets = longest(&mut known_planet_archetype_keys().filter_map(known_archetype));
        let moons = longest(&mut MOON_ARCHETYPES.into_iter());
        assert!(planets.unwrap() + moons.unwrap() < 64);
    }
}
