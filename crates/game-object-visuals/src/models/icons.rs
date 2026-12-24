//! Icons. They are seen at 16 to 32 pixels, so each has two or three thick
//! forms and colours that differ in brightness, too; nothing thin, no seams.

use crate::material::{light, Material, Pattern};
use crate::math::{sin_cos, v3, V3};
use crate::render::Model;
use crate::shape::{
    ball, bar, block, capsule, cone, crystal, dome, egg, faceted, hull, pipe, plate, rock, rod,
    section, solid, solid_of, torus, Part, Solid,
};

const fn paint(r: f32, g: f32, b: f32) -> Material {
    Material {
        colour: v3(r, g, b),
        second: v3(r, g, b),
        metal: 0.10,
        rough: 0.38,
        glow: v3(0.0, 0.0, 0.0),
        pattern: Pattern::Plain,
    }
}

pub(super) const WHITE: Material = paint(0.72, 0.75, 0.79);
pub(super) const GREY: Material = paint(0.30, 0.34, 0.40);
pub(super) const DARK: Material = paint(0.085, 0.105, 0.14);
pub(super) const AMBER: Material = paint(0.88, 0.40, 0.055);
pub(super) const RED: Material = paint(0.70, 0.055, 0.040);
const BLUE: Material = paint(0.045, 0.27, 0.72);
const TEAL: Material = paint(0.03, 0.46, 0.44);
pub(super) const GREEN: Material = paint(0.06, 0.42, 0.13);
const VIOLET: Material = paint(0.34, 0.12, 0.66);
const PAPER: Material = paint(0.86, 0.82, 0.73);
const WOOD: Material = paint(0.36, 0.17, 0.065);
// Half metal: a mirror of a dark room would be black at this size.
pub(super) const STEEL: Material = Material {
    metal: 0.45,
    rough: 0.34,
    ..paint(0.66, 0.71, 0.78)
};
const GOLD: Material = Material {
    metal: 0.45,
    rough: 0.34,
    ..paint(1.0, 0.50, 0.085)
};
const COPPER: Material = Material {
    metal: 0.45,
    rough: 0.36,
    ..paint(0.90, 0.38, 0.17)
};

pub(super) fn made(solids: Vec<Solid>) -> Model {
    Model {
        solids,
        ..Model::default()
    }
}

pub(super) fn one<const N: usize>(material: Material, parts: [Part; N]) -> Solid {
    solid(material, parts)
}

/// A flat form that stands upright and shows its face.
fn face(outline: &[[f32; 2]], half: f32) -> Part {
    plate(outline, half, half * 0.45)
}

/// Not clear: at this size the dark things seen through a crystal are holes.
const GEM: Material = Material {
    rough: 0.13,
    glow: v3(0.012, 0.085, 0.22),
    ..paint(0.09, 0.42, 0.95)
};

// --- What a planet gives -----------------------------------------------------

fn metal() -> Model {
    let bar_of = |x: f32, y: f32, z: f32| {
        faceted(&[
            section(-0.52, 0.0, 0.17, 0.27, 0.25),
            section(-0.42, 0.0, 0.22, 0.33, 0.15),
            section(0.42, 0.0, 0.22, 0.33, 0.15),
            section(0.52, 0.0, 0.17, 0.27, 0.25),
        ])
        .ry(58.0)
        .at(x, y, z)
    };
    made(vec![
        one(STEEL, [bar_of(-0.42, -0.24, 0.0)]),
        one(STEEL, [bar_of(0.42, -0.24, 0.0)]),
        one(STEEL.tinted(0.78, 0.81, 0.86), [bar_of(0.0, 0.24, 0.0)]),
    ])
}

fn crystals() -> Model {
    let one_of = |x: f32, y: f32, z: f32, lean: f32, r: f32, half: f32| {
        solid(
            GEM,
            [crystal(r, half, r * 1.5, 6).up().rz(lean).at(x, y, z)],
        )
    };
    made(vec![
        one_of(0.0, 0.12, 0.0, 3.0, 0.30, 0.46),
        one_of(-0.42, -0.18, 0.08, 30.0, 0.21, 0.28),
        one_of(0.42, -0.16, 0.08, -28.0, 0.21, 0.30),
    ])
}

fn deuterium() -> Model {
    let mut m = made(vec![
        one(light(0.05, 0.95, 0.52), [rod(0.40, 0.42, 0.06).up()]),
        one(
            WHITE,
            [
                rod(0.48, 0.15, 0.06).up().at(0.0, 0.52, 0.0),
                rod(0.48, 0.15, 0.06).up().at(0.0, -0.52, 0.0),
            ],
        ),
        one(STEEL, [rod(0.17, 0.10, 0.03).up().at(0.0, 0.74, 0.0)]),
    ]);
    m.add(one(GREY, [rod(0.055, 0.44, 0.0).up().at(0.0, 0.0, 0.43)]).around_from(4, 1, 45.0));
    m
}

fn energy() -> Model {
    // A bolt, as thick as a loaf.
    let bolt = [
        [0.16, 0.92],
        [-0.50, -0.10],
        [-0.08, -0.10],
        [-0.22, -0.92],
        [0.50, 0.16],
        [0.08, 0.16],
    ];
    made(vec![one(
        Material {
            glow: v3(0.55, 0.30, 0.02),
            ..paint(1.0, 0.66, 0.05)
        },
        [face(&bolt, 0.17)],
    )])
}

fn dark_matter() -> Model {
    made(vec![
        one(paint(0.006, 0.004, 0.012).rough(0.10), [ball(0.50)]),
        one(
            light(0.75, 0.16, 1.75),
            [pipe(0.92, 0.27, 0.035, 0.02).up().rz(20.0).rx(16.0)],
        ),
    ])
}

fn debris() -> Model {
    made(vec![
        one(
            GREY.metal(0.7),
            [face(
                &[
                    [-0.92, -0.10],
                    [-0.34, -0.60],
                    [0.22, -0.22],
                    [0.10, 0.52],
                    [-0.58, 0.44],
                ],
                0.11,
            )
            .ry(20.0)],
        ),
        one(
            COPPER,
            [pipe(0.44, 0.16, 0.15, 0.02)
                .ry(66.0)
                .rx(24.0)
                .at(0.46, 0.34, 0.14)],
        ),
        one(
            STEEL,
            [bar(v3(-0.12, -0.70, 0.16), v3(0.84, -0.34, 0.16), 0.14)],
        ),
    ])
}

// --- Where one can go --------------------------------------------------------

