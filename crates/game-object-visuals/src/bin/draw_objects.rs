//! Draws the pictures of the game.
//!
//! `draw_objects sign <folder>` writes the proposals for the sign of the game.
//! `draw_objects look <folder> <side> <samples> <key>[:<stage>][:night] ...`
//! draws single things to look at.
//! `draw_objects small <folder> <samples> [<name> ...]` shows all things at 48
//! and 32 pixels and names those that are hard to tell apart.
//! `draw_objects files <folder> [<start of a name> ...]` draws the files of the
//! game that are missing or out of date, and can be stopped at any time.
//! `draw_objects sheets <folder>` draws the icons and their style rules.
//! `draw_objects check <folder> <folder of the icons>` only names what is old.
//! `draw_objects space <folder>` draws the layers of the space behind the pages.
//! `DRAW_THREADS` is the number of threads, 8 at most.

use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, bail, Context, Result};
use game_object_visuals::eclipse::PROPOSALS;
use game_object_visuals::models::icons::ICONS;
use game_object_visuals::models::small::SMALL;
use game_object_visuals::models::{metres_of_a_unit, subject, ICON_VIEW};
use game_object_visuals::picture::{laid, Linear};
use game_object_visuals::plan::{
    drawings, icon_styles, icons, list as as_text, listed, sheet_digest, Drawing, ICON_COLUMNS,
    ICON_SHEETS, ICON_SIDES, LIST, METRES,
};
use game_object_visuals::render::draw;
use game_object_visuals::sheet::{difference, sheet};
use game_object_visuals::space;
use image::RgbaImage;
use webp::{Encoder, WebPConfig};

/// The machine that draws has other work to do as well.
const MOST_THREADS: usize = 8;

fn threads() -> usize {
    std::env::var("DRAW_THREADS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(MOST_THREADS)
        .clamp(1, MOST_THREADS)
}

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["sign", folder] => signs(&PathBuf::from(folder)),
        ["look", folder, side, samples, things @ ..] => look(
            &PathBuf::from(folder),
            side.parse().context("side")?,
            samples.parse().context("samples")?,
            things,
        ),
        ["icons", folder, samples, names @ ..] => look_at_icons(
            &PathBuf::from(folder),
            samples.parse().context("samples")?,
            names,
        ),
        ["small", folder, samples, names @ ..] => look_at_small(
            &PathBuf::from(folder),
            samples.parse().context("samples")?,
            names,
        ),
        ["files", folder, starts @ ..] => files(&PathBuf::from(folder), starts),
        ["sheets", folder] => icon_sheets(&PathBuf::from(folder), false).map(|_| ()),
        ["space", folder] => deep_space(&PathBuf::from(folder)),
        ["check", objects, icons] => {
            let mut old: Vec<String> = outdated(&PathBuf::from(objects), &[])?
                .into_iter()
                .map(|(drawing, _)| drawing.name)
                .collect();
            let sheets = icon_sheets(&PathBuf::from(icons), true)?;
            old.extend(sheets.into_iter().map(str::to_owned));
            for name in &old {
                println!("{name}");
            }
            if old.is_empty() {
                Ok(())
            } else {
                bail!("{} drawings are missing or out of date", old.len())
            }
        }
        _ => bail!(
            "usage: draw_objects files <folder> [<start of a name>...] | sheets <folder> \
             | check <folder> <folder of the icons> \
             | look <folder> <side> <samples> <key>... | icons <folder> <samples> [<name>...] \
             | space <folder> | sign <folder>"
        ),
    }
}

/// Grey pictures for `mask-mode: luminance`: a theme colours them. As alpha
/// they would be stored without loss, grain and all.
fn deep_space(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder).context("the folder cannot be made")?;
    for (name, layer) in space::LAYERS {
        // Stars are points, and an encoder that saves would smear them.
        let (quality, grain) = match layer {
            space::Layer::Nebula | space::Layer::Veil => (93, 1.6),
            space::Layer::Stars | space::Layer::WarmStars => (92, 0.0),
        };
        for size in space::SIZES {
            let sky = space::draw(layer, size, threads());
            let grey: Vec<u8> = sky
                .bytes(grain)
                .into_iter()
                .flat_map(|light| [light, light, light, 255])
                .collect();
            let picture = RgbaImage::from_raw(size.0, size.1, grey).context("the size")?;
            let bytes = to_webp(&picture, quality)?;
            let file = format!("space-{name}-{}.webp", size.0);
            println!("{file}: {:.1} KiB", bytes.len() as f32 / 1024.0);
            std::fs::write(folder.join(&file), bytes).context(file)?;
        }
    }
    Ok(())
}

