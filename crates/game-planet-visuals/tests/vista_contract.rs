//! Properties of the surface view and the orbital view that no amount of
//! retuning may break. How good they look is judged from rendered images.

use game_planet_visuals::{
    orbital_disc, render_orbital_view, render_surface_layer, render_surface_view, OrbitScene,
    PlanetVisualProfile, ProfileSeedInput, RenderExecutionMode, RenderSize, SurfaceScene,
    TerrainDiagnosticAov, MAX_DEVELOPMENT,
};
use image::RgbaImage;

const SIZE: RenderSize = RenderSize {
    width: 384,
    height: 144,
};

/// One archetype for each kind of scene.
const WORLDS: [&str; 10] = [
    "earth-like",
    "global-ocean",
    "red-dune-desert",
    "mercury-like",
    "europa-like-ice-ocean",
    "lava-magma",
    "venus-like",
    "carbon",
    "ecumenopolis",
    "banded-gas-giant",
];

fn planet(key: &str, seed: u64) -> PlanetVisualProfile {
    PlanetVisualProfile::from_seed_input(
        ProfileSeedInput::new(seed).with_archetype_key(format!("catalog.archetype.{key}")),
    )
}

fn surface(key: &str, seed: u64, scene: SurfaceScene, threads: usize) -> RgbaImage {
    render_surface_view(
        &planet(key, seed),
        SIZE,
        scene,
        RenderExecutionMode::MultiThreaded { threads },
    )
}

fn mean(image: &RgbaImage) -> f64 {
    let sum: u64 = image
        .pixels()
        .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
        .sum();
    sum as f64 / f64::from(image.width() * image.height() * 3)
}

/// Share of pixels that differ clearly.
fn changed(a: &RgbaImage, b: &RgbaImage) -> f64 {
    let count = a
        .pixels()
        .zip(b.pixels())
        .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 14))
        .count();
    count as f64 / f64::from(a.width() * a.height())
}

#[test]
fn thread_count_never_changes_a_pixel() {
    let scene = SurfaceScene {
        night: false,
        development: 3,
    };
    for key in WORLDS {
        assert!(
            surface(key, 17, scene, 1).as_raw() == surface(key, 17, scene, 13).as_raw(),
            "{key} surface depends on the thread count"
        );
        let orbit = |threads| {
            let mode = RenderExecutionMode::MultiThreaded { threads };
            render_orbital_view(&planet(key, 17), SIZE, 3, mode)
        };
        assert!(
            orbit(1).as_raw() == orbit(13).as_raw(),
            "{key} orbit depends on the thread count"
        );
    }
}

#[test]
fn views_are_opaque_and_seeds_show_other_places() {
    let scene = SurfaceScene::default();
    for key in WORLDS {
        let (a, b) = (surface(key, 1, scene, 8), surface(key, 2, scene, 8));
        assert!(a.pixels().all(|p| p[3] == 255), "{key} has holes");
        let share = changed(&a, &b);
        assert!(share > 0.35, "{key} seeds look alike: {share:.2} changed");
    }
}

#[test]
fn night_is_darker_than_day_everywhere() {
    for key in WORLDS {
        let scene = |night| SurfaceScene {
            night,
            development: 0,
        };
        let (day, night) = (
            mean(&surface(key, 4, scene(false), 8)),
            mean(&surface(key, 4, scene(true), 8)),
        );
        assert!(night < day * 0.75, "{key}: day {day:.0}, night {night:.0}");
        assert!(night > 4.0, "{key} night is black");
    }
}

#[test]
fn settlements_grow_with_development_on_solid_ground() {
    let at = |key, development| {
        let scene = SurfaceScene {
            night: true,
            development,
        };
        surface(key, 6, scene, 8)
    };
    // Stars and moonlight on the water are bright too, so count land only.
    let lit = |key, development| {
        let scene = SurfaceScene {
            night: true,
            development,
        };
        let layer = |kind| {
            let mode = RenderExecutionMode::MultiThreaded { threads: 8 };
            render_surface_layer(&planet(key, 6), SIZE, scene, kind, mode)
        };
        let water = layer(TerrainDiagnosticAov::WaterMirror);
        let sky = layer(TerrainDiagnosticAov::OpenSky);
        surface(key, 6, scene, 8)
            .pixels()
            .zip(water.pixels().zip(sky.pixels()))
            .filter(|(p, (water, sky))| water[0] == 0 && sky[0] == 0 && p[0].max(p[2]) > 120)
            .count()
    };
    for key in ["earth-like", "mars-like", "mercury-like"] {
        let (wild, outpost) = (at(key, 0), at(key, 1));
        assert!(changed(&wild, &outpost) > 0.0, "{key}: outpost not visible");
        assert!(
            lit(key, MAX_DEVELOPMENT) > lit(key, 1),
            "{key}: city is no brighter than an outpost"
        );
    }
}

