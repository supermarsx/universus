//! Properties of the procedural globe that no amount of retuning may break.
//! How good it looks is judged from the contact sheets, not here.

use game_planet_visuals::{
    known_planet_archetype_keys, render_globe, GlobeFamily, GlobePhase, GlobeScene,
    PlanetVisualProfile, ProfileSeedInput, RenderExecutionMode, RenderOptions, MAX_DEVELOPMENT,
};
use image::RgbaImage;

const SAMPLES: [(GlobeFamily, &str); 15] = [
    (GlobeFamily::Rocky, "mercury-like"),
    (GlobeFamily::Moon, "captured-moon"),
    (GlobeFamily::Temperate, "temperate-continents"),
    (GlobeFamily::Ocean, "global-ocean"),
    (GlobeFamily::Desert, "red-dune-desert"),
    (GlobeFamily::Ice, "cryogenic-ice"),
    (GlobeFamily::GasGiant, "saturn-like"),
    (GlobeFamily::IceGiant, "neptune-like-storm-giant"),
    (GlobeFamily::Lava, "lava-magma"),
    (GlobeFamily::Sulfur, "sulfur-io-like"),
    (GlobeFamily::Clouded, "venus-like"),
    (GlobeFamily::Carbon, "carbon"),
    (GlobeFamily::Exotic, "ammonia-world"),
    (GlobeFamily::Eyeball, "tidally-locked-eyeball"),
    (GlobeFamily::City, "ecumenopolis"),
];

fn profile(archetype: &str, seed: u64) -> PlanetVisualProfile {
    PlanetVisualProfile::from_seed_input(
        ProfileSeedInput::new(seed).with_archetype_key(format!("catalog.archetype.{archetype}")),
    )
}

fn globe(archetype: &str, seed: u64, size: u32, threads: usize) -> RgbaImage {
    render_globe(
        &profile(archetype, seed),
        size,
        RenderOptions::standard(),
        GlobePhase::Day,
        RenderExecutionMode::MultiThreaded { threads },
    )
}

#[test]
fn thread_count_never_changes_a_pixel() {
    for (family, archetype) in SAMPLES {
        for size in [64, 300] {
            let one = globe(archetype, 41, size, 1);
            let many = globe(archetype, 41, size, 16);
            assert!(
                one.as_raw() == many.as_raw(),
                "{} at {size}px differs between 1 and 16 threads",
                family.key()
            );
        }
    }
}

#[test]
fn every_family_has_archetypes_and_seeds_look_different() {
    for (family, archetype) in SAMPLES {
        assert_eq!(GlobeFamily::of(&profile(archetype, 1)), family);
        let a = globe(archetype, 1, 96, 8);
        let b = globe(archetype, 2, 96, 8);
        let changed = a
            .pixels()
            .zip(b.pixels())
            .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 12))
            .count();
        assert!(
            changed > 96 * 96 / 5,
            "{} seeds look alike: {changed} pixels differ",
            family.key()
        );
    }
}

#[test]
fn samples_cover_every_family_and_every_archetype_has_one() {
    assert_eq!(
        SAMPLES.map(|(family, _)| family).len(),
        GlobeFamily::ALL.len()
    );
    assert!(GlobeFamily::ALL
        .iter()
        .all(|family| SAMPLES.iter().any(|(sample, _)| sample == family)));
    for key in known_planet_archetype_keys() {
        let profile =
            PlanetVisualProfile::from_seed_input(ProfileSeedInput::new(3).with_archetype_key(key));
        let icon = render_globe(
            &profile,
            32,
            RenderOptions::standard(),
            GlobePhase::Day,
            RenderExecutionMode::Automatic,
        );
        let solid = icon.pixels().filter(|pixel| pixel[3] == 255).count();
        let least = if profile.ringed { 100 } else { 400 };
        assert!(solid > least, "{key} draws only {solid} solid pixels");
    }
}