fn read_list(file: &Path) -> Result<BTreeMap<String, String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(listed(&text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error).context("the list cannot be read"),
    }
}

/// The drawings with their digests that are not in the folder as they should be.
fn outdated(folder: &Path, starts: &[&str]) -> Result<Vec<(Drawing, String)>> {
    let list = read_list(&folder.join(LIST))?;
    Ok(drawings()
        .into_iter()
        .filter(|one| starts.is_empty() || starts.iter().any(|start| one.name.starts_with(start)))
        .map(|one| {
            let digest = one.digest();
            (one, digest)
        })
        .filter(|(one, digest)| {
            list.get(&one.name) != Some(digest)
                || one
                    .sizes
                    .iter()
                    .any(|size| !folder.join(one.file(*size)).is_file())
        })
        .collect())
}

fn files(folder: &Path, starts: &[&str]) -> Result<()> {
    std::fs::create_dir_all(folder).context("the folder cannot be made")?;
    let wanted = outdated(folder, starts)?;
    let mut list = read_list(&folder.join(LIST))?;
    let begun = Instant::now();
    for (index, (one, digest)) in wanted.iter().enumerate() {
        let drawn = draw(&one.model, one.view, one.side(), one.samples, threads());
        let mut weights = Vec::new();
        for size in one.sizes {
            let bytes = to_webp(&drawn.at(*size as usize, 0.35), one.quality)?;
            weights.push(format!("{size}: {:.1} KiB", bytes.len() as f32 / 1024.0));
            std::fs::write(folder.join(one.file(*size)), bytes).with_context(|| one.file(*size))?;
        }
        // Written after its files, so a stopped run goes on where it was.
        if let Some(key) = one
            .name
            .strip_prefix("layer-")
            .and_then(|name| name.strip_suffix("-day"))
        {
            let mut metres = read_list(&folder.join(METRES))?;
            let thing = key.strip_prefix("orbit-").unwrap_or(key);
            let (_, kind, _) = subject(thing).with_context(|| format!("unknown {key}"))?;
            let wide = drawn.across * metres_of_a_unit(thing, *kind);
            metres.insert(key.to_owned(), format!("{:.0}", wide.max(1.0)));
            std::fs::write(folder.join(METRES), as_text(&metres)).context("the metres")?;
        }
        list.insert(one.name.clone(), digest.clone());
        std::fs::write(folder.join(LIST), as_text(&list)).context("the list")?;
        println!(
            "{}/{} {} ({}), {:.0} s",
            index + 1,
            wanted.len(),
            one.name,
            weights.join(", "),
            begun.elapsed().as_secs_f32()
        );
    }
    Ok(())
}

/// Draws the sheets of icons that are out of date, and always writes their
/// style rules. Names each sheet with its state for `check`.
fn icon_sheets(folder: &Path, only_check: bool) -> Result<Vec<&'static str>> {
    let mut list = read_list(&folder.join(LIST))?;
    let mut old = Vec::new();
    let mut all = Vec::new();
    for sheet in ICON_SHEETS {
        let icons = icons(sheet);
        let digest = sheet_digest(&icons);
        let file = |number: usize| folder.join(format!("icons-{sheet}-{number}.webp"));
        if list.get(sheet) != Some(&digest) || (1..=3).any(|number| !file(number).is_file()) {
            old.push(sheet);
            if !only_check {
                std::fs::create_dir_all(folder).context("the folder cannot be made")?;
                let drawn: Vec<Linear> = icons
                    .iter()
                    .map(|one| draw(&one.model, one.view, one.side(), one.samples, threads()))
                    .collect();
                for (index, side) in ICON_SIDES.into_iter().enumerate() {
                    let sharp = index + 1;
                    let rows = (icons.len() as u32).div_ceil(ICON_COLUMNS);
                    let mut all = RgbaImage::new(ICON_COLUMNS * side, rows * side);
                    for (index, one) in drawn.iter().enumerate() {
                        let index = index as u32;
                        image::imageops::replace(
                            &mut all,
                            &one.at(side as usize, 0.5),
                            i64::from(index % ICON_COLUMNS * side),
                            i64::from(index / ICON_COLUMNS * side),
                        );
                    }
                    let bytes = to_webp(&all, icons[0].quality)?;
                    println!(
                        "icons-{sheet}-{sharp}: {:.1} KiB",
                        bytes.len() as f32 / 1024.0
                    );
                    std::fs::write(file(sharp), bytes).context("a sheet of icons")?;
                }
                list.insert(sheet.to_owned(), digest);
                std::fs::write(folder.join(LIST), as_text(&list)).context("the list")?;
            }
        }
        all.push((sheet, icons));
    }
    let styles = icon_styles(&all);
    let file = folder.join("icons.css");
    let written = std::fs::read_to_string(&file).unwrap_or_default();
    if written.replace("\r\n", "\n") != styles {
        if only_check {
            old.push("icons.css");
        } else {
            std::fs::write(file, styles).context("the rules of the icons")?;
        }
    }
    Ok(old)
}

