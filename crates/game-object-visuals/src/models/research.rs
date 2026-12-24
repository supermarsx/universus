//! What the laboratory works on, each as one device on a bench, and the people
//! one can hire, each by the tools of the trade.

use crate::material::{
    amber, armour, cells, copper, frame, glass, gold, graphite, hazard, light, steel, windows,
    Material, Pattern, COMBUSTION, HYPERSPACE, IMPULSE,
};
use crate::math::{sin_cos, v3, V3};
use crate::render::{Model, Shell};
use crate::shape::{
    ball, bar, block, capsule, cone, crystal, dome, egg, faceted, hull, pipe, plate, rock, rod,
    section, solid, solid_of, torus,
};

fn glow(c: V3, power: f32) -> Material {
    light(c.x * power, c.y * power, c.z * power)
}

fn clear(r: f32, g: f32, b: f32) -> Material {
    Material {
        pattern: Pattern::Clear,
        ..glass().tinted(r, g, b).rough(0.05)
    }
}

/// A round foot with a lit ring, on which the devices stand.
fn foot(m: &mut Model, y: f32, r: f32, colour: V3) {
    m.add(solid(
        frame(0.12),
        [
            cone(r, r * 0.88, 0.055, 0.012).up().at(0.0, y, 0.0),
            rod(r * 0.70, 0.03, 0.006).up().at(0.0, y + 0.07, 0.0),
        ],
    ));
    m.add(solid(
        glow(colour, 2.4),
        [torus(r * 0.80, 0.010).up().at(0.0, y + 0.058, 0.0)],
    ));
}

/// Coils about a glowing column.
pub fn energy_technology() -> Model {
    let mut m = Model::default();
    let warm = v3(1.0, 0.66, 0.16);
    foot(&mut m, -0.72, 0.52, warm);
    m.add(solid(
        light(1.9, 0.78, 0.07).pattern(Pattern::Core),
        [rod(0.13, 0.58, 0.03).up()],
    ));
    m.lamp(v3(0.0, 0.0, 0.0), 0.14, warm * 0.20).always();
    m.add(solid(copper(), [torus(0.27, 0.050).up().at(0.0, -0.44, 0.0)]).row(7, 0.0, 0.147, 0.0));
    m.add(
        solid(
            armour(0.10),
            [block(0.055, 0.62, 0.045, 0.014).at(0.40, 0.0, 0.0)],
        )
        .around_from(3, 1, 25.0),
    );
    m.add(solid(
        armour(0.12),
        [cone(0.46, 0.30, 0.07, 0.015).up().at(0.0, 0.66, 0.0)],
    ));
    m.add(solid(gold(), [ball(0.11).at(0.0, 0.78, 0.0)]));
    m
}

/// A ruby rod between mirrors, with its ray.
pub fn laser_technology() -> Model {
    let mut m = Model::default();
    let red = v3(1.0, 0.10, 0.06);
    m.add(solid(
        frame(0.12),
        [block(0.86, 0.045, 0.24, 0.012).at(0.0, -0.34, 0.0)],
    ));
    m.add(solid(
        Material {
            glow: red * 0.30,
            ..clear(0.95, 0.10, 0.12)
        },
        [rod(0.125, 0.40, 0.01).at(-0.08, 0.0, 0.0)],
    ));
    m.add(solid_of(
        light(2.2, 1.8, 2.0),
        (0..7)
            .map(|k| torus(0.185, 0.013).at(-0.38 + 0.10 * k as f32, 0.0, 0.0))
            .collect(),
    ));
    for x in [-0.62, 0.46] {
        m.add(solid(
            armour(0.10),
            [
                block(0.055, 0.27, 0.23, 0.02).at(x, -0.04, 0.0),
                rod(0.11, 0.2, 0.0).at(x, 0.0, 0.0).cut(),
            ],
        ));
        m.add(solid(
            gold(),
            [pipe(0.125, 0.025, 0.062, 0.005).at(x, 0.0, 0.0)],
        ));
    }
    m.add(solid(steel(), [rod(0.10, 0.012, 0.0).at(-0.66, 0.0, 0.0)]));
    m.add(solid(
        steel(),
        [
            rod(0.085, 0.10, 0.008).at(0.60, 0.0, 0.0),
            rod(0.062, 0.12, 0.0).at(0.64, 0.0, 0.0).cut(),
        ],
    ));
    m.beam(v3(0.60, 0.0, 0.0), v3(1.45, 0.0, 0.0), (0.028, 0.022), red);
    m.lamp(v3(0.80, 0.0, 0.12), 0.02, red * 0.035).always();
    m
}

