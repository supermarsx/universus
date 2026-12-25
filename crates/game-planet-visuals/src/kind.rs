//! What a player calls a planet or moon. It follows from the same archetype
//! that decides its picture, so the name and the picture cannot disagree.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::{
    known_archetype, known_planet_archetype_keys, GlobeFamily, PlanetVisualProfile,
    ProfileSeedInput,
};

/// One for each family of pictures. Three temperate worlds look so different
/// that they have names of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorldKind {
    Rocky,
    Moon,
    Temperate,
    Jungle,
    Steppe,
    Tundra,
    Ocean,
    Desert,
    Ice,
    GasGiant,
    IceGiant,
    Lava,
    Sulfur,
    Clouded,
    Carbon,
    Haze,
    Twilight,
    City,
}

impl WorldKind {
    pub const ALL: [Self; 18] = [
        Self::Rocky,
        Self::Moon,
        Self::Temperate,
        Self::Jungle,
        Self::Steppe,
        Self::Tundra,
        Self::Ocean,
        Self::Desert,
        Self::Ice,
        Self::GasGiant,
        Self::IceGiant,
        Self::Lava,
        Self::Sulfur,
        Self::Clouded,
        Self::Carbon,
        Self::Haze,
        Self::Twilight,
        Self::City,
    ];

    /// The last part of its text key, `gameplay.world.<key>`.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Rocky => "rocky",
            Self::Moon => "moon",
            Self::Temperate => "temperate",
            Self::Jungle => "jungle",
            Self::Steppe => "steppe",
            Self::Tundra => "tundra",
            Self::Ocean => "ocean",
            Self::Desert => "desert",
            Self::Ice => "ice",
            Self::GasGiant => "gas_giant",
            Self::IceGiant => "ice_giant",
            Self::Lava => "lava",
            Self::Sulfur => "sulfur",
            Self::Clouded => "clouded",
            Self::Carbon => "carbon",
            Self::Haze => "haze",
            Self::Twilight => "twilight",
            Self::City => "city",
        }
    }

    /// For an archetype of the renderer, with or without its prefix.
    pub fn of(archetype: &str) -> Option<Self> {
        static KNOWN: LazyLock<HashMap<&'static str, WorldKind>> = LazyLock::new(|| {
            known_planet_archetype_keys()
                .filter_map(|key| Some((known_archetype(key)?, WorldKind::drawn(key))))
                .collect()
        });
        KNOWN.get(known_archetype(archetype)?).copied()
    }

    fn drawn(key: &str) -> Self {
        match known_archetype(key) {
            Some("swamp-jungle") => return Self::Jungle,
            Some("low-water") => return Self::Steppe,
            Some("ice-age") => return Self::Tundra,
            _ => {}
        }
        let profile =
            PlanetVisualProfile::from_seed_input(ProfileSeedInput::new(1).with_archetype_key(key));
        Self::of_family(GlobeFamily::of(&profile))
    }

    pub const fn of_family(family: GlobeFamily) -> Self {
        match family {
            GlobeFamily::Rocky => Self::Rocky,
            GlobeFamily::Moon => Self::Moon,
            GlobeFamily::Temperate => Self::Temperate,
            GlobeFamily::Ocean => Self::Ocean,
            GlobeFamily::Desert => Self::Desert,
            GlobeFamily::Ice => Self::Ice,
            GlobeFamily::GasGiant => Self::GasGiant,
            GlobeFamily::IceGiant => Self::IceGiant,
            GlobeFamily::Lava => Self::Lava,
            GlobeFamily::Sulfur => Self::Sulfur,
            GlobeFamily::Clouded => Self::Clouded,
            GlobeFamily::Carbon => Self::Carbon,
            GlobeFamily::Exotic => Self::Haze,
            GlobeFamily::Eyeball => Self::Twilight,
            GlobeFamily::City => Self::City,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_archetype_has_the_name_of_its_picture() {
        let mut seen = BTreeSet::new();
        for key in known_planet_archetype_keys() {
            let kind = WorldKind::of(key).unwrap_or_else(|| panic!("{key}"));
            seen.insert(kind);
            // The family follows from the archetype alone, whatever the seed.
            for seed in [0, 7, 1 << 40, u64::MAX] {
                let family = GlobeFamily::of(&PlanetVisualProfile::from_seed_input(
                    ProfileSeedInput::new(seed).with_archetype_key(key),
                ));
                let wanted = WorldKind::of_family(family);
                let own = [WorldKind::Jungle, WorldKind::Steppe, WorldKind::Tundra];
                let fits =
                    kind == wanted || (wanted == WorldKind::Temperate && own.contains(&kind));
                assert!(fits, "{key}: {kind:?} is drawn as {family:?}");
            }
        }
        assert_eq!(seen, BTreeSet::from(WorldKind::ALL), "none is left over");
        assert_eq!(WorldKind::of("cheese"), None);
    }

    #[test]
    fn keys_differ() {
        let keys = BTreeSet::from(WorldKind::ALL.map(WorldKind::key));
        assert_eq!(keys.len(), WorldKind::ALL.len());
    }
}