#[test]
fn only_ringed_planets_reach_past_their_disc_and_the_dark_side_stays_readable() {
    let mut planet = profile("mercury-like", 9);
    let draw = |planet: &PlanetVisualProfile, phase| {
        render_globe(
            planet,
            256,
            RenderOptions::standard(),
            phase,
            RenderExecutionMode::Automatic,
        )
    };
    planet.ringed = false;
    let bare = draw(&planet, GlobePhase::Day);
    let rings = |image: &RgbaImage| {
        image
            .enumerate_pixels()
            .filter(|(x, y, p)| {
                let (x, y) = (*x as f32 - 127.5, *y as f32 - 127.5);
                (x * x + y * y).sqrt() > 256.0 * 0.43 && p[3] > 20
            })
            .count()
    };
    assert_eq!(rings(&bare), 0);
    planet.ringed = true;
    assert!(rings(&draw(&planet, GlobePhase::Day)) > 200);

    planet.ringed = false;
    let dark = draw(&planet, GlobePhase::Crescent);
    // A patch, as a single pixel may lie on a dark plain or in a crater.
    let patch = (165..200).flat_map(|x| (135..180).map(move |y| (x, y)));
    let (mut total, mut count) = (0_u32, 0_u32);
    for (x, y) in patch {
        let pixel = dark.get_pixel(x, y);
        assert_eq!(pixel[3], 255);
        total += u32::from(pixel[0].max(pixel[1]).max(pixel[2]));
        count += 1;
    }
    let brightness = total / count;
    assert!((8..60).contains(&brightness), "dark side at {brightness}");
}

#[test]
fn each_stage_of_development_adds_lights_to_the_dark_side() {
    let light = |development| {
        let image = render_globe(
            &profile("mars-like", 5),
            256,
            RenderOptions::standard(),
            GlobeScene {
                phase: GlobePhase::Night,
                development,
            },
            RenderExecutionMode::Automatic,
        );
        image
            .pixels()
            .filter(|p| p[0] > 110 && p[0] > p[2].saturating_add(40))
            .count()
    };
    let stages: Vec<usize> = (0..=MAX_DEVELOPMENT).map(light).collect();
    assert!(
        stages[1] > stages[0] && stages[3] > stages[1] && stages[5] > stages[3],
        "{stages:?}"
    );
}

/// Alpha along the row through the centre, from the lit edge outwards.
fn halo(image: &RgbaImage) -> Vec<u8> {
    let middle = image.height() / 2;
    let edge = (image.width() as f32 * (0.5 - 0.414)) as u32;
    (0..edge - 1)
        .rev()
        .map(|x| image.get_pixel(x, middle)[3])
        .collect()
}

#[test]
fn air_fades_outwards_and_airless_worlds_have_none() {
    for archetype in ["temperate-continents", "global-ocean"] {
        let alpha = halo(&globe(archetype, 7, 512, 8));
        assert!(
            alpha[0] > 40,
            "{archetype} has no visible air: {}",
            alpha[0]
        );
        assert!(
            alpha
                .windows(2)
                .all(|pair| pair[1] <= pair[0].saturating_add(1)),
            "{archetype} has a ring instead of a fade: {alpha:?}"
        );
        assert_eq!(alpha.last(), Some(&0), "{archetype} air is cut off");
    }
    let alpha = halo(&globe("mercury-like", 7, 512, 8));
    assert!(alpha.iter().all(|&a| a == 0), "airless world glows");
}

#[test]
fn night_shows_lights_only_where_people_could_live() {
    let night = |archetype: &str, seed, development| {
        render_globe(
            &profile(archetype, seed),
            200,
            RenderOptions::standard(),
            GlobeScene {
                phase: GlobePhase::Night,
                development,
            },
            RenderExecutionMode::Automatic,
        )
    };
    // The sun still grazes the top rim, so count only well inside the dark side.
    let warm = |image: &RgbaImage| {
        image
            .enumerate_pixels()
            .filter(|(x, y, p)| *x > 110 && *y > 60 && p[3] == 255 && p[0] > 60 && p[0] > p[2] + 25)
            .count()
    };
    // Lights are those of the player's own colony (IMG-017): none on an empty
    // world, and more with every stage. What the colony adds is counted on the
    // whole globe, because the sunlit rim is the same in both pictures.
    for seed in 1..=8 {
        let empty = night("temperate-continents", seed, 0);
        assert_eq!(warm(&empty), 0, "seed {seed}: lights on an empty world");
        let stages: Vec<usize> = (0..=MAX_DEVELOPMENT)
            .map(|stage| {
                let built = night("temperate-continents", seed, stage);
                built
                    .pixels()
                    .zip(empty.pixels())
                    .filter(|(p, before)| {
                        p[0] > 60
                            && p[0] > p[2].saturating_add(25)
                            && p[0] > before[0].saturating_add(25)
                    })
                    .count()
            })
            .collect();
        assert!(stages[1] > 40, "seed {seed}: {stages:?}");
        assert!(
            stages.windows(2).all(|pair| pair[1] > pair[0]),
            "seed {seed}: {stages:?}"
        );
    }
    assert_eq!(warm(&night("mercury-like", 5, 0)), 0);
}