fn world(land: Material, sea: Material) -> Vec<Solid> {
    let mut patches = Vec::new();
    for (x, y, r) in [
        (-0.35, 0.35, 0.42),
        (0.35, -0.10, 0.38),
        (-0.20, -0.52, 0.28),
        (0.42, 0.52, 0.22),
    ] {
        let at = v3(x, y, 0.60).unit() * 0.60;
        patches.push(ball(r).at(at.x, at.y, at.z));
    }
    let mut parts = patches;
    parts.push(ball(0.725).keep());
    vec![one(sea, [ball(0.70)]), solid_of(land, parts)]
}

fn overview() -> Model {
    let mut solids = world(GREEN, BLUE);
    solids.push(one(WHITE, [ball(0.20).at(0.78, 0.60, 0.30)]));
    made(solids)
}

fn planet() -> Model {
    let mut solids = vec![
        one(AMBER.tinted(0.80, 0.42, 0.14), [ball(0.62)]),
        one(
            PAPER.tinted(0.90, 0.72, 0.45),
            [
                pipe(0.66, 0.10, 0.075, 0.02).up().at(0.0, 0.18, 0.0),
                ball(0.635).keep(),
            ],
        ),
    ];
    solids.push(one(
        PAPER.tinted(0.78, 0.66, 0.50),
        [pipe(1.05, 0.24, 0.022, 0.01).up().rz(20.0).rx(12.0)],
    ));
    made(solids)
}

fn moons() -> Model {
    made(vec![one(
        WHITE.tinted(0.60, 0.60, 0.62).rough(0.8),
        [
            ball(0.80),
            ball(0.30).at(-0.35, 0.40, 0.80).cut(),
            ball(0.22).at(0.38, 0.05, 0.86).cut(),
            ball(0.17).at(-0.14, -0.42, 0.80).cut(),
            ball(0.13).at(0.30, 0.58, 0.62).cut(),
        ],
    )])
}

fn buildings() -> Model {
    let lit = light(1.6, 1.05, 0.45);
    made(vec![
        one(GREY, [block(0.30, 0.78, 0.30, 0.04).at(-0.10, 0.0, -0.05)]),
        one(WHITE, [block(0.28, 0.46, 0.30, 0.04).at(0.50, -0.32, 0.05)]),
        one(
            WHITE,
            [block(0.24, 0.32, 0.28, 0.04).at(-0.62, -0.46, 0.05)],
        ),
        one(lit, [block(0.19, 0.06, 0.02, 0.0).at(-0.10, 0.48, 0.255)]).row(4, 0.0, -0.28, 0.0),
        one(lit, [block(0.17, 0.06, 0.02, 0.0).at(0.50, -0.06, 0.355)]).row(2, 0.0, -0.28, 0.0),
        one(RED, [ball(0.09).at(-0.10, 0.86, -0.05)]),
    ])
}

fn research() -> Model {
    let mut m = made(vec![
        one(
            light(0.05, 0.60, 0.95),
            [cone(0.62, 0.30, 0.26, 0.05).up().at(0.0, -0.42, 0.0)],
        ),
        one(
            WHITE,
            [
                rod(0.17, 0.32, 0.02).up().at(0.0, 0.40, 0.0),
                cone(0.36, 0.16, 0.14, 0.03).up().at(0.0, -0.02, 0.0),
                torus(0.20, 0.06).up().at(0.0, 0.74, 0.0),
            ],
        ),
        one(WHITE, [rod(0.66, 0.05, 0.03).up().at(0.0, -0.72, 0.0)]),
    ]);
    for (x, y, r) in [(-0.16, -0.36, 0.09), (0.18, -0.46, 0.07)] {
        m.add(one(light(1.5, 2.4, 2.9), [ball(r).at(x, y, 0.40)]));
    }
    m
}

fn shipyard() -> Model {
    made(vec![
        one(
            AMBER,
            [
                bar(v3(-0.78, -0.75, 0.0), v3(-0.60, 0.55, 0.0), 0.09),
                bar(v3(0.78, -0.75, 0.0), v3(0.60, 0.55, 0.0), 0.09),
                block(0.88, 0.11, 0.13, 0.03).at(0.0, 0.62, 0.0),
            ],
        ),
        one(DARK, [bar(v3(0.0, 0.55, 0.0), v3(0.0, 0.02, 0.0), 0.05)]),
        one(
            WHITE,
            [hull(&[
                section(-0.46, 0.0, 0.17, 0.20, 0.8),
                section(0.0, 0.0, 0.21, 0.24, 0.8),
                section(0.52, 0.0, 0.03, 0.04, 1.0),
            ])
            .at(0.0, -0.18, 0.0)],
        ),
    ])
}

/// A small arrow of a ship, nose at x.
fn arrow_ship(m: &mut Model, at: V3, size: f32, skin: Material) {
    let s = size;
    let put = |part: Part| part.at(at.x, at.y, at.z);
    m.add(one(
        skin,
        [
            put(hull(&[
                section(-0.60 * s, 0.0, 0.14 * s, 0.17 * s, 0.7),
                section(-0.10 * s, 0.03 * s, 0.19 * s, 0.17 * s, 0.7),
                section(0.90 * s, -0.04 * s, 0.02 * s, 0.02 * s, 1.0),
            ])),
            put(plate(
                &[
                    [0.20 * s, 0.0],
                    [-0.72 * s, 0.78 * s],
                    [-0.50 * s, 0.0],
                    [-0.72 * s, -0.78 * s],
                ],
                0.050 * s,
                0.02 * s,
            )
            .flat()),
        ],
    ));
    m.add(one(
        paint(0.02, 0.10, 0.20).rough(0.1),
        [egg(0.22 * s, 0.10 * s, 0.10 * s).at(at.x + 0.12 * s, at.y + 0.16 * s, at.z)],
    ));
    m.add(one(
        light(4.5, 1.9, 0.45),
        [rod(0.12 * s, 0.05 * s, 0.0).at(at.x - 0.63 * s, at.y, at.z)],
    ));
}

fn fleet() -> Model {
    let mut m = Model::default();
    arrow_ship(&mut m, v3(0.35, 0.0, 0.10), 0.95, WHITE);
    arrow_ship(&mut m, v3(-0.62, 0.0, 0.80), 0.62, AMBER);
    arrow_ship(&mut m, v3(-0.62, 0.0, -0.72), 0.62, AMBER);
    // Seen from above and on a climb, or only a thin line is left of them.
    m.solids = m
        .solids
        .into_iter()
        .map(|solid| solid.swung(0, 52.0).swung(2, 34.0))
        .collect();
    m
}

