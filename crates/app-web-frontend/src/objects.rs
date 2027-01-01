//! Card portraits, resource illustrations and optional scene layers in `static/objects`.
//!
//! One digest covers the whole set. The script then needs no table with a digest
//! for each of several hundred files, only this one and a short list of keys.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

/// Name without ending, and the bytes.
static FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/objects.rs"));

static DIGEST: LazyLock<String> = LazyLock::new(|| {
    // Its keys are fixed, so every instance of a build agrees.
    let mut hasher = DefaultHasher::new();
    FILES.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
});

/// File name with digest, and the bytes.
pub(crate) fn files() -> impl Iterator<Item = (String, &'static [u8])> {
    FILES
        .iter()
        .map(|(name, bytes)| (format!("object-{}.{}.webp", served(name), *DIGEST), *bytes))
}

/// Large portraits for server-rendered examples on the public landing page.
pub(crate) fn example_url(key: &str) -> String {
    format!("/static/object-{key}-512.{}.webp", *DIGEST)
}

/// Compact object portraits for the player guide and resource details.
pub(crate) fn guide_url(key: &str) -> String {
    format!("/static/object-{key}-128.{}.webp", *DIGEST)
}

/// Tiny resource portraits reuse the same files as the resource details.
pub(crate) fn resource_url(name: &str) -> Option<String> {
    let key = match name {
        "metal" | "crystal" | "deuterium" | "energy" => name,
        "darkMatter" => "dark_matter",
        _ => return None,
    };
    Some(guide_url(key))
}

/// The address of a sprite names only the size for sharp screens.
fn served(name: &str) -> &str {
    if name.starts_with("layer-") {
        name.strip_suffix("-1x").unwrap_or(name)
    } else {
        name
    }
}

/// What `art.js` has to know: the digest and every key with its form.
fn known() -> String {
    list(FILES.iter().map(|(name, _)| *name), &DIGEST, METRES)
}

/// Width of the sprites: a line of metres and key for each.
static METRES: &str = include_str!(concat!(env!("OUT_DIR"), "/metres.txt"));

fn list<'a>(names: impl Iterator<Item = &'a str> + Clone, digest: &str, metres: &str) -> String {
    let metres: BTreeMap<&str, &str> = metres
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(metres, key)| (key, metres))
        .collect();
    let mut forms = BTreeMap::new();
    let portraits: BTreeSet<_> = names
        .clone()
        .filter(|name| name.contains("_night-"))
        .collect();
    for name in names.clone() {
        if name.starts_with("layer-") {
            let name = served(name);
            if name.ends_with("-2x") {
                continue;
            }
            let (key, _) = without_light(name);
            // Fire has a picture by day only.
            let both = ["day", "night"].iter().all(|light| {
                let wanted = format!("{key}-{light}");
                names
                    .clone()
                    .any(|other| other.starts_with("layer-") && served(other) == wanted)
            });
            forms.insert(
                if both { key } else { name }.to_owned(),
                if both { 'l' } else { 'p' },
            );
            continue;
        }
        let (name, _size) = name.rsplit_once('-').expect("name with size");
        // A night portrait is an alternate of its daytime key, never a new
        // catalogue entry. Publish it only when every responsive size exists.
        if name.ends_with("_night") {
            continue;
        }
        let (key, lit) = without_light(name);
        let staged = key
            .rsplit_once('-')
            .filter(|(_, stage)| matches!(*stage, "1" | "2" | "3"));
        match (staged, lit) {
            (Some((key, _)), _) => {
                forms.insert(key.to_owned(), 's');
            }
            (None, true) => {
                forms.insert(key.to_owned(), 'l');
            }
            (None, false) => {
                forms.entry(key.to_owned()).or_insert_with(|| {
                    let paired = [128, 256, 512]
                        .iter()
                        .all(|width| portraits.contains(format!("{key}_night-{width}").as_str()));
                    if paired {
                        'n'
                    } else {
                        'p'
                    }
                });
            }
        };
    }
    let mut text = format!("{digest}|");
    for (index, (key, form)) in forms.iter().enumerate() {
        let gap = if index == 0 { "" } else { " " };
        let wide = key
            .strip_prefix("layer-")
            .and_then(|key| metres.get(without_light(key).0))
            .unwrap_or(&"");
        let _ = write!(text, "{gap}{key}:{form}{wide}");
    }
    text
}

