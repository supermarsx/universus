//! Contact sheets for judging planet art by eye.
//!
//! `render_planet_sheets --output-dir DIR [--family rocky] [--seeds 3]
//! [--sizes 64,128] [--banners] [--threads N]`
//!
//! `--homeworld` draws both views of every family by day, dusk and night.
//! `--gallery` draws forty random planets. `--bench` prints render times.
//! `--shot ARCHETYPE --seed N [--phase night] [--development 0..5]` draws one
//! planet; with `--view 1280x480` its landscape, and with `--orbit` as well
//! the view from orbit.

use anyhow::{bail, Context};
use game_planet_visuals::{
    known_planet_archetype_keys, orbital_disc, render_globe, render_orbital_view,
    render_surface_view, surface_sun_is_right, GlobeFamily, GlobePhase, GlobeScene, OrbitScene,
    PlanetVisualProfile, ProfileSeedInput, RenderExecutionMode, RenderOptions, RenderSize,
    SurfaceScene, GLOBE_RENDERER_VERSION,
};
use image::{Rgba, RgbaImage};
use std::{collections::HashSet, fs, path::PathBuf, time::Instant};

const PHASES: [GlobePhase; 4] = [
    GlobePhase::Day,
    GlobePhase::Quarter,
    GlobePhase::Crescent,
    GlobePhase::Night,
];
const DARK: Rgba<u8> = Rgba([6, 8, 14, 255]);
const LIGHT: Rgba<u8> = Rgba([232, 235, 240, 255]);
const SEED: u64 = 0x5EED_1208_0001;

struct Options {
    output: PathBuf,
    families: Vec<GlobeFamily>,
    seeds: u64,
    sizes: Vec<u32>,
    banners: bool,
    homeworld: bool,
    bench: bool,
    gallery: bool,
    shot: Option<String>,
    seed: u64,
    development: u8,
    phase: GlobePhase,
    view: Option<(u32, u32)>,
    orbit: bool,
    mode: RenderExecutionMode,
}

fn main() -> anyhow::Result<()> {
    let options = parse()?;
    fs::create_dir_all(&options.output)
        .with_context(|| format!("creating {}", options.output.display()))?;
    if let Some(key) = &options.shot {
        return shot(&options, key);
    }
    if options.bench {
        return bench(&options);
    }
    if options.gallery {
        return gallery(&options);
    }
    for &family in &options.families {
        if options.homeworld {
            homeworld(&options, family)?;
            continue;
        }
        for &size in &options.sizes {
            phases_sheet(&options, family, size)?;
        }
        variety_sheet(&options, family)?;
        if options.banners {
            banners(&options, family)?;
        }
    }
    println!(
        "globe renderer version {GLOBE_RENDERER_VERSION}: sheets in {}",
        options.output.display()
    );
    Ok(())
}