fn galaxy() -> Model {
    // A dark disc under the arms keeps them visible on a light page.
    let mut m = made(vec![
        one(light(2.6, 1.7, 0.7), [egg(0.27, 0.16, 0.27)]),
        one(paint(0.035, 0.05, 0.19), [egg(0.98, 0.055, 0.98)]),
    ]);
    let mut arms = Vec::new();
    for arm in 0..2 {
        for k in 0..9 {
            let t = k as f32 / 8.0;
            let at = |t: f32| {
                let (s, c) = sin_cos(arm as f32 * std::f32::consts::PI + 0.3 + t * 3.6);
                let r = 0.26 + 0.70 * t;
                v3(c * r, 0.0, s * r)
            };
            arms.push(bar(at(t), at(t + 0.125), 0.13 - 0.075 * t).blend(0.05));
        }
    }
    m.add(solid_of(light(0.30, 0.50, 1.35), arms));
    // Seen more from above than the other icons, or it is only a line.
    m.solids = m
        .solids
        .into_iter()
        .map(|solid| solid.swung(0, 28.0).swung(2, -14.0))
        .collect();
    m
}

fn ranking() -> Model {
    made(vec![
        one(GOLD, [block(0.29, 0.56, 0.26, 0.03).at(0.0, -0.22, 0.0)]),
        one(STEEL, [block(0.27, 0.38, 0.26, 0.03).at(-0.57, -0.40, 0.0)]),
        one(COPPER, [block(0.27, 0.26, 0.26, 0.03).at(0.57, -0.52, 0.0)]),
        one(GOLD, [ball(0.20).at(0.0, 0.62, 0.0)]),
    ])
}

fn messages() -> Model {
    made(vec![
        one(PAPER, [block(0.84, 0.56, 0.07, 0.05)]),
        one(
            AMBER.tinted(0.72, 0.52, 0.32),
            [
                bar(v3(-0.76, 0.48, 0.09), v3(0.0, -0.10, 0.09), 0.055),
                bar(v3(0.76, 0.48, 0.09), v3(0.0, -0.10, 0.09), 0.055),
            ],
        ),
        one(RED, [rod(0.17, 0.05, 0.02).ry(90.0).at(0.0, -0.08, 0.12)]),
    ])
}

fn bubble(skin: Material, x: f32, y: f32, z: f32, w: f32, h: f32, tail: f32) -> Solid {
    one(
        skin,
        [
            block(w, h, 0.09, 0.08).at(x, y, z),
            face(&[[-0.15, 0.0], [0.15, 0.0], [0.16 * tail, -0.32]], 0.08).at(
                x + 0.30 * tail * w,
                y - h + 0.03,
                z,
            ),
        ],
    )
}

fn chat() -> Model {
    let mut m = made(vec![
        bubble(BLUE, 0.20, 0.30, -0.16, 0.60, 0.40, 1.0),
        bubble(WHITE, -0.20, -0.16, 0.16, 0.60, 0.40, -1.0),
    ]);
    m.add(one(DARK, [ball(0.085).at(-0.46, -0.16, 0.24)]).row(3, 0.26, 0.0, 0.0));
    m
}

fn language() -> Model {
    let mut m = made(vec![
        bubble(TEAL, 0.24, 0.28, -0.16, 0.62, 0.50, 1.0),
        bubble(WHITE, -0.24, -0.20, 0.16, 0.62, 0.50, -1.0),
    ]);
    // A Latin letter in front, a sign of another script behind.
    m.add(one(
        DARK,
        [
            bar(v3(-0.46, -0.50, 0.26), v3(-0.24, 0.12, 0.26), 0.065),
            bar(v3(-0.02, -0.50, 0.26), v3(-0.24, 0.12, 0.26), 0.065),
            bar(v3(-0.36, -0.28, 0.26), v3(-0.12, -0.28, 0.26), 0.055),
        ],
    ));
    m.add(one(
        PAPER,
        [
            bar(v3(0.28, 0.54, -0.06), v3(0.74, 0.54, -0.06), 0.050),
            bar(v3(0.52, 0.70, -0.06), v3(0.52, 0.54, -0.06), 0.050),
            bar(v3(0.64, 0.50, -0.06), v3(0.44, 0.10, -0.06), 0.050),
            bar(v3(0.44, 0.46, -0.06), v3(0.72, 0.10, -0.06), 0.050),
        ],
    ));
    m
}

fn shop() -> Model {
    made(vec![
        one(
            VIOLET,
            [faceted(&[
                section(-0.70, 0.0, 0.34, 0.66, 0.12),
                section(0.30, 0.0, 0.30, 0.56, 0.12),
            ])
            .up()],
        ),
        one(GOLD, [torus(0.27, 0.060).ry(90.0).at(0.0, 0.36, 0.0)]),
        one(
            Material {
                glow: v3(0.20, 0.05, 0.40),
                ..paint(0.62, 0.36, 0.98)
            },
            [crystal(0.20, 0.05, 0.16, 6).up().at(0.0, -0.22, 0.36)],
        ),
    ])
}

fn matrix() -> Model {
    let mut cubes = Vec::new();
    for (index, (x, y, z)) in [
        (-0.36, -0.36, 0.36),
        (0.36, -0.36, 0.36),
        (0.36, -0.36, -0.36),
        (-0.36, 0.36, 0.36),
        (0.36, 0.36, -0.36),
        (-0.36, 0.36, -0.36),
        (-0.36, -0.36, -0.36),
        (0.36, 0.36, 0.36),
    ]
    .into_iter()
    .enumerate()
    {
        let skin = if index == 7 {
            light(1.1, 0.45, 2.1)
        } else if index % 2 == 0 {
            VIOLET
        } else {
            GREY
        };
        cubes.push(one(skin, [block(0.30, 0.30, 0.30, 0.05).at(x, y, z)]));
    }
    made(cubes)
}

fn alliance() -> Model {
    // Three links that hold each other.
    let mut solids = Vec::new();
    for (k, skin) in [GOLD, STEEL, COPPER].into_iter().enumerate() {
        let (s, c) = sin_cos(k as f32 * std::f32::consts::TAU / 3.0 + std::f32::consts::FRAC_PI_2);
        solids.push(one(
            skin,
            [torus(0.42, 0.115)
                .ry(90.0)
                .rx(if k == 0 { 16.0 } else { -8.0 })
                .ry(if k == 1 { 22.0 } else { -12.0 })
                .at(c * 0.36, s * 0.36, 0.04 * k as f32)],
        ));
    }
    made(solids)
}