#[test]
fn cloud_platforms_grow_over_both_kinds_of_giant() {
    for key in ["banded-gas-giant", "methane-ice-giant"] {
        let view = |development| {
            surface(
                key,
                6,
                SurfaceScene {
                    night: true,
                    development,
                },
                8,
            )
        };
        let mut last = view(0);
        for stage in 1..=MAX_DEVELOPMENT {
            let current = view(stage);
            assert!(
                changed(&last, &current) > 0.0,
                "{key}: stage {stage} invisible"
            );
            last = current;
        }
    }
}

/// Lamps on the ground at night: warm points brighter than what surrounds them.
/// Only for worlds with grey ground: sand in the moonlight is warm as well.
fn lamps(key: &str, seed: u64, development: u8) -> usize {
    let scene = SurfaceScene {
        night: true,
        development,
    };
    let mode = RenderExecutionMode::MultiThreaded { threads: 8 };
    let layer = |kind| render_surface_layer(&planet(key, seed), SIZE, scene, kind, mode);
    let water = layer(TerrainDiagnosticAov::WaterMirror);
    let sky = layer(TerrainDiagnosticAov::OpenSky);
    let image = surface(key, seed, scene, 8);
    let red = |x: u32, y: u32| image.get_pixel(x.min(SIZE.width - 1), y.min(SIZE.height - 1))[0];
    image
        .enumerate_pixels()
        .filter(|(x, y, p)| {
            let ground = water.get_pixel(*x, *y)[0] == 0 && sky.get_pixel(*x, *y)[0] == 0;
            let around = [
                red(x.saturating_sub(3), *y),
                red(x + 3, *y),
                red(*x, y.saturating_sub(3)),
                red(*x, y + 3),
            ];
            let brightest = around.into_iter().max().unwrap_or(0);
            let warm = p[0] > 60 && p[0] > p[2].saturating_add(25);
            ground && warm && p[0] > brightest.saturating_add(20)
        })
        .count()
}

#[test]
fn no_lamp_burns_on_the_ground_where_nobody_has_built() {
    for key in ["mercury-like", "carbon", "ecumenopolis"] {
        for seed in 1..=4 {
            assert_eq!(
                lamps(key, seed, 0),
                0,
                "{key} {seed}: lamps without a colony"
            );
        }
    }
    // In a city that others left, only the quarter of the player is lit.
    for seed in 1..=4 {
        let (few, many) = (
            lamps("ecumenopolis", seed, 1),
            lamps("ecumenopolis", seed, MAX_DEVELOPMENT),
        );
        assert!(few > 0 && many > few, "city {seed}: {few}, {many}");
    }
}

#[test]
fn odd_sizes_are_drawn_whole() {
    for (width, height) in [(1, 1), (7, 300), (300, 7), (120, 200)] {
        let size = RenderSize { width, height };
        let mode = RenderExecutionMode::Automatic;
        for key in ["earth-like", "saturn-like", "ecumenopolis"] {
            let planet = planet(key, 3);
            for image in [
                render_surface_view(&planet, size, SurfaceScene::default(), mode),
                render_orbital_view(&planet, size, 0, mode),
            ] {
                assert_eq!(image.dimensions(), (width, height));
                assert!(image.pixels().all(|p| p[3] == 255));
            }
        }
    }
}

#[test]
fn banners_are_fully_opaque() {
    let size = RenderSize {
        width: 160,
        height: 60,
    };
    for family in ["earth-like", "mercury-like", "saturn-like", "ecumenopolis"] {
        let planet = PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(7).with_archetype_key(format!("catalog.archetype.{family}")),
        );
        let mode = RenderExecutionMode::Automatic;
        for night in [false, true] {
            let scene = SurfaceScene {
                night,
                development: 3,
            };
            let view = render_surface_view(&planet, size, scene, mode);
            assert!(view.pixels().all(|pixel| pixel[3] == 255), "{family}");
        }
        let view = render_orbital_view(&planet, size, 3, mode);
        assert!(view.pixels().all(|pixel| pixel[3] == 255), "{family}");
    }
}

/// The largest group of touching bright pixels outside the planet, its air and
/// its rings.
fn largest_body_beside(key: &str, seed: u64, night: bool) -> usize {
    let planet = planet(key, seed);
    let scene = OrbitScene {
        night,
        development: MAX_DEVELOPMENT,
    };
    let image = render_orbital_view(&planet, SIZE, scene, RenderExecutionMode::Automatic);
    let disc = orbital_disc(&planet, SIZE);
    let reach = disc.radius * if planet.ringed { 2.0 } else { 1.2 };
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut open = image
        .enumerate_pixels()
        .map(|(x, y, pixel)| {
            let (dx, dy) = (x as f32 + 0.5 - disc.x, y as f32 + 0.5 - disc.y);
            dx * dx + dy * dy > reach * reach && pixel[0].max(pixel[1]).max(pixel[2]) > 110
        })
        .collect::<Vec<_>>();
    let mut largest = 0;
    for start in 0..open.len() {
        let (mut stack, mut count) = (vec![start], 0);
        while let Some(at) = stack.pop() {
            if !std::mem::take(&mut open[at]) {
                continue;
            }
            count += 1;
            let (x, y) = (at % width, at / width);
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let next = (x.checked_add_signed(dx), y.checked_add_signed(dy));
                if let (Some(x), Some(y)) = next {
                    if x < width && y < height {
                        stack.push(y * width + x);
                    }
                }
            }
        }
        largest = largest.max(count);
    }
    largest
}

