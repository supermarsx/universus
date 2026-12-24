//! No two icons that a page shows side by side may be nearly the same picture.
//! Looks at the files the game loads, through the rules that place them, so
//! that a fault in either is found.

use std::collections::BTreeMap;
use std::path::Path;

use game_object_visuals::sheet::difference;
use image::RgbaImage;

/// Below this one has to look twice at 28 pixels. The shield domes had 0.12
/// before they got a design for small sizes.
const LEAST: f32 = 0.17;

fn sheet(folder: &Path, name: &str) -> RgbaImage {
    let bytes = std::fs::read(folder.join(name)).unwrap();
    let decoded = webp::Decoder::new(&bytes).decode().unwrap();
    let (wide, high) = (decoded.width(), decoded.height());
    assert!(decoded.is_alpha(), "{name}");
    RgbaImage::from_raw(wide, high, decoded.to_vec()).unwrap()
}

/// Every drawn icon by name, cut out as the browser does it.
fn shown() -> BTreeMap<String, RgbaImage> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app-web-frontend/static/icons");
    let rules = std::fs::read_to_string(folder.join("icons.css")).unwrap();
    let core = sheet(&folder, "icons-core-1.webp");
    let things = sheet(&folder, "icons-things-1.webp");
    let side = core.width() / 12;
    let mut all = BTreeMap::new();
    for line in rules.lines() {
        let Some((name, place)) = line
            .strip_prefix(".i-")
            .and_then(|rest| rest.split_once(" { background-position: "))
        else {
            continue;
        };
        let share: Vec<f32> = place
            .split(['%', ' ', ';', '}'])
            .filter_map(|word| word.parse().ok())
            .collect();
        let is_thing = ["u-", "b-", "t-", "o-"]
            .iter()
            .any(|start| name.starts_with(start));
        let from = if is_thing { &things } else { &core };
        let at = |share: f32, long: u32| ((long - side) as f32 * share / 100.0).round() as u32;
        let (x, y) = (at(share[0], from.width()), at(share[1], from.height()));
        let icon = image::imageops::crop_imm(from, x, y, side, side).to_image();
        all.insert(name.to_owned(), icon);
    }
    all
}

#[test]
fn no_two_icons_of_a_page_are_alike() {
    let all = shown();
    assert!(all.len() > 100, "the rules of the icons look different");
    // What a page lists together: ships and defences, buildings, research,
    // officers, places of the menu.
    let mut pairs = Vec::new();
    for start in ["u-", "b-", "t-", "o-", "l-"] {
        let group: Vec<_> = all.iter().filter(|(n, _)| n.starts_with(start)).collect();
        assert!(group.len() > 3, "no icons {start}*");
        for (k, (name, icon)) in group.iter().enumerate() {
            for (other, second) in &group[..k] {
                pairs.push((difference(icon, second), *other, *name));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let close: Vec<_> = pairs.iter().take_while(|pair| pair.0 < LEAST).collect();
    assert!(close.is_empty(), "nearly the same picture: {close:?}");
    println!("closest: {:?}", &pairs[..8]);
}

#[test]
fn the_same_picture_is_found() {
    let all = shown();
    let one = &all["b-metal_mine"];
    assert_eq!(difference(one, one), 0.0);
    let mut paler = one.clone();
    for pixel in paler.pixels_mut() {
        for k in 0..3 {
            pixel[k] = pixel[k].saturating_add(12);
        }
    }
    assert!(difference(one, &paler) < LEAST);
}