fn sword(lean: f32, z: f32) -> Vec<Solid> {
    let (s, c) = sin_cos((90.0 + lean) * (std::f32::consts::PI / 180.0));
    let at = |along: f32, across: f32| v3(along * c - across * s, along * s + across * c, z);
    vec![
        one(
            STEEL,
            [face(
                &[
                    [-0.32, -0.115],
                    [0.72, -0.10],
                    [0.95, 0.0],
                    [0.72, 0.10],
                    [-0.32, 0.115],
                ],
                0.045,
            )
            .rz(90.0 + lean)
            .at(0.0, 0.0, z)],
        ),
        one(GOLD, [bar(at(-0.36, -0.27), at(-0.36, 0.27), 0.075)]),
        one(WOOD, [bar(at(-0.42, 0.0), at(-0.72, 0.0), 0.075)]),
        one(GOLD, [ball(0.11).at(at(-0.80, 0.0).x, at(-0.80, 0.0).y, z)]),
    ]
}

fn war() -> Model {
    let mut solids = sword(42.0, -0.08);
    solids.extend(sword(-42.0, 0.08));
    made(solids)
}

fn diplomacy() -> Model {
    made(vec![
        one(
            PAPER,
            [
                block(0.50, 0.62, 0.045, 0.02).at(0.0, 0.02, 0.0),
                rod(0.13, 0.62, 0.03).at(0.0, 0.70, 0.02),
                rod(0.13, 0.62, 0.03).at(0.0, -0.66, 0.02),
            ],
        ),
        one(DARK, [block(0.34, 0.040, 0.02, 0.01).at(0.0, 0.42, 0.055)]).row(3, 0.0, -0.20, 0.0),
        one(RED, [rod(0.21, 0.06, 0.03).ry(90.0).at(0.24, -0.38, 0.10)]),
    ])
}

fn cog(radius: f32, teeth: usize, skin: Material, at: V3) -> Solid {
    let r = radius;
    let mut parts = vec![pipe(r * 0.80, r * 0.44, r * 0.22, 0.03)
        .ry(90.0)
        .at(at.x, at.y, at.z)];
    for k in 0..teeth {
        let turn = k as f32 * 360.0 / teeth as f32;
        let (s, c) = sin_cos(turn * (std::f32::consts::PI / 180.0));
        parts.push(block(r * 0.17, r * 0.17, r * 0.22, 0.03).rz(turn).at(
            at.x + 0.86 * r * c,
            at.y + 0.86 * r * s,
            at.z,
        ));
    }
    solid_of(skin, parts)
}

fn manage() -> Model {
    made(vec![
        cog(0.66, 8, STEEL, v3(-0.22, 0.18, 0.0)),
        cog(0.42, 7, AMBER, v3(0.54, -0.46, 0.06)),
    ])
}

fn arrow(skin: Material, from: V3, way: f32, long: f32) -> Solid {
    one(
        skin,
        [face(
            &[
                [0.0, -0.11],
                [long * 0.55, -0.11],
                [long * 0.55, -0.28],
                [long, 0.0],
                [long * 0.55, 0.28],
                [long * 0.55, 0.11],
                [0.0, 0.11],
            ],
            0.07,
        )
        .rz(way)
        .at(from.x, from.y, from.z)],
    )
}

fn transfer() -> Model {
    made(vec![
        arrow(TEAL, v3(-0.80, 0.42, 0.0), 0.0, 1.60),
        arrow(AMBER, v3(0.80, -0.42, 0.0), 180.0, 1.60),
    ])
}

fn shield_outline(size: f32) -> [[f32; 2]; 9] {
    [
        [0.0, 0.92],
        [0.36, 0.74],
        [0.72, 0.70],
        [0.70, 0.05],
        [0.46, -0.50],
        [0.0, -0.90],
        [-0.46, -0.50],
        [-0.70, 0.05],
        [-0.72, 0.62],
    ]
    .map(|p| [p[0] * size, p[1] * size])
}

fn privacy() -> Model {
    made(vec![
        one(BLUE, [face(&shield_outline(1.0), 0.13)]),
        one(
            WHITE,
            [
                rod(0.20, 0.04, 0.01).ry(90.0).at(0.0, 0.14, 0.15),
                face(
                    &[[-0.10, 0.10], [0.10, 0.10], [0.17, -0.42], [-0.17, -0.42]],
                    0.04,
                )
                .at(0.0, 0.0, 0.15),
            ],
        ),
    ])
}

fn lock() -> Model {
    made(vec![
        one(GOLD, [block(0.56, 0.44, 0.24, 0.07).at(0.0, -0.36, 0.0)]),
        one(
            STEEL,
            [
                torus(0.36, 0.095).ry(90.0).at(0.0, 0.30, 0.0),
                block(0.6, 0.5, 0.2, 0.0).at(0.0, 0.80, 0.0).keep(),
                bar(v3(-0.36, 0.32, 0.0), v3(-0.36, 0.0, 0.0), 0.095),
                bar(v3(0.36, 0.32, 0.0), v3(0.36, 0.0, 0.0), 0.095),
            ],
        ),
        one(
            DARK,
            [
                rod(0.12, 0.03, 0.0).ry(90.0).at(0.0, -0.27, 0.24),
                block(0.05, 0.16, 0.03, 0.0).at(0.0, -0.42, 0.24),
            ],
        ),
    ])
}

fn clock() -> Model {
    made(vec![
        one(
            STEEL,
            [
                pipe(0.82, 0.14, 0.14, 0.05).ry(90.0),
                rod(0.10, 0.10, 0.02).up().at(0.0, 0.92, 0.0),
            ],
        ),
        one(
            PAPER.tinted(0.88, 0.88, 0.86),
            [rod(0.70, 0.05, 0.0).ry(90.0)],
        ),
        one(
            DARK,
            [
                bar(v3(0.0, 0.0, 0.09), v3(0.0, 0.48, 0.09), 0.060),
                bar(v3(0.0, 0.0, 0.09), v3(0.32, -0.14, 0.09), 0.060),
                ball(0.09).at(0.0, 0.0, 0.09),
            ],
        ),
    ])
}

fn defences() -> Model {
    let mut m = made(vec![
        one(
            GREY,
            [cone(0.66, 0.50, 0.15, 0.03).up().at(0.0, -0.60, 0.0)],
        ),
        one(WHITE, [dome(0.46).at(0.0, -0.45, 0.0)]),
        one(
            STEEL,
            [bar(v3(0.10, -0.12, 0.10), v3(0.78, 0.52, 0.20), 0.115)],
        ),
        one(
            DARK,
            [bar(v3(0.72, 0.46, 0.19), v3(0.86, 0.59, 0.215), 0.145)],
        ),
        one(AMBER, [torus(0.475, 0.060).up().at(0.0, -0.40, 0.0)]),
    ]);
    m.add(one(light(5.0, 0.7, 0.3), [ball(0.09).at(0.89, 0.62, 0.22)]));
    m
}

