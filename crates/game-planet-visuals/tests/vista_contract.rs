//! Properties of the surface view and the orbital view that no amount of
//! retuning may break. How good they look is judged from rendered images.

use game_planet_visuals::{
    render_orbital_view, render_surface_layer, render_surface_view, PlanetVisualProfile,
    ProfileSeedInput, RenderExecutionMode, RenderSize, SurfaceScene, TerrainDiagnosticAov,
    MAX_DEVELOPMENT,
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
fn settlements_grow_with_development_on_solid_ground_only() {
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
    assert!(at("gas-giant", 0).as_raw() == at("gas-giant", MAX_DEVELOPMENT).as_raw());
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