/// A glass tube in which sparks jump between two poles.
pub fn ion_technology() -> Model {
    let mut m = Model::default();
    let blue = v3(0.18, 0.62, 1.0);
    foot(&mut m, -0.74, 0.46, blue);
    for y in [-1.0, 1.0] {
        m.add(solid(
            armour(0.10),
            [rod(0.36, 0.08, 0.02).up().at(0.0, y * 0.56, 0.0)],
        ));
        m.add(solid(
            copper(),
            [
                rod(0.045, 0.12, 0.004).up().at(0.0, y * 0.42, 0.0),
                ball(0.090).at(0.0, y * 0.30, 0.0),
            ],
        ));
    }
    m.add(
        solid(steel(), [rod(0.020, 0.50, 0.004).up().at(0.32, 0.0, 0.0)]).around_from(6, 1, 15.0),
    );
    for (index, (x, z)) in [(-0.13, 0.05), (0.12, 0.10), (0.02, -0.12)]
        .into_iter()
        .enumerate()
    {
        let k = index as f32;
        let places = [
            v3(0.0, 0.24, 0.0),
            v3(x, 0.12 - 0.02 * k, z),
            v3(x * 0.5 - 0.04, 0.0, z * 0.6),
            v3(x * 1.1, -0.12 + 0.02 * k, z),
            v3(0.0, -0.24, 0.0),
        ];
        for pair in places.windows(2) {
            m.beam(pair[0], pair[1], (0.012, 0.012), blue);
        }
    }
    m.lamp(v3(0.0, 0.0, 0.20), 0.05, blue * 0.10).always();
    m.add(solid(
        glow(blue, 2.2),
        [torus(0.365, 0.010).up().at(0.0, 0.56, 0.0)],
    ));
    m.add(solid(
        steel(),
        [rod(0.13, 0.05, 0.01).up().at(0.0, 0.68, 0.0)],
    ));
    m
}

/// One cube within another; the inner one is not quite here.
pub fn hyperspace_technology() -> Model {
    let mut m = Model::default();
    let violet = HYPERSPACE;
    let corners = |size: f32| {
        let mut all = Vec::new();
        for x in [-size, size] {
            for y in [-size, size] {
                for z in [-size, size] {
                    all.push(v3(x, y, z));
                }
            }
        }
        all
    };
    let (outer, inner) = (corners(0.56), corners(0.25));
    let edges = |all: &[V3]| {
        let mut pairs = Vec::new();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let d = (*a - *b).abs();
                let apart = [d.x, d.y, d.z].iter().filter(|v| **v > 0.01).count();
                if apart == 1 {
                    pairs.push((*a, *b));
                }
            }
        }
        pairs
    };
    m.add(solid_of(
        steel(),
        edges(&outer)
            .into_iter()
            .map(|(a, b)| bar(a, b, 0.032))
            .collect(),
    ));
    m.add(solid_of(
        gold(),
        outer
            .iter()
            .map(|p| ball(0.062).at(p.x, p.y, p.z))
            .collect(),
    ));
    m.add(solid_of(
        glow(violet, 2.6),
        edges(&inner)
            .into_iter()
            .map(|(a, b)| bar(a, b, 0.018))
            .collect(),
    ));
    for (a, b) in outer.iter().zip(&inner) {
        m.beam(*a, *b, (0.009, 0.014), violet);
    }
    m.add(solid(
        light(1.1, 0.5, 2.0).pattern(Pattern::Core),
        [ball(0.13)],
    ));
    m.lamp(v3(0.0, 0.0, 0.0), 0.14, violet * 0.18).always();
    m
}

/// Hot green gas in a cage of magnets.
pub fn plasma_technology() -> Model {
    let mut m = Model::default();
    let green = v3(0.26, 1.0, 0.36);
    m.add(solid(
        light(green.x * 1.5, green.y * 1.5, green.z * 1.5).pattern(Pattern::Core),
        [torus(0.46, 0.115).up()],
    ));
    m.add(
        solid(
            armour(0.07),
            [pipe(0.205, 0.050, 0.055, 0.014).ry(90.0).at(0.46, 0.0, 0.0)],
        )
        .around_from(8, 1, 20.0),
    );
    m.add(
        solid(copper(), [torus(0.212, 0.018).ry(90.0).at(0.46, 0.0, 0.0)]).around_from(8, 1, 20.0),
    );
    m.add(solid(
        frame(0.08),
        [
            rod(0.13, 0.30, 0.02).up(),
            rod(0.19, 0.03, 0.008).up().at(0.0, 0.29, 0.0),
            rod(0.19, 0.03, 0.008).up().at(0.0, -0.29, 0.0),
        ],
    ));
    m.lamp(v3(0.0, 0.42, 0.0), 0.05, green * 0.06).always();
    m.lamp(v3(0.55, 0.10, 0.62), 0.04, green * 0.03).always();
    m.add(
        solid(
            steel(),
            [bar(v3(0.40, -0.18, 0.0), v3(0.62, -0.42, 0.0), 0.030)],
        )
        .around_from(4, 1, 45.0),
    );
    m.add(solid(
        frame(0.10),
        [pipe(0.70, 0.13, 0.035, 0.01).up().at(0.0, -0.44, 0.0)],
    ));
    m
}