fn to_webp(picture: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let mut config = WebPConfig::new().map_err(|()| anyhow!("no encoder settings"))?;
    config.quality = f32::from(quality);
    config.method = 6;
    config.use_sharp_yuv = 1;
    config.alpha_quality = 100;
    let (width, height) = picture.dimensions();
    let encoded = if picture.pixels().all(|pixel| pixel[3] == 255) {
        let colours: Vec<u8> = picture
            .pixels()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        Encoder::from_rgb(&colours, width, height).encode_advanced(&config)
    } else {
        Encoder::from_rgba(picture, width, height).encode_advanced(&config)
    };
    encoded
        .map(|bytes| bytes.to_vec())
        .map_err(|error| anyhow!("WebP encoder: {error:?}"))
}

fn look(folder: &Path, side: usize, samples: usize, things: &[&str]) -> Result<()> {
    std::fs::create_dir_all(folder).context("the folder cannot be made")?;
    let (mut all, mut small) = (Vec::new(), Vec::new());
    let mut grounds: HashMap<(String, bool), Linear> = HashMap::new();
    for thing in things {
        let mut words = thing.split(':');
        let key = words.next().unwrap_or_default();
        let (mut stage, mut night, mut sprite, mut ground) = (1, false, false, None);
        for word in words {
            match word {
                "night" => night = true,
                "sprite" => sprite = true,
                word if word.starts_with("ground_") => ground = Some(word),
                word => stage = word.parse().context("stage")?,
            }
        }
        let (_, kind, make) = subject(key).with_context(|| format!("unknown thing {key}"))?;
        let begun = Instant::now();
        let view = if sprite {
            kind.sprite(night)
        } else {
            kind.view(night)
        };
        let model = if sprite {
            make(stage).alone()
        } else {
            make(stage)
        };
        let picture = draw(&model, view, side, samples, threads());
        let ground = match (sprite, ground.or(kind.grounds().first().copied())) {
            (false, Some(ground)) if view.layer => {
                let (_, kind, make) = subject(ground).context("unknown ground")?;
                let drawn = grounds
                    .entry((ground.to_owned(), night))
                    .or_insert_with(|| draw(&make(1), kind.view(night), side, samples, threads()));
                Some(&*drawn)
            }
            _ => None,
        };
        let shown = |size: usize, sharpen: f32| {
            let own = picture.at(size, sharpen);
            match ground {
                Some(ground) => laid(&ground.at(size, sharpen), &own),
                None => own,
            }
        };
        let name = format!(
            "{key}-{stage}{}{}.png",
            if night { "-night" } else { "" },
            if sprite { "-sprite" } else { "" }
        );
        small.push(
            [256, 128, 64]
                .map(|size| shown(size.min(side), 0.35))
                .to_vec(),
        );
        let picture = shown(side, 0.25);
        picture.save(folder.join(&name))?;
        all.push(picture);
        println!("{name}: {:.1} s", begun.elapsed().as_secs_f32());
    }
    let rows: Vec<_> = all
        .chunks((1100 / side).clamp(2, 8))
        .map(<[_]>::to_vec)
        .collect();
    sheet(&rows, false).save(folder.join("sheet.png"))?;
    sheet(&small, true).save(folder.join("sheet-sizes.png"))?;
    Ok(())
}

