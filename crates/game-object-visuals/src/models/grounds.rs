//! The grounds on which buildings are shown. Every building is one layer that
//! is laid over the ground that fits its planet.

use super::kit::stones;
use crate::material::stone;
use crate::math::{hash, sin_cos, v3, V3};
use crate::render::{Land, Model, Soil};
use crate::shape::{bar, cone, crystal, rock, solid};

fn land(seed: f32, hills: f32, colour: V3, second: V3, soil: Soil) -> Model {
    Model {
        land: Some(Land {
            level: 1.55,
            hills,
            seed,
            colour,
            second,
            airless: false,
            soil,
        }),
        own: Some(0),
        ..Model::default()
    }
}

/// Stones in these colours, away from the place where the building stands.
fn strewn(m: &mut Model, seed: i32, count: i32, colour: V3, second: V3) {
    let first = m.solids.len();
    stones(m, seed, count, 1.12, 2.3);
    for solid in &mut m.solids[first..] {
        solid.material = stone()
            .tinted(colour.x, colour.y, colour.z)
            .second(second.x, second.y, second.z);
    }
}

pub fn desert() -> Model {
    let mut m = land(
        3.0,
        0.9,
        v3(0.185, 0.115, 0.080),
        v3(0.345, 0.225, 0.150),
        Soil::Dust,
    );
    strewn(&mut m, 5, 46, v3(0.17, 0.115, 0.09), v3(0.36, 0.26, 0.19));
    m
}

pub fn green() -> Model {
    let mut m = land(
        27.0,
        0.75,
        v3(0.058, 0.092, 0.030),
        v3(0.150, 0.165, 0.062),
        Soil::Grass,
    );
    strewn(&mut m, 9, 16, v3(0.14, 0.135, 0.12), v3(0.30, 0.29, 0.26));
    // Trees in groups at the edge of the clearing.
    for k in 0..46 {
        let group = (k / 5) as f32;
        let (s, c) = sin_cos(group * 2.399_963 + 0.55 * hash(k, 9, 1));
        let far = 1.42 + 0.85 * hash(k / 5, 9, 2) + 0.24 * hash(k, 9, 3);
        let (x, z) = (c * far, s * far);
        if z > 0.55 {
            continue;
        }
        let tall = 0.10 + 0.09 * hash(k, 9, 4);
        let leaf = 0.7 + 0.6 * hash(k, 9, 5);
        m.add(solid(
            stone()
                .tinted(0.022 * leaf, 0.062 * leaf, 0.018 * leaf)
                .second(0.060 * leaf, 0.125 * leaf, 0.035),
            [
                rock(
                    tall * 0.40,
                    tall * 0.55,
                    tall * 0.40,
                    tall * 0.26,
                    k as f32 * 3.1,
                )
                .at(x, tall * 0.98, z),
                bar(v3(x, 0.0, z), v3(x, tall * 0.8, z), 0.006),
            ],
        ));
    }
    m
}

pub fn ice() -> Model {
    let mut m = land(
        51.0,
        1.0,
        v3(0.50, 0.57, 0.64),
        v3(0.76, 0.80, 0.84),
        Soil::Ice,
    );
    strewn(&mut m, 14, 22, v3(0.22, 0.25, 0.29), v3(0.60, 0.67, 0.73));
    // Broken floes that stand up.
    for k in 0..16 {
        let (s, c) = sin_cos(hash(k, 14, 1) * std::f32::consts::TAU);
        let far = 1.35 + 0.8 * hash(k, 14, 2);
        if s * far > 0.75 {
            continue;
        }
        let size = 0.05 + 0.08 * hash(k, 14, 3);
        m.add(solid(
            stone()
                .tinted(0.32, 0.50, 0.62)
                .second(0.66, 0.78, 0.86)
                .rough(0.3),
            [crystal(size * 0.6, size, size * 0.8, 4)
                .up()
                .rz(40.0 * (hash(k, 14, 4) - 0.5))
                .rx(40.0 * (hash(k, 14, 5) - 0.5))
                .at(c * far, size * 0.4, s * far)],
        ));
    }
    m
}

pub fn rocky() -> Model {
    let mut m = land(
        77.0,
        1.15,
        v3(0.135, 0.128, 0.122),
        v3(0.255, 0.242, 0.228),
        Soil::Rock,
    );
    strewn(&mut m, 21, 78, v3(0.12, 0.115, 0.11), v3(0.29, 0.275, 0.26));
    m
}

pub fn lava() -> Model {
    let mut m = land(
        96.0,
        1.05,
        v3(0.040, 0.036, 0.035),
        v3(0.105, 0.092, 0.086),
        Soil::Lava,
    );
    strewn(
        &mut m,
        33,
        46,
        v3(0.035, 0.032, 0.032),
        v3(0.11, 0.095, 0.09),
    );
    // Vents that smoke no more.
    for (x, z, size) in [(-1.75, -0.95, 0.20), (1.55, -1.35, 0.26)] {
        m.add(solid(
            stone()
                .tinted(0.035, 0.032, 0.032)
                .second(0.11, 0.095, 0.09),
            [
                cone(size * 1.6, size * 0.4, size * 0.7, 0.02)
                    .up()
                    .at(x, size * 0.4, z),
                rock(size * 0.9, size * 0.5, size * 0.8, size * 0.35, x).at(x, size * 0.3, z),
            ],
        ));
    }
    m
}

pub fn moon() -> Model {
    let mut m = land(
        161.0,
        0.8,
        v3(0.135, 0.132, 0.130),
        v3(0.255, 0.250, 0.245),
        Soil::Dust,
    );
    if let Some(land) = &mut m.land {
        land.airless = true;
    }
    strewn(
        &mut m,
        161,
        40,
        v3(0.13, 0.13, 0.128),
        v3(0.30, 0.295, 0.29),
    );
    m
}

/// Only stars and the planet below.
pub fn orbit() -> Model {
    Model {
        own: Some(0),
        ..Model::default()
    }
}
