//! Which files there are, and which of them are out of date.
//!
//! The digest of a drawing covers the model, the view, the sizes and the source
//! of the engine. It is written beside the files, so whoever changes a model or
//! the engine learns which pictures have to be drawn again, without drawing.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use crate::models::icons::ICONS;
use crate::models::small::{small_view, SMALL};
use crate::models::{Kind, Subject, ICON_VIEW, SUBJECTS};
use crate::render::{Model, View};

/// The list of the files, in the folder with them.
pub const LIST: &str = "drawn.txt";

/// Width of the whole sprite in metres, by the key of the thing.
pub const METRES: &str = "metres.txt";

/// The parts of the crate that decide what a model looks like. Models are not
/// among them: they are in the digest themselves.
const ENGINE: &[&str] = &[
    include_str!("detail.rs"),
    include_str!("material.rs"),
    include_str!("math.rs"),
    include_str!("picture.rs"),
    include_str!("render.rs"),
    include_str!("shape.rs"),
    include_str!("smooth.rs"),
    include_str!("volume.rs"),
];

/// Never drawn smaller than this; small files are made from a larger picture.
/// The large ones are drawn at their own size, four times faster than twice
/// that size, and their edges are smooth from the samples.
const SMALLEST_SIDE: usize = 256;

/// One model from one side in one light, in several sizes.
pub struct Drawing {
    /// File name without size and extension.
    pub name: String,
    pub model: Model,
    pub view: View,
    pub sizes: &'static [u32],
    pub samples: usize,
    pub quality: u8,
}

impl Drawing {
    pub fn side(&self) -> usize {
        let largest = self.sizes.iter().max().map_or(0, |side| *side as usize);
        largest.max(SMALLEST_SIDE)
    }

    /// Pages choose a picture by its pixels. A sprite has a fixed place in the
    /// view of a home world, so there it is plain or for sharp screens.
    pub fn file(&self, size: u32) -> String {
        if !self.name.starts_with("layer-") {
            format!("{}-{size}.webp", self.name)
        } else if size == self.sizes[0] {
            format!("{}-1x.webp", self.name)
        } else {
            format!("{}-2x.webp", self.name)
        }
    }

    pub fn digest(&self) -> String {
        let mut sha = Sha256::new();
        for source in ENGINE {
            // A checkout on Windows may have other line ends.
            for line in source.lines() {
                sha.update(line.as_bytes());
                sha.update(b"\n");
            }
        }
        sha.update(format!(
            "{:?} {:?} {:?} {} {} {}",
            self.model,
            self.view,
            self.sizes,
            self.side(),
            self.samples,
            self.quality
        ));
        hexadecimal(&sha.finalize()[..12])
    }
}

/// Beyond this nobody sees a difference, even at twice the size.
const QUALITY: u8 = 90;

const LIGHTS: [(&str, bool); 2] = [("day", false), ("night", true)];

/// Everything that is drawn into files, in the order in which it is needed.
pub fn drawings() -> Vec<Drawing> {
    let mut all = Vec::new();
    for subject in SUBJECTS {
        for_the_home_world(subject, &mut all);
    }
    for subject in SUBJECTS {
        for_the_pages(subject, &mut all);
    }
    all
}

/// Cut out, from the side, for the view of a home world.
fn for_the_home_world(&(key, kind, make): &Subject, all: &mut Vec<Drawing>) {
    let sizes: &[u32] = match (key, kind) {
        ("deathstar", _) => &[256, 512],
        ("small_shield_dome" | "large_shield_dome", _) => &[512, 1024],
        ("weld", _) => &[64, 128],
        ("engine_flame", _) => &[128, 256],
        (_, Kind::Piece) => &[64, 128],
        (_, Kind::Ship | Kind::Station | Kind::Defence) => &[128, 256],
        (_, Kind::Building | Kind::MoonBuilding | Kind::Dock | Kind::Prop) => &[256, 512],
        (_, Kind::Missile | Kind::Resource | Kind::Research | Kind::Officer | Kind::Ground) => {
            return
        }
    };
    // The middle stage stands for a building of any level.
    let stage = if kind.stages() == 3 { 2 } else { 1 };
    for (light, night) in LIGHTS {
        // Fire looks the same at night.
        if night && matches!(key, "weld" | "engine_flame") {
            continue;
        }
        all.push(Drawing {
            name: format!("layer-{key}-{light}"),
            model: make(stage).alone(),
            view: kind.sprite(night),
            sizes,
            samples: 64,
            quality: QUALITY,
        });
        if kind == Kind::Defence {
            all.push(Drawing {
                name: format!("layer-orbit-{key}-{light}"),
                model: make(stage).alone(),
                view: kind.from_orbit(night),
                sizes: &[48, 96],
                samples: 64,
                quality: QUALITY,
            });
        }
    }
}