/// A bell on a test stand with pumps and pipes, orange fire.
pub fn combustion_drive() -> Model {
    let mut m = Model::default();
    let fire = COMBUSTION;
    m.add(solid(
        steel().tinted(0.52, 0.47, 0.44).rough(0.34),
        [
            hull(&[
                section(-0.52, 0.0, 0.37, 0.37, 1.0),
                section(-0.25, 0.0, 0.29, 0.29, 1.0),
                section(0.02, 0.0, 0.15, 0.15, 1.0),
                section(0.12, 0.0, 0.11, 0.11, 1.0),
                section(0.24, 0.0, 0.17, 0.17, 1.0),
                section(0.42, 0.0, 0.17, 0.17, 1.0),
            ]),
            hull(&[
                section(-0.60, 0.0, 0.36, 0.36, 1.0),
                section(-0.25, 0.0, 0.265, 0.265, 1.0),
                section(0.0, 0.0, 0.12, 0.12, 1.0),
            ])
            .cut(),
        ],
    ));
    m.add(solid_of(
        copper(),
        (0..6)
            .map(|k| torus(0.375 - 0.034 * k as f32, 0.013).at(-0.50 + 0.072 * k as f32, 0.0, 0.0))
            .collect(),
    ));
    m.add(solid(
        armour(0.09),
        [
            rod(0.24, 0.10, 0.02).at(0.50, 0.0, 0.0),
            block(0.12, 0.10, 0.10, 0.02).at(0.42, 0.24, 0.0),
        ],
    ));
    m.add(
        solid(
            steel(),
            [
                rod(0.075, 0.13, 0.02).at(0.42, 0.0, 0.29),
                bar(v3(0.30, 0.0, 0.29), v3(0.12, 0.0, 0.17), 0.028),
                bar(v3(0.55, 0.0, 0.29), v3(0.60, 0.0, 0.12), 0.026),
            ],
        )
        .both(),
    );
    m.add(solid(
        light(5.0, 2.1, 0.5),
        [rod(0.13, 0.02, 0.0).at(-0.10, 0.0, 0.0)],
    ));
    m.flame(v3(-0.15, 0.0, 0.0), 0.24, 1.15, fire);
    m.flame(v3(-0.15, 0.0, 0.0), 0.12, 0.75, v3(1.0, 0.80, 0.45));
    m.lamp(v3(-0.45, 0.0, 0.0), 0.08, fire * 0.12).always();
    m
}

/// Rings one behind the other push a thin blue stream.
pub fn impulse_drive() -> Model {
    let mut m = Model::default();
    let blue = IMPULSE;
    for k in 0..4 {
        let (x, r) = (0.30 - 0.23 * k as f32, 0.30 + 0.035 * k as f32);
        m.add(solid(
            armour(0.08),
            [pipe(r, 0.085, 0.060, 0.018).at(x, 0.0, 0.0)],
        ));
        m.add(solid(
            glow(blue, 2.6),
            [torus(r - 0.088, 0.010).at(x, 0.0, 0.0)],
        ));
        m.add(
            solid(
                amber(),
                [block(0.045, 0.030, 0.035, 0.006).at(x, r + 0.02, 0.0)],
            )
            .around_from(4, 0, 45.0),
        );
    }
    m.add(
        solid(
            steel(),
            [bar(v3(-0.44, 0.33, 0.0), v3(0.46, 0.27, 0.0), 0.024)],
        )
        .around(4, 0),
    );
    m.add(solid(
        frame(0.08),
        [hull(&[
            section(0.34, 0.0, 0.10, 0.10, 1.0),
            section(0.48, 0.0, 0.29, 0.29, 1.0),
            section(0.74, 0.0, 0.25, 0.25, 1.0),
            section(0.84, 0.0, 0.12, 0.12, 1.0),
        ])],
    ));
    m.add(solid(
        light(1.6, 3.4, 5.0),
        [ball(0.095).at(0.34, 0.0, 0.0)],
    ));
    m.beam(v3(0.30, 0.0, 0.0), v3(-0.50, 0.0, 0.0), (0.05, 0.075), blue);
    m.flame(v3(-0.45, 0.0, 0.0), 0.13, 0.85, blue);
    m.lamp(v3(-0.10, 0.0, 0.0), 0.05, blue * 0.10).always();
    m
}

/// Four curved horns bend space until it is violet between them.
pub fn hyperspace_drive() -> Model {
    let mut m = Model::default();
    let violet = HYPERSPACE;
    let at = |x: f32, r: f32| v3(x, r, 0.0);
    m.add(
        solid(
            armour(0.08),
            [
                bar(at(0.45, 0.18), at(0.12, 0.46), 0.070),
                bar(at(0.12, 0.46), at(-0.30, 0.50), 0.058).blend(0.05),
                bar(at(-0.30, 0.50), at(-0.66, 0.24), 0.034).blend(0.05),
            ],
        )
        .around_from(5, 0, 18.0),
    );
    m.add(solid(glow(violet, 3.0), [ball(0.045).at(-0.68, 0.22, 0.0)]).around_from(5, 0, 18.0));
    m.add(solid(gold(), [bar(at(0.06, 0.462), at(-0.04, 0.470), 0.070)]).around_from(5, 0, 18.0));
    m.add(solid(
        frame(0.09),
        [hull(&[
            section(0.28, 0.0, 0.16, 0.16, 1.0),
            section(0.48, 0.0, 0.30, 0.30, 1.0),
            section(0.76, 0.0, 0.26, 0.26, 1.0),
            section(0.84, 0.0, 0.16, 0.16, 1.0),
        ])],
    ));
    m.add(solid(
        glass().tinted(0.004, 0.002, 0.010).rough(0.08),
        [ball(0.20).at(-0.22, 0.0, 0.0)],
    ));
    m.add(solid(
        light(0.9, 0.35, 1.9).pattern(Pattern::Core),
        [torus(0.285, 0.022).at(-0.22, 0.0, 0.0)],
    ));
    m.lamp(v3(0.12, 0.0, 0.0), 0.05, violet * 0.12).always();
    m.lamp(v3(-0.55, 0.0, 0.0), 0.05, violet * 0.10).always();
    m
}