fn missile_body(m: &mut Model, lean: f32, skin: Material, tip: Material) {
    m.add(one(
        skin,
        [hull(&[
            section(-0.62, 0.0, 0.22, 0.22, 1.0),
            section(0.34, 0.0, 0.22, 0.22, 1.0),
            section(0.40, 0.0, 0.21, 0.21, 1.0),
        ])
        .rz(lean)],
    ));
    m.add(one(
        tip,
        [hull(&[
            section(0.36, 0.0, 0.225, 0.225, 1.0),
            section(0.66, 0.0, 0.15, 0.15, 1.0),
            section(0.92, 0.0, 0.02, 0.02, 1.0),
        ])
        .rz(lean)],
    ));
    for turn in [0.0, 90.0, 180.0, 270.0] {
        m.add(one(
            tip,
            [face(
                &[[-0.80, 0.14], [-0.30, 0.14], [-0.56, 0.50], [-0.86, 0.52]],
                0.045,
            )
            .rx(turn + 20.0)
            .rz(lean)],
        ));
    }
    let (s, c) = sin_cos(lean * (std::f32::consts::PI / 180.0));
    m.add(one(
        light(5.0, 2.0, 0.4),
        [ball(0.17).at(-0.68 * c, -0.68 * s, 0.0)],
    ));
}

fn missiles() -> Model {
    let mut m = Model::default();
    missile_body(&mut m, 48.0, WHITE, RED);
    m
}

fn reports() -> Model {
    made(vec![
        one(WOOD, [block(0.60, 0.80, 0.06, 0.04)]),
        one(PAPER, [block(0.50, 0.66, 0.03, 0.01).at(0.0, -0.05, 0.07)]),
        one(STEEL, [block(0.24, 0.10, 0.07, 0.03).at(0.0, 0.74, 0.09)]),
        one(DARK, [block(0.34, 0.042, 0.02, 0.0).at(-0.04, 0.36, 0.10)]).row(3, 0.0, -0.22, 0.0),
        one(
            GREEN,
            [
                bar(v3(-0.20, -0.42, 0.12), v3(-0.04, -0.56, 0.12), 0.06),
                bar(v3(-0.04, -0.56, 0.12), v3(0.28, -0.26, 0.12), 0.06),
            ],
        ),
    ])
}

fn vacation() -> Model {
    let mut m = Model::default();
    // A parasol on an island.
    for k in 0..8 {
        let (s, c) = sin_cos((k as f32 + 0.5) * std::f32::consts::TAU / 8.0);
        let skin = if k % 2 == 0 { RED } else { WHITE };
        m.add(one(
            skin,
            [
                egg(0.84, 0.36, 0.84).at(0.0, 0.28, 0.0),
                egg(0.78, 0.30, 0.78).at(0.0, 0.24, 0.0).cut(),
                block(2.0, 1.0, 2.0, 0.0).at(0.0, -0.72, 0.0).cut(),
                // The slice of this panel.
                block(0.6, 1.0, 0.36, 0.0)
                    .ry(-(k as f32 + 0.5) * 45.0)
                    .at(c * 0.6, 0.3, s * 0.6)
                    .keep(),
            ],
        ));
    }
    m.add(one(
        WOOD,
        [bar(v3(0.0, 0.62, 0.0), v3(0.0, -0.62, 0.0), 0.055)],
    ));
    m.add(one(
        paint(0.86, 0.66, 0.36),
        [egg(0.80, 0.18, 0.62).at(0.0, -0.68, 0.0)],
    ));
    m
}

fn fields() -> Model {
    let mut m = Model::default();
    for (index, (x, z)) in [(-0.44, -0.44), (0.44, -0.44), (-0.44, 0.44), (0.44, 0.44)]
        .into_iter()
        .enumerate()
    {
        let skin = [GREEN, AMBER, TEAL, GREEN][index];
        m.add(one(skin, [block(0.38, 0.11, 0.38, 0.05).at(x, -0.10, z)]));
    }
    m.add(one(
        WHITE,
        [block(0.18, 0.24, 0.18, 0.03).at(0.44, 0.20, -0.44)],
    ));
    m
}

fn temperature() -> Model {
    made(vec![
        one(
            WHITE,
            [
                capsule(0.25, 0.52).up().at(0.0, 0.22, 0.0),
                ball(0.40).at(0.0, -0.52, 0.0).blend(0.06),
                block(0.10, 0.52, 0.2, 0.03).at(0.0, 0.22, 0.26).cut(),
                rod(0.27, 0.3, 0.0).ry(90.0).at(0.0, -0.52, 0.46).cut(),
            ],
        ),
        one(
            light(2.6, 0.22, 0.10),
            [
                bar(v3(0.0, -0.50, 0.13), v3(0.0, 0.38, 0.13), 0.085),
                egg(0.26, 0.26, 0.16).at(0.0, -0.52, 0.20),
            ],
        ),
    ])
}

fn phalanx() -> Model {
    made(vec![
        one(
            GREY,
            [cone(0.44, 0.17, 0.27, 0.04).up().at(0.0, -0.62, 0.0)],
        ),
        one(
            WHITE,
            [
                ball(0.80).at(0.20, 0.42, 0.34),
                ball(0.73).at(0.24, 0.47, 0.41).cut(),
                block(1.2, 1.2, 0.6, 0.0)
                    .rx(-28.0)
                    .ry(30.0)
                    .at(0.46, 0.78, 0.80)
                    .cut(),
            ],
        ),
        one(
            AMBER,
            [bar(v3(0.0, 0.05, 0.10), v3(0.34, 0.54, 0.62), 0.050)],
        ),
        one(light(0.5, 2.6, 3.4), [ball(0.12).at(0.36, 0.57, 0.66)]),
    ])
}

fn gate() -> Model {
    let mut m = Model::default();
    for side in [-1.0, 1.0] {
        m.add(one(
            WHITE,
            [face(
                &[
                    [0.92, -0.85],
                    [0.90, -0.20],
                    [0.66, 0.42],
                    [0.18, 0.92],
                    [0.34, 0.46],
                    [0.52, -0.10],
                    [0.50, -0.85],
                ]
                .map(|p: [f32; 2]| [p[0] * side, p[1]]),
                0.17,
            )],
        ));
    }
    m.add(one(
        light(1.1, 0.40, 2.0),
        [egg(0.28, 0.66, 0.05).at(0.0, -0.12, 0.0)],
    ));
    m.add(one(
        paint(0.004, 0.002, 0.01),
        [egg(0.13, 0.42, 0.09).at(0.0, -0.12, 0.0)],
    ));
    m
}