/// Icons at the sizes of the pages, four things in a row, on dark and light.
fn look_at_icons(folder: &Path, samples: usize, names: &[&str]) -> Result<()> {
    std::fs::create_dir_all(folder).context("the folder cannot be made")?;
    let drawn: Vec<Vec<_>> = ICONS
        .iter()
        .filter(|(name, _)| names.is_empty() || names.contains(name))
        .map(|(_, make)| {
            let picture = draw(&make(), ICON_VIEW, 192, samples, threads());
            [96, 32, 24, 20, 16]
                .map(|side| picture.at(side, 0.5))
                .to_vec()
        })
        .collect();
    let rows: Vec<Vec<_>> = drawn.chunks(4).map(|row| row.concat()).collect();
    sheet(&rows, true).save(folder.join("icons.png"))?;
    Ok(())
}

/// All things as icons, by kind, at 48 and at 32 pixels, and which of them are
/// hard to tell apart.
fn look_at_small(folder: &Path, samples: usize, names: &[&str]) -> Result<()> {
    std::fs::create_dir_all(folder).context("the folder cannot be made")?;
    let mut groups: BTreeMap<String, Vec<(String, Linear)>> = BTreeMap::new();
    for drawing in icons("things") {
        let Some((letter, key)) = drawing.name.split_once('-') else {
            continue;
        };
        let small = SMALL.iter().any(|(name, _)| *name == key);
        let wanted = names.is_empty()
            || names.contains(&key)
            || names.contains(&letter)
            || (names.contains(&"small") && small);
        if !wanted {
            continue;
        }
        let picture = draw(&drawing.model, drawing.view, 192, samples, threads());
        groups
            .entry(letter.to_owned())
            .or_default()
            .push((key.to_owned(), picture));
    }
    let (mut every, mut every_enlarged) = (Vec::new(), Vec::new());
    for (letter, things) in &groups {
        let row = |part: &[(String, Linear)], side: usize| -> Vec<RgbaImage> {
            part.iter()
                .map(|(_, picture)| picture.at(side, 0.5))
                .collect()
        };
        let real: Vec<_> = [48, 32]
            .into_iter()
            .flat_map(|side| things.chunks(10).map(move |part| (part, side)))
            .map(|(part, side)| row(part, side))
            .collect();
        // The same pixels as squares, to judge them on a sharp screen.
        let square = |picture: &RgbaImage| {
            let side = picture.width() * 3;
            image::imageops::resize(picture, side, side, image::imageops::FilterType::Nearest)
        };
        let enlarged: Vec<Vec<_>> = real
            .iter()
            .map(|row| row.iter().map(square).collect())
            .collect();
        let large: Vec<_> = things.chunks(7).map(|part| row(part, 192)).collect();
        sheet(&real, true).save(folder.join(format!("{letter}-48-and-32.png")))?;
        sheet(&enlarged, true).save(folder.join(format!("{letter}-48-and-32-enlarged.png")))?;
        sheet(&large, false).save(folder.join(format!("{letter}-192.png")))?;
        every.extend(real);
        every_enlarged.extend(enlarged);
        let tiny: Vec<_> = things.iter().map(|(_, p)| p.at(32, 0.5)).collect();
        let mut pairs = Vec::new();
        for a in 0..things.len() {
            for b in 0..a {
                pairs.push((difference(&tiny[a], &tiny[b]), &things[b].0, &things[a].0));
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (far, a, b) in pairs.iter().take(8) {
            println!("{letter} {far:.3} {a} {b}");
        }
    }
    sheet(&every, true).save(folder.join("all-48-and-32.png"))?;
    sheet(&every_enlarged, false).save(folder.join("all-48-and-32-enlarged.png"))?;
    Ok(())
}

fn signs(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder).context("the folder cannot be made")?;
    let mut rows = Vec::new();
    for (name, sign) in PROPOSALS {
        let row: Vec<_> = [512, 192, 64, 32, 16]
            .into_iter()
            .map(|side| sign.draw(side).at(side, 0.0))
            .collect();
        row[0].save(folder.join(format!("sign-{name}-512.png")))?;
        rows.push(row);
    }
    sheet(&rows, true).save(folder.join("sign-proposals.png"))?;
    // The small ones again, with every pixel as a square.
    let large: Vec<Vec<_>> = rows
        .iter()
        .map(|row| {
            let enlarge = |picture: &image::RgbaImage| {
                let side = 256 / picture.width() * picture.width();
                image::imageops::resize(picture, side, side, image::imageops::FilterType::Nearest)
            };
            row[2..].iter().map(enlarge).collect()
        })
        .collect();
    sheet(&large, true).save(folder.join("sign-proposals-small-enlarged.png"))?;
    Ok(())
}