/// An eye with many lenses on three legs.
pub fn espionage_technology() -> Model {
    let mut m = Model::default();
    m.add(solid(
        armour(0.11).tinted(0.30, 0.33, 0.38),
        [ball(0.42), rod(0.27, 0.3, 0.0).at(0.42, 0.0, 0.0).cut()],
    ));
    m.add(solid(steel(), [torus(0.29, 0.045).at(0.32, 0.0, 0.0)]));
    m.add(solid(gold(), [torus(0.215, 0.018).at(0.33, 0.0, 0.0)]));
    m.add(solid(glass(), [egg(0.12, 0.215, 0.215).at(0.27, 0.0, 0.0)]));
    m.add(solid(
        light(0.35, 2.4, 3.0),
        [
            torus(0.105, 0.012).at(0.385, 0.0, 0.0),
            ball(0.032).at(0.392, 0.0, 0.0),
        ],
    ));
    for (y, z, r) in [
        (0.36, 0.20, 0.075),
        (0.36, -0.20, 0.060),
        (-0.33, 0.27, 0.055),
    ] {
        m.add(solid(frame(0.05), [rod(r, 0.12, 0.012).at(0.18, y, z)]));
        m.add(solid(
            glass(),
            [egg(0.03, r * 0.78, r * 0.78).at(0.30, y, z)],
        ));
    }
    m.add(
        solid(
            steel(),
            [
                bar(v3(0.0, -0.36, 0.0), v3(0.40, -0.86, 0.0), 0.034),
                ball(0.050).at(0.40, -0.86, 0.0),
            ],
        )
        .around_from(3, 1, 30.0),
    );
    m.add(solid(
        steel(),
        [bar(v3(-0.14, 0.38, 0.0), v3(-0.22, 0.86, 0.0), 0.014)],
    ));
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.030).at(-0.22, 0.87, 0.0)],
    ));
    m
}