/// One planet by itself, on a dark page.
fn shot(options: &Options, key: &str) -> anyhow::Result<()> {
    let profile = profile(&format!("catalog.archetype.{key}"), options.seed);
    let scene = GlobeScene {
        phase: options.phase,
        development: options.development,
    };
    if let Some((width, height)) = options.view {
        let scene = SurfaceScene {
            night: options.phase == GlobePhase::Night,
            development: options.development,
        };
        let start = Instant::now();
        let size = RenderSize { width, height };
        let image = if options.orbit {
            let scene = OrbitScene {
                night: scene.night,
                development: scene.development,
            };
            render_orbital_view(&profile, size, scene, options.mode)
        } else {
            render_surface_view(&profile, size, scene, options.mode)
        };
        println!("{key}: {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
        let name = format!(
            "{}-{key}-{}-{}-d{}-{width}.png",
            if options.orbit { "orbit" } else { "view" },
            options.seed,
            options.phase.key(),
            options.development
        );
        return save(options, "", &name, &image);
    }
    for &size in &options.sizes {
        let globe = render_globe(
            &profile,
            size,
            RenderOptions::standard(),
            scene,
            options.mode,
        );
        let mut page = RgbaImage::from_pixel(size, size, DARK);
        blend(&mut page, &globe, 0, 0);
        let name = format!(
            "shot-{key}-{}-{}-{size}.png",
            options.seed,
            options.phase.key()
        );
        save(options, "", &name, &page)?;
    }
    Ok(())
}

/// Rows are seeds; columns are the phases on dark, then on light.
fn phases_sheet(options: &Options, family: GlobeFamily, size: u32) -> anyhow::Result<()> {
    let keys = archetypes(family);
    let columns = PHASES.len() as u32 * 2;
    let mut sheet = RgbaImage::from_pixel(size * columns, size * options.seeds as u32, DARK);
    for y in 0..sheet.height() {
        for x in size * PHASES.len() as u32..sheet.width() {
            sheet.put_pixel(x, y, LIGHT);
        }
    }
    for index in 0..options.seeds {
        let key = &keys[index as usize % keys.len()];
        let profile = profile(key, SEED + index * 7919);
        for (column, phase) in PHASES.into_iter().enumerate() {
            let globe = globe(&profile, size, phase, options.mode);
            let y = index as u32 * size;
            blend(&mut sheet, &globe, column as u32 * size, y);
            blend(&mut sheet, &globe, (column + PHASES.len()) as u32 * size, y);
            if size >= 512 {
                let mut single = RgbaImage::from_pixel(size, size, DARK);
                blend(&mut single, &globe, 0, 0);
                let name = format!("{}-{size}-seed{index}-{}.png", family.key(), phase.key());
                save(options, "single", &name, &single)?;
            }
        }
    }
    save(options, "", &format!("{}-{size}.png", family.key()), &sheet)
}

/// Many seeds side by side, over every archetype in the family.
fn variety_sheet(options: &Options, family: GlobeFamily) -> anyhow::Result<()> {
    let keys = archetypes(family);
    let (columns, rows, size) = (6, 4, 256);
    let mut sheet = RgbaImage::from_pixel(size * columns, size * rows, DARK);
    for index in 0..columns * rows {
        let key = &keys[index as usize % keys.len()];
        let profile = profile(key, SEED ^ (u64::from(index) * 0x9E37_79B9));
        let globe = globe(&profile, size, GlobePhase::Day, options.mode);
        blend(
            &mut sheet,
            &globe,
            index % columns * size,
            index / columns * size,
        );
    }
    save(
        options,
        "",
        &format!("{}-variety.png", family.key()),
        &sheet,
    )
}

/// Surface views of three seeds by day, one by night with a grown city, and
/// orbital views, one below the other.
fn banners(options: &Options, family: GlobeFamily) -> anyhow::Result<()> {
    let keys = archetypes(family);
    for (width, height) in [(1280, 480), (1920, 720)] {
        let size = RenderSize { width, height };
        let mut surface = RgbaImage::from_pixel(width, height * 4, DARK);
        let mut orbit = RgbaImage::from_pixel(width, height * 3, DARK);
        for index in 0..4_u32 {
            let key = &keys[index as usize % keys.len()];
            let profile = profile(key, SEED + u64::from(index % 3) * 7919);
            let scene = SurfaceScene {
                night: index == 3,
                development: [0, 2, 4, 5][index as usize],
            };
            let view = render_surface_view(&profile, size, scene, options.mode);
            blend(&mut surface, &view, 0, index * height);
            if index < 3 {
                let view = render_orbital_view(&profile, size, scene.development, options.mode);
                blend(&mut orbit, &view, 0, index * height);
            }
        }
        let name = family.key();
        save(
            options,
            "",
            &format!("{name}-surface-{width}.png"),
            &surface,
        )?;
        save(options, "", &format!("{name}-orbit-{width}.png"), &orbit)?;
    }
    Ok(())
}

/// Both views as the overview page shows them. Rows are three seeds. Columns:
/// by day with nothing built, by day built up and with a moon, at dusk, and at
/// night with the moon again.
fn homeworld(options: &Options, family: GlobeFamily) -> anyhow::Result<()> {
    const TILE: RenderSize = RenderSize {
        width: 640,
        height: 240,
    };
    let keys = archetypes(family);
    for orbit in [true, false] {
        let mut sheet = RgbaImage::from_pixel(TILE.width * 4, TILE.height * 3, DARK);
        for row in 0..3_u32 {
            let key = &keys[row as usize % keys.len()];
            let planet = profile(key, SEED + u64::from(row) * 7919);
            let draw = |night: bool, development: u8| {
                if orbit {
                    let scene = OrbitScene { night, development };
                    render_orbital_view(&planet, TILE, scene, options.mode)
                } else {
                    let scene = SurfaceScene { night, development };
                    render_surface_view(&planet, TILE, scene, options.mode)
                }
            };
            let moon = |phase| {
                let scene = GlobeScene {
                    phase,
                    development: 0,
                };
                let moon = profile("catalog.archetype.exomoon", SEED + u64::from(row));
                render_globe(&moon, 40, RenderOptions::standard(), scene, options.mode)
            };
            let (x, y) = if orbit {
                let disc = orbital_disc(&planet, TILE);
                let away = disc.radius * if planet.ringed { 2.1 } else { 1.5 };
                (disc.x - away - 20.0, disc.y - disc.radius * 0.55)
            } else if surface_sun_is_right(&planet) {
                (150.0, 22.0)
            } else {
                (450.0, 22.0)
            };
            let (x, y) = (x.max(4.0) as u32, y.max(4.0) as u32);
            let wild = draw(false, 0);
            let (mut day, mut night) = (draw(false, 4), draw(true, 4));
            let dusk = RgbaImage::from_fn(TILE.width, TILE.height, |x, y| {
                let (a, b) = (day.get_pixel(x, y), night.get_pixel(x, y));
                Rgba([0, 1, 2, 3].map(|at| a[at] / 2 + b[at] / 2))
            });
            blend(&mut day, &moon(GlobePhase::Day), x, y);
            blend(&mut night, &moon(GlobePhase::Night), x, y);
            for (column, view) in [&wild, &day, &dusk, &night].into_iter().enumerate() {
                let (x, y) = (column as u32 * TILE.width, row * TILE.height);
                blend(&mut sheet, view, x, y);
            }
        }
        let view = if orbit { "orbit" } else { "ground" };
        let name = format!("{}-{view}.png", family.key());
        save(options, "", &name, &sheet)?;
    }
    Ok(())
}

/// Forty planets as players would meet them, with nothing chosen by hand.
fn gallery(options: &Options) -> anyhow::Result<()> {
    const SIZE: u32 = 256;
    let banner = RenderSize {
        width: 640,
        height: 240,
    };
    let mut icons = RgbaImage::from_pixel(SIZE * 8, SIZE * 5, DARK);
    let mut small = RgbaImage::from_pixel(64 * 8, 64 * 5, DARK);
    let mut views = RgbaImage::from_pixel(banner.width * 4, banner.height * 10, DARK);
    let mut orbits = RgbaImage::from_pixel(banner.width * 4, banner.height * 10, DARK);
    for index in 0..40_u32 {
        let seed = SEED.wrapping_add(u64::from(index + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let profile = PlanetVisualProfile::from_seed(seed);
        println!("{index},{seed},{}", profile.archetype_key);
        for (sheet, size) in [(&mut icons, SIZE), (&mut small, 64)] {
            let globe = globe(&profile, size, GlobePhase::Day, options.mode);
            blend(sheet, &globe, index % 8 * size, index / 8 * size);
        }
        let (x, y) = (index % 4 * banner.width, index / 4 * banner.height);
        let scene = SurfaceScene {
            night: false,
            development: (index % 6) as u8,
        };
        let view = render_surface_view(&profile, banner, scene, options.mode);
        blend(&mut views, &view, x, y);
        let orbit = render_orbital_view(&profile, banner, scene.development, options.mode);
        blend(&mut orbits, &orbit, x, y);
    }
    save(options, "", "gallery-40-globes.png", &icons)?;
    save(options, "", "gallery-40-globes-64.png", &small)?;
    save(options, "", "gallery-40-surface.png", &views)?;
    save(options, "", "gallery-40-orbit.png", &orbits)
}

/// Times one kind of image at a time, so that peak memory can be read from
/// outside. `--threads` limits the workers; the default compares several.
fn bench(options: &Options) -> anyhow::Result<()> {
    println!("family,image,size,threads,milliseconds");
    let all = options.mode.resolved_worker_threads();
    let counts: Vec<usize> = match options.mode {
        RenderExecutionMode::Automatic => {
            [1, 4, 16, all].into_iter().filter(|&t| t <= all).collect()
        }
        _ => vec![all],
    };
    for &family in &options.families {
        let profile = profile(&archetypes(family)[0], SEED);
        for &threads in &counts {
            let mode = RenderExecutionMode::MultiThreaded { threads };
            let time = |name: &str, size: String, draw: &dyn Fn()| {
                let mut best = f64::MAX;
                for _ in 0..3 {
                    let start = Instant::now();
                    draw();
                    best = best.min(start.elapsed().as_secs_f64() * 1000.0);
                }
                println!("{},{name},{size},{threads},{best:.1}", family.key());
            };
            if let Some((width, height)) = options.view {
                let size = RenderSize { width, height };
                let label = format!("{width}x{height}");
                if options.orbit {
                    time("orbit", label, &|| {
                        render_orbital_view(&profile, size, 3, mode);
                    });
                } else {
                    let scene = SurfaceScene {
                        night: false,
                        development: 3,
                    };
                    time("surface", label, &|| {
                        render_surface_view(&profile, size, scene, mode);
                    });
                }
                continue;
            }
            for &size in &options.sizes {
                time("globe", size.to_string(), &|| {
                    globe(&profile, size, GlobePhase::Day, mode);
                });
            }
        }
    }
    Ok(())
}

fn globe(
    profile: &PlanetVisualProfile,
    size: u32,
    phase: GlobePhase,
    mode: RenderExecutionMode,
) -> RgbaImage {
    render_globe(profile, size, RenderOptions::standard(), phase, mode)
}

fn profile(key: &str, seed: u64) -> PlanetVisualProfile {
    PlanetVisualProfile::from_seed_input(ProfileSeedInput::new(seed).with_archetype_key(key))
}

fn archetypes(family: GlobeFamily) -> Vec<String> {
    let mut seen = HashSet::new();
    known_planet_archetype_keys()
        .filter(|key| seen.insert(*key))
        .filter(|key| GlobeFamily::of(&profile(key, SEED)) == family)
        .map(str::to_string)
        .collect()
}

fn blend(sheet: &mut RgbaImage, icon: &RgbaImage, x0: u32, y0: u32) {
    for (x, y, source) in icon.enumerate_pixels() {
        let alpha = f32::from(source[3]) / 255.0;
        let target = sheet.get_pixel_mut(x0 + x, y0 + y);
        for channel in 0..3 {
            let mixed =
                f32::from(source[channel]) * alpha + f32::from(target[channel]) * (1.0 - alpha);
            target[channel] = mixed.round() as u8;
        }
    }
}

fn save(options: &Options, folder: &str, name: &str, image: &RgbaImage) -> anyhow::Result<()> {
    let folder = options.output.join(folder);
    fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    let path = folder.join(name);
    image
        .save(&path)
        .with_context(|| format!("writing {}", path.display()))
}

fn parse() -> anyhow::Result<Options> {
    let mut options = Options {
        output: PathBuf::from("target/planet-sheets"),
        families: GlobeFamily::ALL.to_vec(),
        seeds: 3,
        sizes: vec![64, 128, 256, 512, 1024],
        banners: false,
        homeworld: false,
        bench: false,
        gallery: false,
        shot: None,
        seed: SEED,
        development: 0,
        phase: GlobePhase::Day,
        view: None,
        orbit: false,
        mode: RenderExecutionMode::Automatic,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--output-dir" => options.output = PathBuf::from(value()?),
            "--family" => {
                let key = value()?;
                options.families.retain(|family| family.key() == key);
                if options.families.is_empty() {
                    bail!("unknown family '{key}'");
                }
            }
            "--seeds" => options.seeds = value()?.parse::<u64>()?.max(1),
            "--sizes" => {
                options.sizes = value()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?;
            }
            "--threads" => {
                options.mode = RenderExecutionMode::MultiThreaded {
                    threads: value()?.parse()?,
                };
            }
            "--shot" => options.shot = Some(value()?),
            "--view" => {
                let text = value()?;
                let (width, height) = text.split_once('x').context("--view needs WIDTHxHEIGHT")?;
                options.view = Some((width.parse()?, height.parse()?));
            }
            "--seed" => options.seed = value()?.parse()?,
            "--development" => options.development = value()?.parse()?,
            "--phase" => {
                let key = value()?;
                options.phase = PHASES
                    .into_iter()
                    .find(|phase| phase.key() == key)
                    .with_context(|| format!("unknown phase '{key}'"))?;
            }
            "--orbit" => options.orbit = true,
            "--banners" => options.banners = true,
            "--homeworld" => options.homeworld = true,
            "--gallery" => options.gallery = true,
            "--bench" => options.bench = true,
            other => bail!("unknown option '{other}'"),
        }
    }
    Ok(options)
}