fn for_the_pages(&(key, kind, make): &Subject, all: &mut Vec<Drawing>) {
    // No page shows a resource larger than its icon, which has its own model.
    if matches!(kind, Kind::Prop | Kind::Piece | Kind::Resource) {
        return;
    }
    for stage in 1..=kind.stages() {
        for (light, night) in LIGHTS {
            if night && !kind.has_night() {
                continue;
            }
            let mut name = key.to_owned();
            if kind.stages() > 1 {
                let _ = write!(name, "-{stage}");
            }
            if kind.has_night() {
                let _ = write!(name, "-{light}");
            }
            all.push(Drawing {
                name,
                model: make(stage),
                view: kind.view(night),
                sizes: &[128, 256, 512, 1024],
                samples: 32,
                quality: QUALITY,
            });
        }
    }
}

/// The icons lie in two pictures. A browser loads the second only on a page
/// that shows one of its icons.
pub const ICON_SHEETS: [&str; 2] = ["core", "things"];
/// For the few places that show an icon at 44 to 64 pixels.
const ICON_LARGE: u32 = 128;
/// Pixels of an icon in the three pictures of a sheet: for plain screens, for
/// sharp ones, and the large one.
pub const ICON_SIDES: [u32; 3] = [28, 56, ICON_LARGE];
pub const ICON_COLUMNS: u32 = 12;

/// The icons of one sheet: the name with which pages ask, and the drawing.
pub fn icons(sheet: &str) -> Vec<Drawing> {
    let drawing = |name: String, model: Model, view: View| Drawing {
        name,
        model,
        view,
        sizes: &[ICON_LARGE],
        samples: 32,
        quality: QUALITY,
    };
    let is_core = |name: &str| !name.starts_with("l-");
    let mut all: Vec<_> = ICONS
        .iter()
        .filter(|(name, _)| is_core(name) == (sheet == "core"))
        .map(|(name, make)| drawing((*name).to_owned(), make(), ICON_VIEW))
        .collect();
    if sheet == "core" {
        return all;
    }
    for (key, kind, make) in SUBJECTS {
        let letter = match kind {
            Kind::Ship | Kind::Station | Kind::Missile | Kind::Defence => 'u',
            Kind::Building | Kind::MoonBuilding | Kind::Dock => 'b',
            Kind::Research => 't',
            Kind::Officer => 'o',
            Kind::Resource | Kind::Ground | Kind::Prop | Kind::Piece => continue,
        };
        let view = match kind {
            Kind::Building | Kind::MoonBuilding | Kind::Dock | Kind::Defence => ICON_VIEW,
            _ => View {
                margin: ICON_VIEW.margin,
                halo: false,
                ..kind.view(false)
            },
        };
        let name = format!("{letter}-{key}");
        all.push(match SMALL.iter().find(|(small, _)| small == key) {
            Some((_, make)) => drawing(name, make(), small_view(key)),
            // Drums and crates far about a thing would only make it small.
            None => drawing(name, make(1).alone(), view),
        });
    }
    all
}

/// One digest for a whole sheet.
pub fn sheet_digest(icons: &[Drawing]) -> String {
    let mut sha = Sha256::new();
    for icon in icons {
        sha.update(format!("{} {}\n", icon.name, icon.digest()));
    }
    hexadecimal(&sha.finalize()[..12])
}

/// Style rules that put the drawn icon in the place of the line icon. With
/// forced colours the line icon stays, because it follows the chosen colours.
pub fn icon_styles(sheets: &[(&str, Vec<Drawing>)]) -> String {
    let mut css = String::from(
        "/* Written by draw_objects of game-object-visuals. */\n@media not (forced-colors: active) {\n",
    );
    for (sheet, icons) in sheets {
        let rows = (icons.len() as u32).div_ceil(ICON_COLUMNS);
        let every: Vec<_> = icons
            .iter()
            .map(|icon| format!(".i-{}", icon.name))
            .collect();
        let every = format!(".icon:is({})", every.join(","));
        // Not `background`: this rule is stronger than those with the places,
        // and would put every icon at the start of the sheet.
        let _ = writeln!(
            css,
            "{every} {{ --large: url(static:icons-{sheet}-3.webp); background-image: image-set(url(static:icons-{sheet}-1.webp) 1x, url(static:icons-{sheet}-2.webp) 2x); background-repeat: no-repeat; background-size: {}% {}%; }}\n{every} > use {{ display: none; }}",
            ICON_COLUMNS * 100,
            rows * 100,
        );
        for (index, icon) in icons.iter().enumerate() {
            let part = |at: u32, count: u32| {
                f64::from(at) * 100.0 / f64::from(count.saturating_sub(1).max(1))
            };
            let index = index as u32;
            let _ = writeln!(
                css,
                ".i-{} {{ background-position: {:.3}% {:.3}%; }}",
                icon.name,
                part(index % ICON_COLUMNS, ICON_COLUMNS),
                part(index / ICON_COLUMNS, rows),
            );
        }
    }
    // Things are shown at up to 48 pixels where there is room: 56 pixels for a
    // plain screen, 128 for a sharp one, and always the design for small sizes.
    css.push_str(
        ":is(.order-icon, .unit-tiles li) > .icon:is([class*=\" i-b-\"], [class*=\" i-u-\"], [class*=\" i-t-\"], [class*=\" i-o-\"]) { background-image: image-set(url(static:icons-things-2.webp) 1x, url(static:icons-things-3.webp) 2x); }\n",
    );
    // The places with icons of 44 to 64 pixels.
    css.push_str(
        ":is(.empty-page > .icon, .alliance-logo .icon, .player-portrait .icon) { background-image: var(--large); }\n}\n",
    );
    css
}