#[test]
fn an_empty_world_has_no_lights_but_its_night_can_be_read() {
    let mut wrong = Vec::new();
    // Every type, not one of each family: a shell of dark plates and a city
    // with coasts are one family and have quite different nights.
    for key in known_planet_archetype_keys() {
        let archetype = key.strip_prefix("catalog.archetype.").unwrap_or(key);
        for seed in 1..=4 {
            let mut profile = profile(archetype, seed);
            // Rings stand in full sunlight in front of the dark side.
            profile.ringed = false;
            let family = GlobeFamily::of(&profile);
            let image = render_globe(
                &profile,
                200,
                RenderOptions::standard(),
                GlobePhase::Night,
                RenderExecutionMode::Automatic,
            );
            // Well inside the dark side of the disc.
            let dark: Vec<[u8; 4]> = image
                .enumerate_pixels()
                .filter(|(x, y, _)| {
                    let (dx, dy) = (*x as f32 - 99.5, *y as f32 - 99.5);
                    *x > 110 && *y > 60 && dx * dx + dy * dy < 70.0 * 70.0
                })
                .map(|(_, _, p)| p.0)
                .collect();
            // Lava and the vents of a sulphur world glow. Giants have no ground
            // to live on, but yellow rings and clouds at their sunlit rim.
            let glows = matches!(family, GlobeFamily::Lava | GlobeFamily::Sulfur);
            let giant = matches!(family, GlobeFamily::GasGiant | GlobeFamily::IceGiant);
            if !glows && !giant {
                let lamps = dark
                    .iter()
                    .filter(|p| p[0] > 60 && p[0] > p[2].saturating_add(25))
                    .count();
                if lamps > 0 {
                    wrong.push(format!("{archetype} {seed}: {lamps} lights"));
                }
            }
            let mut light: Vec<u8> = dark.iter().map(|p| p[0].max(p[1]).max(p[2])).collect();
            light.sort_unstable();
            // Dark ground and open sea may be nearly black, but then something
            // on them, such as cloud, must stand out. An even disc, such as a
            // giant, must be a little lighter as a whole. Basalt and carbon
            // once had 5 and 12, and were black discs to the eye.
            let (middle, bright) = (light[light.len() / 2], light[light.len() * 9 / 10]);
            if middle < 3 || (bright < 17 && middle < 11) {
                wrong.push(format!(
                    "{archetype} {seed}: a black disc, middle {middle}, brightest tenth {bright}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_eyeball_world_shows_its_eye_whatever_the_seed() {
    // Where the eye's middle lies on the disc by day, in disc radii.
    let eye = (-0.49_f32, 0.34_f32, 0.80_f32);
    for archetype in ["tidally-locked-eyeball", "twilight-belt"] {
        for seed in 0..16 {
            let image = globe(archetype, seed, 96, 4);
            if profile(archetype, seed).ringed {
                continue;
            }
            // Lit pixels, and how many of them are ice: bright, pale, not warm.
            let (mut middle, mut around) = ([0_u32; 2], [0_u32; 2]);
            for (x, y, pixel) in image.enumerate_pixels() {
                let (x, y) = ((x as f32 - 47.5) / 40.0, (47.5 - y as f32) / 40.0);
                let flat = x * x + y * y;
                let [red, green, blue, _] = pixel.0.map(f32::from);
                if flat > 0.85 || red.max(green).max(blue) < 60.0 {
                    continue;
                }
                let towards = x * eye.0 + y * eye.1 + (1.0 - flat).sqrt() * eye.2;
                let ice = u32::from(blue > 125.0 && red > blue * 0.72 && blue > red * 0.97);
                let zone = if towards > 0.86 {
                    &mut middle
                } else if (0.10..0.45).contains(&towards) {
                    &mut around
                } else {
                    continue;
                };
                zone[0] += 1;
                zone[1] += ice;
            }
            let share = |zone: [u32; 2]| zone[1] as f32 / zone[0].max(1) as f32;
            let (middle, around) = (share(middle), share(around));
            assert!(
                middle < 0.35 && around > 0.45,
                "{archetype} seed {seed}: ice {middle} in the middle, {around} around"
            );
        }
    }
}