fn trophy() -> Model {
    made(vec![
        one(
            GOLD,
            [
                hull(&[
                    section(-0.18, 0.0, 0.12, 0.12, 1.0),
                    section(0.05, 0.0, 0.40, 0.40, 1.0),
                    section(0.72, 0.0, 0.52, 0.52, 1.0),
                ])
                .up(),
                rod(0.40, 0.3, 0.0).up().at(0.0, 0.86, 0.0).cut(),
                rod(0.10, 0.14, 0.02).up().at(0.0, -0.32, 0.0),
                cone(0.30, 0.14, 0.09, 0.02).up().at(0.0, -0.52, 0.0),
            ],
        ),
        one(
            GOLD,
            [
                torus(0.24, 0.060).ry(90.0).at(-0.55, 0.38, 0.0),
                torus(0.24, 0.060).ry(90.0).at(0.55, 0.38, 0.0),
                rod(0.44, 2.0, 0.0).up().at(0.0, 0.40, 0.0).cut(),
            ],
        ),
        one(WOOD, [block(0.40, 0.14, 0.32, 0.03).at(0.0, -0.74, 0.0)]),
    ])
}

fn market() -> Model {
    let mut m = made(vec![one(
        GOLD,
        [
            rod(0.065, 0.72, 0.02).up().at(0.0, -0.05, 0.0),
            bar(v3(-0.72, 0.46, 0.0), v3(0.72, 0.60, 0.0), 0.060),
            ball(0.13).at(0.0, 0.70, 0.0),
            cone(0.44, 0.16, 0.08, 0.03).up().at(0.0, -0.80, 0.0),
        ],
    )]);
    for (x, y, skin) in [(-0.66, -0.28, STEEL), (0.66, -0.14, STEEL)] {
        m.add(one(
            skin,
            [
                egg(0.36, 0.17, 0.36).at(x, y, 0.0),
                block(0.6, 0.3, 0.6, 0.0).at(x, y + 0.32, 0.0).cut(),
            ],
        ));
        m.add(one(
            GOLD,
            [
                bar(v3(x, y + 0.72, 0.0), v3(x - 0.30, y, 0.0), 0.028),
                bar(v3(x, y + 0.72, 0.0), v3(x + 0.30, y, 0.0), 0.028),
            ],
        ));
    }
    m.add(one(
        GEM,
        [crystal(0.13, 0.10, 0.12, 6).up().at(0.66, 0.02, 0.0)],
    ));
    m.add(one(
        COPPER,
        [block(0.20, 0.10, 0.14, 0.03).at(-0.66, -0.16, 0.0)],
    ));
    m
}

fn treasury() -> Model {
    let mut m = made(vec![
        one(WOOD, [block(0.76, 0.32, 0.46, 0.04).at(0.0, -0.42, 0.0)]),
        one(
            WOOD.tinted(0.44, 0.21, 0.08),
            [
                rod(0.46, 0.76, 0.03).at(0.0, 0.10, -0.24),
                block(1.0, 0.4, 0.8, 0.0)
                    .rx(-24.0)
                    .at(0.0, -0.32, -0.22)
                    .cut(),
            ],
        ),
        one(
            GOLD,
            [
                block(0.10, 0.34, 0.48, 0.02).at(-0.52, -0.42, 0.0),
                block(0.10, 0.34, 0.48, 0.02).at(0.52, -0.42, 0.0),
                block(0.14, 0.16, 0.05, 0.02).at(0.0, -0.28, 0.48),
            ],
        ),
    ]);
    for (x, z) in [
        (-0.36, 0.16),
        (0.0, 0.22),
        (0.34, 0.14),
        (-0.16, 0.0),
        (0.20, 0.0),
    ] {
        m.add(one(GOLD, [egg(0.22, 0.13, 0.20).at(x, -0.06, z)]));
    }
    m
}

fn flag() -> Model {
    let mut m = made(vec![
        one(
            STEEL,
            [bar(v3(-0.52, -0.92, 0.0), v3(-0.52, 0.88, 0.0), 0.060)],
        ),
        one(GOLD, [ball(0.12).at(-0.52, 0.94, 0.0)]),
    ]);
    let strip = |x: f32, turn: f32| block(0.26, 0.40, 0.035, 0.0).ry(turn).at(x, 0.42, 0.02);
    m.add(one(
        RED,
        [strip(-0.24, 14.0), strip(0.22, -16.0), strip(0.66, 12.0)],
    ));
    m
}

fn storage() -> Model {
    made(vec![
        one(
            WHITE,
            [
                rod(0.40, 0.56, 0.03).up().at(-0.32, -0.12, 0.0),
                cone(0.42, 0.10, 0.14, 0.02).up().at(-0.32, 0.58, 0.0),
            ],
        ),
        one(
            GREY,
            [
                rod(0.34, 0.38, 0.03).up().at(0.46, -0.30, 0.22),
                cone(0.36, 0.10, 0.11, 0.02).up().at(0.46, 0.19, 0.22),
            ],
        ),
        one(
            AMBER,
            [
                pipe(0.42, 0.04, 0.09, 0.02).up().at(-0.32, 0.18, 0.0),
                pipe(0.36, 0.04, 0.08, 0.02).up().at(0.46, -0.10, 0.22),
            ],
        ),
    ])
}

fn production() -> Model {
    made(vec![
        cog(0.70, 8, GREY.metal(0.7), v3(-0.14, -0.14, 0.0)),
        arrow(GREEN, v3(0.40, -0.40, 0.26), 90.0, 1.30),
    ])
}

// --- Orders to a fleet -------------------------------------------------------

fn crate_box(m: &mut Model, x: f32, y: f32, z: f32, s: f32) {
    m.add(one(
        AMBER.tinted(0.66, 0.36, 0.12),
        [block(s, s, s, 0.03).at(x, y, z)],
    ));
    m.add(one(
        WOOD,
        [
            block(s + 0.02, s * 0.17, s + 0.02, 0.01).at(x, y, z),
            block(s * 0.17, s + 0.02, s + 0.02, 0.01).at(x, y, z),
        ],
    ));
}

fn mission_transport() -> Model {
    let mut m = Model::default();
    crate_box(&mut m, -0.36, -0.34, 0.0, 0.38);
    crate_box(&mut m, 0.46, -0.40, 0.10, 0.32);
    crate_box(&mut m, -0.02, 0.36, 0.0, 0.32);
    m
}

fn mission_attack() -> Model {
    let mut m = made(vec![
        one(RED, [pipe(0.72, 0.13, 0.08, 0.03).ry(90.0)]),
        one(light(4.0, 0.35, 0.18), [ball(0.15)]),
    ]);
    m.add(one(RED, [block(0.20, 0.065, 0.075, 0.02).at(0.72, 0.0, 0.0)]).around(4, 2));
    m
}