fn without_light(name: &str) -> (&str, bool) {
    match name.strip_suffix("-day").or(name.strip_suffix("-night")) {
        Some(key) => (key, true),
        None => (name, false),
    }
}

/// The script with the list of the pictures in its place.
pub(crate) fn filled(script: &str) -> String {
    script.replacen("@objects@", &known(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{CLIENT_JS, PUBLIC_JS};

    #[test]
    fn every_catalogue_symbol_and_resource_has_a_responsive_portrait() {
        let symbols = include_str!("../static/icons.svg");
        let subjects = symbols
            .split("<symbol id=\"")
            .skip(1)
            .filter_map(|line| line.split_once('"'))
            .filter_map(|(id, _)| id.split_once('-'))
            .filter(|(kind, _)| matches!(*kind, "b" | "t" | "u"))
            .map(|(_, key)| key)
            .chain(["metal", "crystal", "deuterium", "energy", "dark_matter"]);
        let mut count = 0;
        for key in subjects {
            for width in [128, 256, 512] {
                let expected = format!("{key}-{width}");
                assert!(
                    FILES.iter().any(|(name, bytes)| {
                        *name == expected && bytes.get(8..12) == Some(b"WEBP")
                    }),
                    "missing WebP for {expected}"
                );
            }
            count += 1;
        }
        assert!(count >= 64);
    }

    #[test]
    fn all_buildings_include_a_distinct_night_portrait() {
        let manifest = known();
        for line in include_str!("../static/icons.svg")
            .split("<symbol id=\"b-")
            .skip(1)
        {
            let key = line.split_once('"').unwrap().0;
            assert!(
                manifest.contains(&format!("{key}:n")),
                "{key} is missing a night portrait"
            );
            for width in [128, 256, 512] {
                let bytes = |suffix: &str| {
                    let expected = format!("{key}{suffix}-{width}");
                    FILES.iter().find(|(name, _)| *name == expected).unwrap().1
                };
                assert_eq!(&bytes("_night")[8..12], b"WEBP");
                assert!(bytes("") != bytes("_night"), "{key} at {width}px");
            }
        }
    }

    #[test]
    fn night_portraits_are_optional_and_require_all_sizes() {
        let names = [
            "metal_mine-128",
            "metal_mine-256",
            "metal_mine-512",
            "metal_mine_night-128",
            "metal_mine_night-256",
            "metal_mine_night-512",
        ];
        assert_eq!(list(names.into_iter(), "d1", ""), "d1|metal_mine:n");
        assert_eq!(
            list(names[..5].iter().copied(), "d1", ""),
            "d1|metal_mine:p"
        );
    }

    #[test]
    fn the_script_gets_the_list_once_and_it_is_short() {
        for script in [&CLIENT_JS, &PUBLIC_JS] {
            assert_eq!(script.matches("@objects@").count(), 1);
            assert!(!filled(script).contains("@objects@"));
        }
        let length = known().len();
        assert!(length <= 4 * 1024, "{length} bytes in every site.js");
    }

    #[test]
    fn a_name_gives_its_key_and_form() {
        assert_eq!(without_light("cruiser"), ("cruiser", false));
        assert_eq!(without_light("shipyard-2-night"), ("shipyard-2", true));
        assert_eq!(without_light("ground_ice-day"), ("ground_ice", true));
        let names = [
            "cruiser-128",
            "cruiser-256",
            "ground_ice-day-256",
            "ground_ice-night-256",
            "layer-cruiser-day-1x",
            "layer-cruiser-day-2x",
            "layer-cruiser-night-1x",
            "layer-cruiser-night-2x",
            "layer-weld-day-1x",
            "shipyard-1-day-256",
            "shipyard-3-night-512",
        ];
        assert_eq!(
            list(names.into_iter(), "d1", "174 cruiser\n9 weld\n"),
            "d1|cruiser:p ground_ice:l layer-cruiser:l174 layer-weld-day:p9 shipyard:s"
        );
        assert_eq!(served("layer-weld-day-1x"), "layer-weld-day");
        assert_eq!(served("layer-weld-day-2x"), "layer-weld-day-2x");
        assert_eq!(served("cruiser-128"), "cruiser-128");
    }
}