/// A processor on its board; light runs along the paths.
pub fn computer_technology() -> Model {
    let mut m = Model::default();
    let teal = v3(0.14, 0.90, 0.80);
    m.add(solid(
        graphite().tinted(0.012, 0.062, 0.060).rough(0.5),
        [block(0.80, 0.030, 0.80, 0.02)],
    ));
    m.add(solid(
        frame(0.10),
        [block(0.34, 0.055, 0.34, 0.012).at(0.0, 0.075, 0.0)],
    ));
    m.add(solid(
        steel().rough(0.3),
        [block(0.24, 0.045, 0.24, 0.015).at(0.0, 0.145, 0.0)],
    ));
    m.add(solid(
        glow(teal, 1.8),
        [
            block(0.105, 0.004, 0.105, 0.0).at(0.0, 0.191, 0.0),
            block(0.085, 0.02, 0.085, 0.0).at(0.0, 0.191, 0.0).cut(),
        ],
    ));
    m.add(solid(
        light(1.0, 3.2, 3.0),
        [block(0.030, 0.006, 0.030, 0.004).at(0.0, 0.192, 0.0)],
    ));
    // Gold legs at all four sides.
    for k in 0..6 {
        let at = -0.25 + 0.10 * k as f32;
        m.add(
            solid(
                gold(),
                [block(0.050, 0.014, 0.020, 0.004).at(0.375, 0.048, at)],
            )
            .around(4, 1),
        );
    }
    // Paths with light in them.
    for (k, (a, b, c)) in [
        (
            v3(0.42, 0.033, -0.15),
            v3(0.55, 0.033, -0.15),
            v3(0.70, 0.033, -0.34),
        ),
        (
            v3(0.42, 0.033, 0.05),
            v3(0.74, 0.033, 0.05),
            v3(0.74, 0.033, 0.10),
        ),
        (
            v3(0.42, 0.033, 0.25),
            v3(0.55, 0.033, 0.25),
            v3(0.62, 0.033, 0.46),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        m.add(
            solid(
                glow(teal, if k == 1 { 1.8 } else { 1.0 }),
                [
                    bar(a, b, 0.008),
                    bar(b, c, 0.008),
                    ball(0.018).at(c.x, c.y, c.z),
                ],
            )
            .around(4, 1),
        );
    }
    // Memory and small parts.
    for (x, z) in [(-0.60, -0.60), (0.60, 0.62)] {
        m.add(
            solid(
                graphite(),
                [block(0.10, 0.035, 0.045, 0.006).at(x, 0.062, z - 0.05)],
            )
            .row(2, 0.0, 0.0, 0.11),
        );
    }
    for (x, z) in [(0.62, -0.62), (-0.62, 0.62), (0.48, -0.66), (-0.48, 0.66)] {
        m.add(solid(
            steel(),
            [rod(0.045, 0.055, 0.008).up().at(x, 0.085, z)],
        ));
    }
    m.lamp(v3(0.0, 0.36, 0.0), 0.05, teal * 0.030).always();
    m
}

/// A brass orrery: a sun and planets on their arms.
pub fn astrophysics() -> Model {
    let mut m = Model::default();
    let warm = v3(1.0, 0.72, 0.34);
    foot(&mut m, -0.68, 0.40, warm);
    m.add(solid(
        gold(),
        [rod(0.030, 0.36, 0.004).up().at(0.0, -0.32, 0.0)],
    ));
    m.add(solid(
        light(2.4, 1.35, 0.35).pattern(Pattern::Core),
        [ball(0.170)],
    ));
    m.lamp(v3(0.0, 0.0, 0.0), 0.18, warm * 0.22).always();
    let worlds = [
        (0.36, 200.0, 0.050, (0.45, 0.30, 0.20)),
        (0.54, 40.0, 0.085, (0.08, 0.26, 0.55)),
        (0.76, 130.0, 0.120, (0.62, 0.42, 0.24)),
    ];
    for (index, (far, turn, r, (red, green, blue))) in worlds.into_iter().enumerate() {
        let y = -0.10 - 0.09 * index as f32;
        let (s, c) = sin_cos(turn * (std::f32::consts::PI / 180.0));
        m.add(solid(gold(), [torus(far, 0.009).up().at(0.0, 0.0, 0.0)]));
        m.add(solid(
            gold(),
            [
                bar(v3(0.0, y, 0.0), v3(far * c, y, far * s), 0.013),
                bar(v3(far * c, y, far * s), v3(far * c, 0.0, far * s), 0.010),
                rod(0.050, 0.020, 0.004).up().at(0.0, y, 0.0),
            ],
        ));
        m.add(solid(
            steel().metal(0.1).tinted(red, green, blue).rough(0.35),
            [ball(r).at(far * c, 0.0, far * s)],
        ));
        if index == 2 {
            m.add(solid(
                gold(),
                [pipe(0.205, 0.050, 0.004, 0.002)
                    .up()
                    .rz(18.0)
                    .at(far * c, 0.0, far * s)],
            ));
        }
        if index == 1 {
            m.add(solid(
                steel().tinted(0.6, 0.6, 0.6),
                [ball(0.024).at(far * c + 0.10, 0.07, far * s + 0.04)],
            ));
        }
    }
    m
}

/// A globe of nodes that all talk to each other.
pub fn intergalactic_research_network() -> Model {
    let mut m = Model::default();
    let teal = v3(0.20, 0.80, 1.0);
    let count = 16;
    let places: Vec<V3> = (0..count)
        .map(|k| {
            let y = 1.0 - (k as f32 + 0.5) * 2.0 / count as f32;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let (s, c) = sin_cos(k as f32 * 2.399_963);
            v3(c * r, y, s * r) * 0.70
        })
        .collect();
    let mut bars = Vec::new();
    for (i, a) in places.iter().enumerate() {
        let mut near: Vec<(f32, usize)> = places
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(j, b)| ((*a - *b).len(), j))
            .collect();
        near.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (_, j) in near.into_iter().take(3) {
            if i < j || !bars.iter().any(|(x, y)| (*x, *y) == (j, i)) {
                bars.push((i, j));
            }
        }
    }
    m.add(solid_of(
        steel(),
        bars.iter()
            .map(|(i, j)| bar(places[*i], places[*j], 0.014))
            .collect(),
    ));
    for (k, p) in places.iter().enumerate() {
        m.add(solid(
            if k % 4 == 0 { glow(teal, 2.8) } else { gold() },
            [ball(if k % 4 == 0 { 0.066 } else { 0.056 }).at(p.x, p.y, p.z)],
        ));
        if k % 4 == 0 {
            m.beam(v3(0.0, 0.0, 0.0), *p, (0.012, 0.008), teal);
        }
    }
    m.add(solid(
        armour(0.10),
        [ball(0.22), block(0.3, 0.018, 0.3, 0.0).cut()],
    ));
    m.add(solid(glow(teal, 2.6), [ball(0.205)]));
    m.lamp(v3(0.0, 0.34, 0.20), 0.04, teal * 0.05).always();
    m
}