fn mission_deploy() -> Model {
    made(vec![
        arrow(TEAL, v3(0.0, 0.92, 0.0), -90.0, 1.10),
        one(
            GREY,
            [pipe(0.76, 0.18, 0.11, 0.04).up().at(0.0, -0.56, 0.0)],
        ),
        one(
            light(0.3, 2.0, 1.2),
            [torus(0.67, 0.035).up().at(0.0, -0.44, 0.0)],
        ),
    ])
}

fn mission_espionage() -> Model {
    made(vec![
        one(
            WHITE,
            [
                egg(0.92, 0.50, 0.24),
                egg(0.50, 0.40, 0.30).at(0.0, 0.0, 0.24).cut(),
            ],
        ),
        one(TEAL, [ball(0.38).at(0.0, 0.0, 0.10)]),
        one(
            paint(0.004, 0.004, 0.008).rough(0.05),
            [ball(0.21).at(0.0, 0.0, 0.33)],
        ),
        one(light(4.0, 4.0, 4.0), [ball(0.055).at(-0.10, 0.12, 0.53)]),
    ])
}

fn mission_colonize() -> Model {
    let mut solids = vec![
        one(GREEN, [ball(0.92).at(0.0, -0.88, 0.0)]),
        one(
            STEEL,
            [bar(v3(-0.12, -0.02, 0.0), v3(-0.12, 0.92, 0.0), 0.050)],
        ),
        one(
            AMBER,
            [face(&[[-0.10, 0.92], [0.62, 0.66], [-0.10, 0.40]], 0.05)],
        ),
    ];
    solids.push(one(WHITE, [dome(0.24).at(-0.50, -0.14, 0.24)]));
    made(solids)
}

fn mission_harvest() -> Model {
    // A grab from above: two jaws, wide open, over a lump of scrap.
    let jaw = |side: f32| {
        face(
            &[
                [0.06, 0.42],
                [0.46, 0.30],
                [0.86, -0.10],
                [0.72, -0.62],
                [0.36, -0.86],
                [0.54, -0.50],
                [0.52, -0.14],
                [0.24, 0.08],
                [0.06, 0.12],
            ]
            .map(|p: [f32; 2]| [p[0] * side, p[1]]),
            0.17,
        )
    };
    made(vec![
        one(AMBER, [jaw(1.0), jaw(-1.0)]),
        one(
            GREY,
            [
                block(0.10, 0.28, 0.10, 0.03).at(0.0, 0.66, 0.0),
                rod(0.19, 0.20, 0.03).ry(90.0).at(0.0, 0.30, 0.0),
            ],
        ),
        one(
            COPPER,
            [rock(0.32, 0.27, 0.28, 0.06, 3.0).at(0.0, -0.52, 0.0)],
        ),
    ])
}

fn mission_expedition() -> Model {
    made(vec![
        one(GOLD, [pipe(0.80, 0.13, 0.15, 0.05).ry(90.0)]),
        one(PAPER, [rod(0.70, 0.06, 0.0).ry(90.0)]),
        one(
            RED,
            [face(&[[0.0, 0.60], [0.17, 0.0], [-0.17, 0.0]], 0.05)
                .rz(-32.0)
                .at(0.0, 0.0, 0.12)],
        ),
        one(
            DARK,
            [face(&[[0.0, -0.60], [-0.17, 0.0], [0.17, 0.0]], 0.05)
                .rz(-32.0)
                .at(0.0, 0.0, 0.12)],
        ),
        one(GOLD, [ball(0.10).at(0.0, 0.0, 0.17)]),
    ])
}

fn mission_destroy() -> Model {
    let mut m = Model::default();
    let grey = WHITE.tinted(0.52, 0.52, 0.55).rough(0.8);
    m.add(one(
        grey,
        [
            ball(0.72).at(-0.13, 0.0, 0.0),
            block(1.0, 1.4, 1.4, 0.0).rz(-14.0).at(0.96, 0.0, 0.0).cut(),
        ],
    ));
    m.add(one(
        grey,
        [
            ball(0.70).at(0.24, 0.04, 0.0),
            block(1.0, 1.4, 1.4, 0.0)
                .rz(-14.0)
                .at(-0.68, 0.0, 0.0)
                .cut(),
        ],
    ));
    m.add(one(light(5.0, 1.5, 0.25), [ball(0.60).at(0.05, 0.0, 0.0)]));
    m
}

fn mission_return() -> Model {
    // An arrow that comes about.
    made(vec![one(
        BLUE,
        [
            pipe(0.60, 0.22, 0.10, 0.04).ry(90.0),
            block(0.5, 0.5, 0.4, 0.0).at(-0.55, -0.55, 0.0).cut(),
            face(&[[-0.92, 0.02], [-0.08, 0.02], [-0.50, -0.50]], 0.10),
        ],
    )])
}

// --- Signs of alliances ------------------------------------------------------

fn star_outline(points: usize, outer: f32, inner: f32) -> Vec<[f32; 2]> {
    (0..points * 2)
        .map(|k| {
            let r = if k % 2 == 0 { outer } else { inner };
            let (s, c) = sin_cos(k as f32 * std::f32::consts::PI / points as f32);
            [s * r, c * r]
        })
        .collect()
}

fn sign_star() -> Model {
    made(vec![one(GOLD, [face(&star_outline(5, 0.92, 0.42), 0.13)])])
}

fn sign_comet() -> Model {
    made(vec![
        one(light(0.35, 1.0, 2.0), [ball(0.36).at(0.44, -0.42, 0.0)]),
        one(
            BLUE,
            [
                face(&[[0.24, -0.68], [0.70, -0.20], [-0.86, 0.88]], 0.08),
                face(&[[0.16, -0.60], [0.40, -0.40], [-0.92, 0.24]], 0.06),
                face(&[[0.60, -0.16], [0.40, -0.36], [-0.26, 0.94]], 0.06),
            ],
        ),
    ])
}

fn sign_rings() -> Model {
    made(vec![
        one(VIOLET, [ball(0.44)]),
        one(GOLD, [torus(0.80, 0.075).up().rz(24.0).rx(10.0)]),
        one(STEEL, [torus(0.80, 0.075).up().rz(-42.0).rx(12.0)]),
    ])
}

fn sign_shield() -> Model {
    made(vec![
        one(STEEL, [face(&shield_outline(1.0), 0.10)]),
        one(RED, [face(&shield_outline(0.78), 0.13)]),
        one(
            GOLD,
            [face(
                &[
                    [0.0, 0.42],
                    [0.46, 0.06],
                    [0.46, -0.20],
                    [0.0, 0.16],
                    [-0.46, -0.20],
                    [-0.46, 0.06],
                ],
                0.17,
            )],
        ),
    ])
}