#[test]
fn nothing_but_stars_stands_beside_a_planet_or_moon() {
    for key in ["earth-like", "banded-gas-giant", "saturn-like", "exomoon"] {
        for seed in 1..=8 {
            for night in [false, true] {
                // The smallest moon of version 35 covered about 50 pixels here.
                let body = largest_body_beside(key, seed, night);
                assert!(body < 25, "{key} {seed} night {night}: {body} pixels");
            }
        }
    }
}

#[test]
fn the_night_from_orbit_is_dark_and_shows_what_is_built() {
    let mode = RenderExecutionMode::Automatic;
    for key in WORLDS {
        let view = |night, development| {
            let scene = OrbitScene { night, development };
            render_orbital_view(&planet(key, 4), SIZE, scene, mode)
        };
        let (day, night) = (mean(&view(false, 0)), mean(&view(true, 0)));
        // Molten rock gives light of its own; an abandoned city does not.
        let own_light = key == "lava-magma";
        let most = day * if own_light { 0.90 } else { 0.75 };
        assert!(night < most, "{key}: day {day:.0}, night {night:.0}");
        assert!(night > 4.0, "{key} night is black");
        // By day the same picture as with the number alone.
        assert!(view(false, 3) == render_orbital_view(&planet(key, 4), SIZE, 3, mode));
    }
    for key in ["earth-like", "mars-like", "mercury-like"] {
        let view = |development| {
            let scene = OrbitScene {
                night: true,
                development,
            };
            render_orbital_view(&planet(key, 6), SIZE, scene, mode)
        };
        let (wild, small, large) = (view(0), view(1), view(MAX_DEVELOPMENT));
        let (few, many) = (changed(&wild, &small), changed(&wild, &large));
        assert!(few > 0.0 && many > few, "{key}: {few:.4}, {many:.4}");
    }
}

#[test]
fn the_disc_is_where_the_page_is_told() {
    for key in ["earth-like", "saturn-like", "mercury-like"] {
        for seed in 1..=6 {
            let planet = planet(key, seed);
            let at = |width, height| orbital_disc(&planet, RenderSize { width, height });
            let (small, large) = (at(1280, 480), at(1920, 720));
            for (a, b) in [
                (small.x, large.x),
                (small.y, large.y),
                (small.radius, large.radius),
            ] {
                assert!((a * 1.5 - b).abs() < 0.01, "{key} {seed}: {a} {b}");
            }
            // Beside it there is room for a moon.
            let reach = small.radius * if planet.ringed { 1.92 } else { 1.12 };
            assert!(small.x - reach > 1280.0 * 0.10, "{key} {seed}: {small:?}");
        }
    }
}

/// How much brighter each pixel of the orbital view is with the largest
/// colony than without one.
fn colony_lights(key: &str, seed: u64) -> Vec<u8> {
    let mode = RenderExecutionMode::MultiThreaded { threads: 8 };
    let view = |development| render_orbital_view(&planet(key, seed), SIZE, development, mode);
    view(MAX_DEVELOPMENT)
        .pixels()
        .zip(view(0).pixels())
        .map(|(built, wild)| built[0].saturating_sub(wild[0]))
        .collect()
}

#[test]
fn equal_seeds_of_two_kinds_of_planet_settle_in_different_places() {
    let (mut shared, mut either) = (0, 0);
    for seed in 1..=8 {
        let (a, b) = (
            colony_lights("mercury-like", seed),
            colony_lights("dwarf-asteroid-like", seed),
        );
        for (a, b) in a.iter().zip(&b) {
            shared += usize::from(*a > 14 && *b > 14);
            either += usize::from(*a > 14 || *b > 14);
        }
    }
    assert!(either > 200, "no lights to compare: {either}");
    let share = shared as f64 / either as f64;
    // Large cities meet by chance; with the same places it was 0.98.
    assert!(share < 0.5, "{share:.2} of the lights coincide");
}

#[test]
fn a_closed_cloud_deck_hides_the_lights_below() {
    let brightest = |key| {
        (1..=8)
            .flat_map(|seed| colony_lights(key, seed))
            .max()
            .unwrap()
    };
    let (open, veiled) = (brightest("mercury-like"), brightest("venus-like"));
    assert!(veiled > 0, "not even a glow");
    assert!(veiled < 40 && open > 100, "open {open}, veiled {veiled}");
}