/// A black ball so heavy that rings of light sag towards it.
pub fn graviton_technology() -> Model {
    let mut m = Model::default();
    let violet = v3(0.62, 0.30, 1.0);
    m.add(solid(
        glass().tinted(0.003, 0.002, 0.006).rough(0.06),
        [ball(0.23).at(0.0, -0.06, 0.0)],
    ));
    // A sheet of lines, bent into a funnel.
    let dip = |r: f32| -0.10 - 0.34 * crate::math::exp(-r * r * 5.5);
    let mut rings = Vec::new();
    for k in 1..7 {
        let r = 0.18 + 0.115 * k as f32;
        rings.push(torus(r, 0.010).up().at(0.0, dip(r) + 0.02, 0.0));
    }
    m.add(solid_of(glow(violet, 1.5), rings));
    for k in 0..16 {
        let (s, c) = sin_cos(k as f32 * std::f32::consts::TAU / 16.0);
        let at = |r: f32| v3(c * r, dip(r) + 0.02, s * r);
        m.add(solid(
            glow(violet, 0.9),
            [
                bar(at(0.25), at(0.40), 0.007),
                bar(at(0.40), at(0.60), 0.007),
                bar(at(0.60), at(0.87), 0.007),
            ],
        ));
    }
    m.add(solid(
        armour(0.12),
        [pipe(0.96, 0.085, 0.060, 0.02).up().at(0.0, -0.09, 0.0)],
    ));
    m.add(
        solid(
            amber(),
            [block(0.030, 0.075, 0.075, 0.010).at(0.92, -0.09, 0.0)],
        )
        .around_from(6, 1, 12.0),
    );
    m.lamp(v3(0.0, 0.42, 0.10), 0.04, violet * 0.09).always();
    m.lamp(v3(0.10, -0.12, 0.55), 0.03, violet * 0.025).always();
    m
}

/// Three shells of growing size, the nearest with its tip on a stand.
pub fn weapons_technology() -> Model {
    let mut m = Model::default();
    m.add(solid(
        frame(0.12),
        [block(0.78, 0.045, 0.34, 0.012).at(0.0, -0.66, 0.0)],
    ));
    for (x, r, tall, tip) in [
        (
            -0.46,
            0.125,
            0.52,
            amber().tinted(0.62, 0.055, 0.035).rough(0.32),
        ),
        (-0.06, 0.165, 0.70, steel().tinted(0.34, 0.36, 0.40)),
        (0.44, 0.215, 0.86, amber()),
    ] {
        m.add(solid(
            gold().tinted(0.80, 0.55, 0.24).rough(0.32),
            [
                rod(r, tall * 0.5, 0.012)
                    .up()
                    .at(x, -0.61 + tall * 0.5, 0.0),
                pipe(r + 0.014, 0.03, 0.020, 0.004).up().at(x, -0.585, 0.0),
                pipe(r + 0.02, 0.030, 0.014, 0.004)
                    .up()
                    .at(x, -0.535, 0.0)
                    .cut(),
            ],
        ));
        let y = -0.61 + tall;
        m.add(solid(
            tip,
            [hull(&[
                section(y - 0.01, 0.0, r * 0.97, r * 0.97, 1.0),
                section(y + r * 0.7, 0.0, r * 0.86, r * 0.86, 1.0),
                section(y + r * 1.6, 0.0, r * 0.50, r * 0.50, 1.0),
                section(y + r * 2.2, 0.0, r * 0.10, r * 0.10, 1.0),
            ])
            .up()
            .at(x, 0.0, 0.0)],
        ));
        m.add(solid(
            graphite(),
            [pipe(r * 1.005, 0.02, 0.020, 0.002)
                .up()
                .at(x, y - 0.06, 0.0)],
        ));
    }
    m
}

/// A projector that lifts a net of light over a small model.
pub fn shielding_technology() -> Model {
    let mut m = Model::default();
    let blue = v3(0.20, 0.66, 1.0);
    m.add(solid(
        armour(0.12),
        [
            cone(0.72, 0.64, 0.07, 0.016).up().at(0.0, -0.36, 0.0),
            rod(0.52, 0.03, 0.0).up().at(0.0, -0.28, 0.0).cut(),
        ],
    ));
    m.add(solid(
        glow(blue, 2.4),
        [torus(0.565, 0.012).up().at(0.0, -0.285, 0.0)],
    ));
    m.add(
        solid(
            amber(),
            [block(0.030, 0.045, 0.060, 0.008).at(0.685, -0.35, 0.0)],
        )
        .around_from(6, 1, 30.0),
    );
    m.shells.push(Shell {
        middle: v3(0.0, -0.28, 0.0),
        radius: 0.56,
        colour: blue,
        floor: -0.28,
        strength: 1.0,
    });
    // A small town inside.
    for (x, z, wide, tall) in [
        (0.0, 0.0, 0.080, 0.30),
        (0.20, 0.08, 0.065, 0.17),
        (-0.18, 0.12, 0.070, 0.20),
        (-0.10, -0.20, 0.075, 0.24),
        (0.14, -0.20, 0.060, 0.14),
    ] {
        m.add(solid(
            windows(0.07),
            [block(wide, tall * 0.5, wide, 0.006).at(x, -0.30 + tall * 0.5, z)],
        ));
    }
    m
}