fn hexadecimal(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The digest of every drawing whose files are there, by its name.
pub fn listed(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(digest, name)| (name.to_owned(), digest.to_owned()))
        .collect()
}

pub fn list(drawn: &BTreeMap<String, String>) -> String {
    drawn
        .iter()
        .map(|(name, digest)| format!("{digest} {name}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_drawing_has_its_own_name_and_digest() {
        let all = drawings();
        let names: BTreeSet<_> = all.iter().map(|drawing| &drawing.name).collect();
        assert_eq!(names.len(), all.len());
        let digests: BTreeSet<_> = all.iter().map(Drawing::digest).collect();
        assert_eq!(digests.len(), all.len(), "two pictures are the same");
    }

    #[test]
    fn a_building_has_day_and_night_for_every_stage() {
        let names: BTreeSet<_> = drawings().into_iter().map(|one| one.name).collect();
        let mut buildings = 0;
        for (key, kind, _) in SUBJECTS {
            if kind.stages() == 3 {
                buildings += 1;
                for stage in 1..=3 {
                    for light in ["day", "night"] {
                        let name = format!("{key}-{stage}-{light}");
                        assert!(names.contains(&name), "{name}");
                    }
                }
            }
            for ground in kind.grounds() {
                for light in ["day", "night"] {
                    assert!(names.contains(&format!("{ground}-{light}")));
                }
            }
        }
        assert_eq!(buildings, 19);
    }

    #[test]
    fn a_changed_model_changes_only_its_own_digest() {
        let mut all = drawings();
        let before = all[0].digest();
        assert_eq!(before, drawings()[0].digest());
        all[0].model.solids.pop();
        assert_ne!(before, all[0].digest());
    }

    #[test]
    fn icons_and_sprites_show_the_thing_without_what_lies_about() {
        let mut dropped = 0;
        for (key, kind, make) in SUBJECTS {
            let (all, alone) = (make(1), make(1).alone());
            if *kind != Kind::Ground {
                // A flame is only light and never had a solid.
                let left = alone.solids.len() + alone.beams.len();
                assert!(left > 0, "nothing is left of {key}");
            }
            // The yard of a building is a little wider than one unit.
            if matches!(kind, Kind::Building | Kind::Defence) {
                dropped += all.solids.len() - alone.solids.len();
                for solid in &alone.solids {
                    let (middle, _) = solid.ball();
                    let far = (middle.x * middle.x + middle.z * middle.z).sqrt();
                    assert!(far < 1.3, "{key} has something at {far}");
                }
            }
        }
        assert!(dropped > 400, "only {dropped}");
    }

    #[test]
    fn every_small_design_stands_in_the_sheet() {
        let sheet = icons("things");
        for (key, make) in SMALL {
            let icon = sheet
                .iter()
                .find(|icon| {
                    icon.name
                        .split_once('-')
                        .is_some_and(|(_, name)| name == *key)
                })
                .unwrap_or_else(|| panic!("nobody shows the small {key}"));
            assert_eq!(format!("{:?}", icon.model), format!("{:?}", make()));
        }
        for (key, kind, _) in SUBJECTS {
            if matches!(kind, Kind::Defence) || kind.stages() == 3 {
                assert!(SMALL.iter().any(|(small, _)| small == key), "{key}");
            }
        }
    }

    #[test]
    fn the_list_is_read_as_it_was_written() {
        let drawn = BTreeMap::from([
            ("cruiser".to_owned(), "0a1b".to_owned()),
            ("shipyard-2-night".to_owned(), "ff00".to_owned()),
        ]);
        assert_eq!(listed(&list(&drawn)), drawn);
    }
}