fn sign_sword() -> Model {
    made(sword(-28.0, 0.0))
}

fn sign_crown() -> Model {
    let mut m = Model::default();
    m.add(one(
        GOLD,
        [pipe(0.70, 0.09, 0.17, 0.03).up().at(0.0, -0.42, 0.0)],
    ));
    m.add(
        one(
            GOLD,
            [
                cone(0.20, 0.03, 0.34, 0.02).up().at(0.64, 0.02, 0.0),
                ball(0.10).at(0.64, 0.40, 0.0),
            ],
        )
        .around_from(7, 1, 12.0),
    );
    m.add(one(RED, [ball(0.10).at(0.69, -0.42, 0.0)]).around_from(7, 1, 38.0));
    m.add(one(
        RED.rough(0.9),
        [egg(0.58, 0.36, 0.58).at(0.0, -0.24, 0.0)],
    ));
    m
}

fn sign_phoenix() -> Model {
    let wing = |side: f32| {
        face(
            &[
                [0.08, -0.30],
                [0.34, -0.18],
                [0.60, -0.28],
                [0.62, 0.04],
                [0.86, 0.10],
                [0.78, 0.38],
                [0.96, 0.72],
                [0.46, 0.44],
                [0.10, 0.16],
            ]
            .map(|p: [f32; 2]| [p[0] * side, p[1]]),
            0.08,
        )
    };
    made(vec![
        one(AMBER, [wing(1.0), wing(-1.0)]),
        one(
            RED,
            [
                egg(0.17, 0.42, 0.17).at(0.0, 0.0, 0.05),
                ball(0.16).at(0.0, 0.50, 0.08),
                face(
                    &[
                        [-0.16, -0.30],
                        [0.16, -0.30],
                        [0.30, -0.86],
                        [0.0, -0.66],
                        [-0.30, -0.86],
                    ],
                    0.07,
                ),
            ],
        ),
        one(GOLD, [cone(0.08, 0.0, 0.10, 0.0).at(0.17, 0.50, 0.12)]),
    ])
}

fn sign_wolf() -> Model {
    made(vec![
        one(
            GREY.tinted(0.38, 0.42, 0.48),
            [face(
                &[
                    [-0.72, 0.92],
                    [-0.30, 0.56],
                    [0.30, 0.56],
                    [0.72, 0.92],
                    [0.76, 0.10],
                    [0.34, -0.40],
                    [0.16, -0.88],
                    [-0.16, -0.88],
                    [-0.34, -0.40],
                    [-0.76, 0.10],
                ],
                0.12,
            )],
        ),
        one(
            WHITE,
            [face(
                &[
                    [0.0, 0.42],
                    [0.20, -0.30],
                    [0.11, -0.80],
                    [-0.11, -0.80],
                    [-0.20, -0.30],
                ],
                0.17,
            )],
        ),
        one(
            light(3.4, 1.7, 0.25),
            [
                face(&[[0.22, 0.10], [0.56, 0.28], [0.44, 0.02]], 0.15),
                face(&[[-0.22, 0.10], [-0.56, 0.28], [-0.44, 0.02]], 0.15),
            ],
        ),
        one(DARK, [ball(0.11).at(0.0, -0.76, 0.14)]),
    ])
}

fn sign_anchor() -> Model {
    made(vec![one(
        STEEL,
        [
            torus(0.18, 0.075).ry(90.0).at(0.0, 0.72, 0.0),
            bar(v3(0.0, 0.54, 0.0), v3(0.0, -0.72, 0.0), 0.095),
            bar(v3(-0.40, 0.34, 0.0), v3(0.40, 0.34, 0.0), 0.080),
            bar(v3(0.0, -0.76, 0.0), v3(0.52, -0.52, 0.0), 0.095),
            bar(v3(0.52, -0.52, 0.0), v3(0.72, -0.10, 0.0), 0.080),
            bar(v3(0.0, -0.76, 0.0), v3(-0.52, -0.52, 0.0), 0.095),
            bar(v3(-0.52, -0.52, 0.0), v3(-0.72, -0.10, 0.0), 0.080),
            face(&[[0.50, -0.12], [0.94, -0.18], [0.76, 0.18]], 0.08),
            face(&[[-0.50, -0.12], [-0.94, -0.18], [-0.76, 0.18]], 0.08),
        ],
    )])
}

pub type Icon = (&'static str, fn() -> Model);

/// Every icon that is drawn as a thing, by the name with which pages ask.
pub const ICONS: &[Icon] = &[
    ("metal", metal),
    ("crystal", crystals),
    ("deuterium", deuterium),
    ("energy", energy),
    ("darkMatter", dark_matter),
    ("debris", debris),
    ("storage", storage),
    ("production", production),
    ("clock", clock),
    ("overview", overview),
    ("buildings", buildings),
    ("research", research),
    ("shipyard", shipyard),
    ("fleet", fleet),
    ("galaxy", galaxy),
    ("ranking", ranking),
    ("messages", messages),
    ("chat", chat),
    ("shop", shop),
    ("matrix", matrix),
    ("alliance", alliance),
    ("war", war),
    ("diplomacy", diplomacy),
    ("manage", manage),
    ("transfer", transfer),
    ("lock", lock),
    ("privacy", privacy),
    ("language", language),
    ("moons", moons),
    ("defences", defences),
    ("missiles", missiles),
    ("reports", reports),
    ("vacation", vacation),
    ("planet", planet),
    ("fields", fields),
    ("temperature", temperature),
    ("phalanx", phalanx),
    ("gate", gate),
    ("trophy", trophy),
    ("market", market),
    ("treasury", treasury),
    ("flag", flag),
    ("m-transport", mission_transport),
    ("m-attack", mission_attack),
    ("m-deploy", mission_deploy),
    ("m-espionage", mission_espionage),
    ("m-colonize", mission_colonize),
    ("m-harvest", mission_harvest),
    ("m-expedition", mission_expedition),
    ("m-destroy", mission_destroy),
    ("m-return", mission_return),
    ("l-star", sign_star),
    ("l-comet", sign_comet),
    ("l-planet", planet),
    ("l-rings", sign_rings),
    ("l-shield", sign_shield),
    ("l-sword", sign_sword),
    ("l-crown", sign_crown),
    ("l-phoenix", sign_phoenix),
    ("l-wolf", sign_wolf),
    ("l-anchor", sign_anchor),
    ("l-compass", mission_expedition),
    ("l-galaxy", galaxy),
];