/// Four layers of a hull, laid open like steps.
pub fn armour_technology() -> Model {
    let mut m = Model::default();
    let layers = [
        (armour(0.20), 0.0),
        (graphite().tinted(0.10, 0.11, 0.13), 0.13),
        (copper(), 0.26),
        (frame(0.16), 0.39),
    ];
    for (index, (material, down)) in layers.into_iter().enumerate() {
        let k = index as f32;
        let (wide, deep) = (0.60, 0.52);
        m.add(solid(
            material,
            [
                block(wide, 0.052, deep, 0.016).at(-0.15 + 0.13 * k, 0.22 - down, 0.09 * k - 0.10),
                rod(0.085, 0.2, 0.0)
                    .up()
                    .at(-0.55 + 0.13 * k, 0.22 - down, 0.22 + 0.09 * k)
                    .cut(),
            ],
        ));
    }
    // Cells of the honeycomb layer show at the edge of the second.
    m.add(
        solid(
            steel(),
            [crystal(0.040, 0.012, 0.004, 6).up().at(0.485, 0.150, -0.40)],
        )
        .row(9, 0.0, 0.0, 0.098),
    );
    m.add(solid(
        hazard(),
        [block(0.60, 0.004, 0.035, 0.0).at(-0.15, 0.273, -0.52)],
    ));
    for (x, z) in [(-0.66, -0.36), (0.36, -0.36), (0.36, 0.34)] {
        m.add(solid(
            steel(),
            [rod(0.035, 0.014, 0.006).up().at(x, 0.280, z)],
        ));
    }
    // What hit it and did not get through.
    m.add(solid(
        graphite().rough(0.8),
        [torus(0.085, 0.022).up().at(0.02, 0.272, 0.06)],
    ));
    m.add(solid(
        light(1.6, 0.42, 0.07),
        [rod(0.050, 0.006, 0.0).up().at(0.02, 0.273, 0.06)],
    ));
    m
}

/// A cap with a gold badge upon a folded map.
pub fn commander() -> Model {
    let mut m = Model::default();
    let cloth = graphite()
        .tinted(0.020, 0.040, 0.095)
        .metal(0.0)
        .rough(0.75);
    m.add(solid(
        cloth,
        [
            egg(0.66, 0.15, 0.62).at(-0.02, 0.24, 0.0).rz(9.0),
            rod(0.43, 0.13, 0.03).up().at(0.0, 0.05, 0.0).blend(0.10),
        ],
    ));
    m.add(solid(
        gold(),
        [pipe(0.442, 0.03, 0.030, 0.006).up().at(0.0, -0.030, 0.0)],
    ));
    m.add(solid(
        graphite()
            .tinted(0.012, 0.012, 0.014)
            .rough(0.10)
            .metal(0.0),
        [
            egg(0.40, 0.050, 0.42).at(0.31, -0.10, 0.0).rz(-14.0),
            rod(0.41, 0.3, 0.0).up().at(-0.02, 0.0, 0.0).cut(),
        ],
    ));
    m.add(solid(
        gold(),
        [
            crystal(0.075, 0.018, 0.012, 5).at(0.450, 0.15, 0.0),
            bar(v3(0.44, 0.13, 0.07), v3(0.38, 0.17, 0.22), 0.020),
            bar(v3(0.44, 0.13, -0.07), v3(0.38, 0.17, -0.22), 0.020),
        ],
    ));
    m
}

/// A brass sextant on its stand.
pub fn admiral() -> Model {
    let mut m = Model::default();
    let brass = gold().tinted(0.86, 0.58, 0.22);
    m.add(solid(
        brass,
        [
            pipe(0.74, 0.085, 0.030, 0.008).ry(90.0),
            plate(&[[0.0, 0.10], [-1.2, -1.15], [1.2, -1.15]], 0.5, 0.0).keep(),
        ],
    ));
    m.add(solid(
        brass,
        [
            bar(v3(0.0, 0.10, 0.0), v3(-0.50, -0.50, 0.0), 0.030),
            bar(v3(0.0, 0.10, 0.0), v3(0.50, -0.50, 0.0), 0.030),
            bar(v3(-0.24, -0.20, 0.0), v3(0.24, -0.20, 0.0), 0.022),
            ball(0.070).at(0.0, 0.10, 0.0),
        ],
    ));
    m.add(solid(
        steel(),
        [
            bar(v3(0.0, 0.10, 0.045), v3(0.17, -0.72, 0.045), 0.022),
            block(0.070, 0.050, 0.040, 0.010)
                .rz(12.0)
                .at(0.165, -0.70, 0.050),
        ],
    ));
    m.add(solid(
        graphite(),
        [
            rod(0.062, 0.24, 0.010).rz(8.0).at(-0.22, 0.03, 0.10),
            rod(0.080, 0.030, 0.006).rz(8.0).at(0.03, 0.065, 0.10),
        ],
    ));
    m.add(solid(
        glass(),
        [egg(0.02, 0.064, 0.064).rz(8.0).at(0.062, 0.070, 0.10)],
    ));
    m.add(solid(
        steel().rough(0.06),
        [block(0.010, 0.095, 0.070, 0.004)
            .rz(-20.0)
            .at(0.055, 0.20, 0.03)],
    ));
    m
}

/// A wrench across a cog.
pub fn engineer() -> Model {
    let mut m = Model::default();
    let mut teeth = vec![pipe(0.50, 0.17, 0.075, 0.012).ry(90.0)];
    for k in 0..12 {
        let turn = k as f32 * 30.0;
        let (s, c) = sin_cos(turn * (std::f32::consts::PI / 180.0));
        teeth.push(
            block(0.055, 0.070, 0.075, 0.012)
                .rz(turn - 90.0)
                .at(0.54 * c, 0.54 * s, 0.0),
        );
    }
    m.add(solid_of(steel().tinted(0.50, 0.52, 0.56), teeth));
    m.add(solid(
        frame(0.07),
        [
            bar(v3(-0.36, 0.0, 0.0), v3(0.36, 0.0, 0.0), 0.045),
            bar(v3(0.0, -0.36, 0.0), v3(0.0, 0.36, 0.0), 0.045),
            rod(0.13, 0.085, 0.012).ry(90.0),
        ],
    ));
    m.add(solid(
        amber(),
        [block(0.50, 0.055, 0.030, 0.016).rz(45.0).at(0.0, 0.0, 0.15)],
    ));
    for side in [-1.0, 1.0] {
        let at = 0.42 * side;
        m.add(solid(
            steel(),
            [
                rod(0.150, 0.040, 0.010).ry(90.0).at(at, at, 0.15),
                block(0.12, 0.062, 0.1, 0.0)
                    .rz(45.0)
                    .at(at + 0.09 * side, at + 0.09 * side, 0.15)
                    .cut(),
            ],
        ));
    }
    m
}

/// A pick, a lamp and a stone with a vein of metal.
pub fn geologist() -> Model {
    let mut m = Model::default();
    m.add(solid(
        Material {
            second: v3(0.80, 0.56, 0.24),
            ..crate::material::stone()
                .tinted(0.17, 0.15, 0.145)
                .pattern(Pattern::Ore)
        },
        [rock(0.50, 0.32, 0.40, 0.12, 4.0).at(-0.12, -0.36, 0.0)],
    ));
    m.add(solid(
        amber().tinted(0.34, 0.18, 0.08).metal(0.0).rough(0.6),
        [bar(v3(0.62, -0.62, 0.22), v3(-0.12, 0.46, 0.10), 0.042)],
    ));
    m.add(solid(
        steel(),
        [
            bar(v3(-0.13, 0.47, 0.10), v3(-0.44, 0.38, 0.12), 0.055),
            bar(v3(-0.44, 0.38, 0.12), v3(-0.66, 0.16, 0.13), 0.026).blend(0.05),
            bar(v3(-0.13, 0.47, 0.10), v3(0.20, 0.66, 0.09), 0.055),
            bar(v3(0.20, 0.66, 0.09), v3(0.42, 0.66, 0.08), 0.030).blend(0.05),
            ball(0.075).at(-0.12, 0.47, 0.10),
        ],
    ));
    for (x, y, lean) in [(-0.36, -0.10, 20.0), (-0.22, -0.05, -14.0)] {
        m.add(solid(
            clear(0.12, 0.46, 0.95),
            [crystal(0.055, 0.09, 0.09, 6).up().rz(lean).at(x, y, 0.16)],
        ));
    }
    m
}

/// A flask, a coil of light and a small robot hand.
pub fn technocrat() -> Model {
    let mut m = Model::default();
    let teal = v3(0.16, 0.90, 0.75);
    foot(&mut m, -0.70, 0.46, teal);
    m.add(solid(
        light(0.05, 0.75, 0.55).pattern(Pattern::Core),
        [
            ball(0.30).at(0.0, -0.18, 0.0),
            block(0.5, 0.3, 0.5, 0.0).at(0.0, 0.17, 0.0).cut(),
        ],
    ));
    m.add(solid(
        steel(),
        [
            torus(0.335, 0.016).up().at(0.0, -0.18, 0.0),
            torus(0.335, 0.016).at(0.0, -0.18, 0.0),
            torus(0.335, 0.016).ry(90.0).at(0.0, -0.18, 0.0),
            pipe(0.115, 0.018, 0.17, 0.006).up().at(0.0, 0.29, 0.0),
            torus(0.118, 0.022).up().at(0.0, 0.46, 0.0),
        ],
    ));
    m.lamp(v3(0.0, 0.05, 0.10), 0.06, teal * 0.07).always();
    m.add(solid(
        armour(0.09),
        [
            capsule(0.060, 0.02).at(0.0, 0.58, 0.0),
            dome(0.10).at(0.0, 0.52, 0.0),
        ],
    ));
    m.add(solid(
        cells(),
        [block(0.20, 0.008, 0.09, 0.003).rz(20.0).at(0.34, 0.60, 0.0)],
    ));
    m.add(solid(
        cells(),
        [block(0.20, 0.008, 0.09, 0.003)
            .rz(-20.0)
            .at(-0.34, 0.60, 0.0)],
    ));
    m.add(solid(
        steel(),
        [bar(v3(-0.18, 0.55, 0.0), v3(0.18, 0.55, 0.0), 0.014)],
    ));
    m.add(solid(
        faceted_light(),
        [faceted(&[
            section(-0.03, 0.0, 0.05, 0.05, 0.4),
            section(0.03, 0.0, 0.05, 0.05, 0.4),
        ])
        .at(0.0, 0.66, 0.0)],
    ));
    m
}

fn faceted_light() -> Material {
    light(1.2, 3.0, 2.6)
}
