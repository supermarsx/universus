//! Things for 48 pixels and less whose large models turn to grey crumbs at that
//! size or look like their neighbours. Each has a second one: a clear outline, one thing that only
//! this building has, and three or four colours that differ in brightness.
//! Seams and plates are as coarse as they must be to be seen at all.

use super::icons::{made, one, AMBER, DARK, GREEN, GREY, RED, STEEL, WHITE as PALE};
use super::ICON_VIEW;
use crate::detail::Skin;
use crate::material::{cells, light, stone, Material};
use crate::math::{sin_cos, v3, V3};
use crate::render::{Model, View};
use crate::shape::{
    ball, bar, block, capsule, cone, crystal, dome, egg, faces, hull, pipe, plate, rock, rod,
    section, solid_of, torus, Part, Solid,
};

/// Hard light from one side and a bright edge from behind, as on the large
/// pictures.
pub const SMALL_VIEW: View = View {
    dark: true,
    ..ICON_VIEW
};

/// Bluish, so that nobody takes it for stone.
const INGOT: Material = Material {
    metal: 0.80,
    rough: 0.24,
    ..STEEL.tinted(0.22, 0.36, 0.56)
};
/// The light is hard, brighter paint would lose its form.
const WHITE: Material = PALE.tinted(0.50, 0.525, 0.56);
/// Not clear: at this size the dark things seen through a crystal are holes.
const GEM: Material = Material {
    metal: 0.15,
    rough: 0.13,
    ..PALE.tinted(0.030, 0.20, 0.66).glowing(0.004, 0.040, 0.15)
};
const TEAL_LIGHT: Material = light(0.10, 1.05, 1.15);
const GREEN_LIGHT: Material = light(0.05, 1.15, 0.42);
const WARM_LIGHT: Material = light(1.25, 0.52, 0.10);
const VIOLET_LIGHT: Material = light(0.85, 0.32, 1.60);

/// Large plates with wide seams.
fn plated(solid: Solid, seed: i32) -> Solid {
    solid.dressed(Skin::Hull, 0.52, 0.018, seed, 0.0)
}

/// Sheets with ribs.
fn clad(solid: Solid, seed: i32) -> Solid {
    solid.dressed(Skin::Cladding, 0.55, 0.020, seed, 0.0)
}

/// Concrete.
fn cast(solid: Solid, seed: i32) -> Solid {
    solid.dressed(Skin::Cast, 0.70, 0.014, seed, 0.0)
}

fn gem(x: f32, z: f32, low: f32, radius: f32, half: f32, lean: f32) -> Solid {
    one(
        GEM,
        [crystal(radius, half, radius * 1.3, 6)
            .up()
            .rz(lean)
            .ry(12.0)
            .at(x, low + half, z)],
    )
}

/// A bar as it comes out of its mould: four sloped sides.
fn ingot(x: f32, y: f32) -> Solid {
    let (s, c) = (0.316_227_8, 0.948_683_3);
    one(
        INGOT,
        [faces(vec![
            (v3(c, s, 0.0), 0.128),
            (v3(-c, s, 0.0), 0.128),
            (v3(0.0, s, c), 0.335),
            (v3(0.0, s, -c), 0.335),
            (v3(0.0, 1.0, 0.0), 0.105),
            (v3(0.0, -1.0, 0.0), 0.105),
        ])
        .at(x, y, 0.0)],
    )
}

/// An open bin, full of bars.
fn metal_storage() -> Model {
    let mut all = vec![
        clad(
            one(
                GREY,
                [
                    block(0.86, 0.34, 0.52, 0.03).at(0.0, -0.38, 0.0),
                    block(0.74, 0.34, 0.42, 0.02).at(0.0, -0.18, 0.0).cut(),
                ],
            ),
            1,
        ),
        one(
            AMBER,
            [
                block(0.91, 0.065, 0.57, 0.02).at(0.0, -0.07, 0.0),
                block(0.74, 0.20, 0.42, 0.02).at(0.0, -0.07, 0.0).cut(),
            ],
        ),
        one(DARK, [block(0.05, 0.25, 0.04, 0.01).at(-0.44, -0.42, 0.53)]).row(3, 0.44, 0.0, 0.0),
    ];
    for (row, first) in [-0.51_f32, -0.34, -0.17].into_iter().enumerate() {
        for k in 0..4 - row {
            all.push(ingot(first + 0.34 * k as f32, 0.03 + 0.225 * row as f32));
        }
    }
    made(all)
}

/// A round basin from which blue points rise.
fn crystal_storage() -> Model {
    made(vec![
        plated(
            one(
                WHITE,
                [
                    cone(0.54, 0.76, 0.20, 0.03).up().at(0.0, -0.50, 0.0),
                    rod(0.62, 0.14, 0.02).up().at(0.0, -0.26, 0.0).cut(),
                ],
            ),
            2,
        ),
        one(
            DARK,
            [pipe(0.78, 0.09, 0.055, 0.02).up().at(0.0, -0.31, 0.0)],
        ),
        one(DARK, [rod(0.62, 0.06, 0.02).up().at(0.0, -0.73, 0.0)]),
        gem(0.0, 0.0, -0.36, 0.25, 0.60, 0.0),
        gem(-0.36, 0.08, -0.36, 0.18, 0.40, 15.0),
        gem(0.38, 0.06, -0.36, 0.19, 0.44, -15.0),
        gem(0.14, 0.34, -0.36, 0.12, 0.24, -8.0),
    ])
}

/// A white ball in a cradle, with a green belt that shows how full it is.
fn deuterium_tank() -> Model {
    made(vec![
        plated(one(WHITE, [ball(0.61).at(0.0, 0.10, 0.0)]), 3),
        one(
            GREEN_LIGHT,
            [pipe(0.645, 0.05, 0.085, 0.01).up().at(0.0, 0.10, 0.0)],
        ),
        plated(
            one(
                GREY,
                [
                    cone(0.70, 0.52, 0.17, 0.02).up().at(0.0, -0.60, 0.0),
                    ball(0.66).at(0.0, 0.10, 0.0).cut(),
                ],
            ),
            4,
        ),
        one(DARK, [rod(0.80, 0.06, 0.02).up().at(0.0, -0.78, 0.0)]),
        one(
            DARK,
            [
                rod(0.17, 0.09, 0.02).up().at(0.0, 0.76, 0.0),
                rod(0.25, 0.035, 0.01).up().at(0.0, 0.84, 0.0),
            ],
        ),
    ])
}

/// A low hall and a robot arm larger than it.
fn robotics_factory() -> Model {
    let tooth = |x: f32| {
        plate(
            &[[-0.22, -0.14], [0.22, -0.14], [0.22, 0.16], [-0.22, 0.0]],
            0.32,
            0.01,
        )
        .at(x, -0.10, -0.30)
    };
    let beam = |ax: f32, ay: f32, bx: f32, by: f32, radius: f32| -> Part {
        bar(v3(ax, ay, 0.26), v3(bx, by, 0.26), radius)
    };
    made(vec![
        cast(
            one(DARK, [block(0.92, 0.06, 0.62, 0.02).at(0.0, -0.74, 0.0)]),
            5,
        ),
        clad(
            one(
                WHITE,
                [block(0.66, 0.24, 0.32, 0.02).at(-0.22, -0.45, -0.30)],
            ),
            6,
        ),
        // Dark, so that the gripper stands out before it.
        one(DARK, [tooth(-0.66), tooth(-0.22), tooth(0.22)]),
        one(
            WARM_LIGHT,
            [block(0.36, 0.10, 0.02, 0.01).at(-0.40, -0.48, 0.04)],
        ),
        one(
            DARK,
            [cone(0.27, 0.20, 0.10, 0.02).up().at(0.52, -0.60, 0.26)],
        ),
        one(
            AMBER,
            [
                beam(0.52, -0.46, 0.66, 0.36, 0.115),
                beam(0.66, 0.36, -0.10, 0.66, 0.095),
            ],
        ),
        one(
            DARK,
            [
                rod(0.165, 0.15, 0.02).ry(90.0).at(0.52, -0.44, 0.26),
                rod(0.165, 0.15, 0.02).ry(90.0).at(0.66, 0.36, 0.26),
                rod(0.130, 0.14, 0.02).ry(90.0).at(-0.10, 0.66, 0.26),
            ],
        ),
        one(
            STEEL,
            [
                rod(0.085, 0.17, 0.01).ry(90.0).at(0.52, -0.44, 0.26),
                rod(0.085, 0.17, 0.01).ry(90.0).at(0.66, 0.36, 0.26),
            ],
        ),
        // The gripper.
        one(
            WHITE,
            [
                block(0.23, 0.06, 0.09, 0.01).at(-0.10, 0.46, 0.26),
                block(0.065, 0.16, 0.09, 0.01).at(-0.29, 0.30, 0.26),
                block(0.065, 0.16, 0.09, 0.01).at(0.09, 0.30, 0.26),
            ],
        ),
    ])
}

/// A small transport, its nose along x.
fn boat(at: V3, turn: f32) -> Vec<Solid> {
    vec![
        plated(
            one(
                WHITE,
                [hull(&[
                    section(-0.62, 0.0, 0.17, 0.20, 0.7),
                    section(-0.20, 0.03, 0.24, 0.27, 0.7),
                    section(0.30, 0.0, 0.17, 0.20, 0.7),
                    section(0.78, -0.06, 0.03, 0.04, 0.7),
                ])
                .ry(turn)
                .at(at.x, at.y, at.z)],
            ),
            7,
        ),
        one(
            GREEN,
            [
                plate(
                    &[[-0.62, 0.0], [-0.18, 0.0], [-0.46, 0.60], [-0.70, 0.60]],
                    0.045,
                    0.01,
                )
                .ry(turn)
                .at(at.x, at.y + 0.16, at.z),
                block(0.20, 0.035, 0.62, 0.01)
                    .ry(turn)
                    .at(at.x - 0.30, at.y - 0.04, at.z - 0.08),
            ],
        ),
        one(
            light(0.25, 0.85, 1.30),
            [capsule(0.085, 0.10)
                .ry(turn)
                .at(at.x + 0.28, at.y + 0.17, at.z - 0.06)],
        ),
    ]
}

/// A ship at rest on a landing pad.
fn alliance_depot() -> Model {
    let mut all = vec![
        plated(
            one(
                DARK,
                [cone(0.92, 0.80, 0.09, 0.02).up().at(0.0, -0.58, 0.0)],
            ),
            8,
        ),
        one(
            AMBER,
            [pipe(0.80, 0.11, 0.02, 0.005).up().at(0.0, -0.475, 0.0)],
        ),
        one(
            GREY,
            [
                block(0.05, 0.16, 0.05, 0.01).at(-0.30, -0.36, 0.20),
                block(0.05, 0.16, 0.05, 0.01).at(-0.30, -0.36, -0.20),
                block(0.05, 0.16, 0.05, 0.01).at(0.34, -0.36, 0.0),
            ],
        ),
    ];
    all.extend(boat(v3(-0.02, -0.08, 0.0), 16.0));
    made(all)
}

/// An open lid, and the head of a missile that looks out.
fn missile_silo() -> Model {
    let lid = |side: f32| {
        plated(
            one(
                GREY,
                [block(0.055, 0.36, 0.44, 0.02)
                    .rz(-24.0 * side)
                    .at(0.72 * side, -0.20, 0.04)],
            ),
            10,
        )
    };
    made(vec![
        cast(
            one(
                GREY,
                [
                    block(0.88, 0.13, 0.66, 0.03).at(0.0, -0.66, 0.0),
                    rod(0.40, 0.30, 0.0).up().at(0.0, -0.60, 0.06).cut(),
                ],
            ),
            9,
        ),
        one(
            AMBER,
            [pipe(0.50, 0.11, 0.06, 0.01).up().at(0.0, -0.49, 0.06)],
        ),
        one(WHITE, [rod(0.25, 0.42, 0.0).up().at(0.0, -0.32, 0.06)]),
        one(
            DARK,
            [
                rod(0.262, 0.055, 0.0).up().at(0.0, -0.02, 0.06),
                rod(0.256, 0.014, 0.0).up().at(0.0, -0.20, 0.06),
            ],
        ),
        one(
            RED,
            [
                cone(0.25, 0.15, 0.20, 0.0).up().at(0.0, 0.29, 0.06),
                cone(0.15, 0.02, 0.16, 0.0).up().at(0.0, 0.65, 0.06),
            ],
        ),
        // Both halves of the lid stand open.
        lid(-1.0),
        lid(1.0),
    ])
}

/// The tower with its wheel over the shaft, and a heap of red ore.
fn metal_mine() -> Model {
    let leg = |x: f32, z: f32| bar(v3(x, -0.70, z), v3(x * 0.42 - 0.10, 0.52, z * 0.5), 0.060);
    made(vec![
        cast(
            one(GREY, [block(0.92, 0.06, 0.60, 0.02).at(0.0, -0.76, 0.0)]),
            11,
        ),
        one(
            AMBER,
            [
                leg(-0.62, 0.36),
                leg(0.36, 0.36),
                leg(-0.62, -0.36),
                leg(0.36, -0.36),
                bar(v3(-0.50, -0.20, 0.28), v3(0.18, -0.20, 0.28), 0.045),
                bar(v3(-0.42, 0.18, 0.23), v3(0.08, 0.18, 0.23), 0.045),
                block(0.34, 0.05, 0.26, 0.01).at(-0.14, 0.52, 0.0),
            ],
        ),
        one(DARK, [torus(0.25, 0.070).ry(90.0).at(-0.14, 0.62, 0.30)]),
        one(
            STEEL,
            [
                rod(0.09, 0.08, 0.01).ry(90.0).at(-0.14, 0.62, 0.30),
                block(0.21, 0.030, 0.03, 0.0).at(-0.14, 0.62, 0.30),
                block(0.030, 0.21, 0.03, 0.0).at(-0.14, 0.62, 0.30),
            ],
        ),
        one(DARK, [block(0.24, 0.30, 0.20, 0.02).at(-0.14, -0.44, 0.0)]),
        one(
            stone().tinted(0.34, 0.105, 0.055).second(0.60, 0.25, 0.13),
            [
                rock(0.38, 0.30, 0.30, 0.10, 3.0).at(0.58, -0.60, 0.26),
                rock(0.20, 0.16, 0.18, 0.06, 5.0).at(0.22, -0.64, 0.46),
            ],
        ),
    ])
}

/// A tunnel into a rock from which crystals grow.
fn crystal_mine() -> Model {
    made(vec![
        one(
            stone().tinted(0.13, 0.13, 0.15).second(0.36, 0.36, 0.40),
            [
                rock(0.88, 0.62, 0.60, 0.16, 8.0).at(0.0, -0.42, -0.06),
                block(1.2, 0.30, 1.2, 0.0).at(0.0, -1.06, 0.0).cut(),
                block(0.27, 0.30, 0.6, 0.02).at(-0.24, -0.50, 0.50).cut(),
            ],
        ),
        one(
            AMBER,
            [
                block(0.36, 0.38, 0.10, 0.02).at(-0.24, -0.42, 0.50),
                block(0.25, 0.34, 0.20, 0.02).at(-0.24, -0.52, 0.50).cut(),
            ],
        ),
        one(
            WARM_LIGHT,
            [block(0.23, 0.26, 0.02, 0.0).at(-0.24, -0.48, 0.28)],
        ),
        gem(0.14, 0.02, -0.18, 0.21, 0.50, -10.0),
        gem(-0.28, -0.06, -0.10, 0.17, 0.38, 16.0),
        gem(0.54, 0.16, -0.34, 0.16, 0.34, -30.0),
    ])
}

/// Three columns with rings, joined by a pipe.
fn deuterium_synthesizer() -> Model {
    let mut all = vec![cast(
        one(DARK, [block(0.92, 0.07, 0.48, 0.02).at(0.0, -0.76, 0.0)]),
        12,
    )];
    for (k, (x, half)) in [(-0.58, 0.46), (0.0, 0.70), (0.58, 0.46)]
        .into_iter()
        .enumerate()
    {
        let top = -0.69 + 2.0 * half;
        all.push(plated(
            one(
                WHITE,
                [
                    rod(0.225, half, 0.02).up().at(x, -0.69 + half, 0.0),
                    dome(0.225).at(x, top, 0.0),
                ],
            ),
            13 + k as i32,
        ));
        for share in [0.30, 0.68] {
            all.push(one(
                GREEN_LIGHT,
                [pipe(0.262, 0.05, 0.060, 0.01)
                    .up()
                    .at(x, -0.69 + 2.0 * half * share, 0.0)],
            ));
        }
    }
    all.push(one(
        GREY,
        [
            bar(v3(-0.58, -0.48, 0.24), v3(0.58, -0.48, 0.24), 0.065),
            bar(v3(-0.58, 0.10, 0.0), v3(0.58, 0.10, 0.0), 0.060),
        ],
    ));
    made(all)
}

/// Blue panels that lean towards the sun.
fn solar_plant() -> Model {
    let mut all = vec![
        cast(
            one(GREY, [block(0.50, 0.06, 0.40, 0.02).at(0.0, -0.76, 0.0)]),
            16,
        ),
        one(
            DARK,
            [bar(v3(0.0, -0.72, -0.05), v3(0.0, 0.02, -0.10), 0.09)],
        ),
    ];
    for x in [-0.47, 0.47] {
        all.push(one(
            WHITE,
            [block(0.45, 0.60, 0.045, 0.015).rx(-32.0).at(x, 0.06, 0.0)],
        ));
        all.push(one(
            Material {
                pattern: crate::material::Pattern::Cells(0.27),
                metal: 0.0,
                rough: 0.42,
                ..cells().tinted(0.012, 0.060, 0.30).second(0.24, 0.30, 0.40)
            },
            [block(0.405, 0.555, 0.050, 0.0).rx(-32.0).at(x, 0.06, 0.004)],
        ));
    }
    made(all)
}

/// A ring of coils about something that burns.
fn fusion_reactor() -> Model {
    let coil = |k: u32| {
        let (s, c) = sin_cos(k as f32 * std::f32::consts::TAU / 8.0);
        torus(0.235, 0.075)
            .ry(90.0 - 45.0 * k as f32)
            .at(c * 0.62, -0.30, s * 0.62)
    };
    made(vec![
        plated(
            one(
                DARK,
                [cone(0.92, 0.84, 0.10, 0.02).up().at(0.0, -0.68, 0.0)],
            ),
            17,
        ),
        one(WARM_LIGHT, [torus(0.62, 0.17).up().at(0.0, -0.30, 0.0)]),
        solid_of(WHITE, (0..8).map(coil).collect()),
        one(
            GREY,
            [
                cone(0.27, 0.18, 0.40, 0.02).up().at(0.0, -0.22, 0.0),
                rod(0.24, 0.05, 0.01).up().at(0.0, 0.20, 0.0),
            ],
        ),
        one(light(1.7, 0.75, 0.22), [ball(0.27).at(0.0, 0.42, 0.0)]),
        one(
            DARK,
            [
                torus(0.31, 0.045).up().at(0.0, 0.42, 0.0),
                torus(0.31, 0.045).ry(80.0).at(0.0, 0.42, 0.0),
            ],
        ),
    ])
}

/// A portal crane over a hull.
fn shipyard() -> Model {
    let mut all = vec![
        cast(
            one(GREY, [block(0.94, 0.06, 0.52, 0.02).at(0.0, -0.76, 0.0)]),
            18,
        ),
        one(
            AMBER,
            [
                block(0.075, 0.62, 0.075, 0.01).at(-0.78, -0.08, 0.36),
                block(0.075, 0.62, 0.075, 0.01).at(0.78, -0.08, 0.36),
                block(0.075, 0.62, 0.075, 0.01).at(-0.78, -0.08, -0.36),
                block(0.075, 0.62, 0.075, 0.01).at(0.78, -0.08, -0.36),
                block(0.92, 0.10, 0.10, 0.01).at(0.0, 0.58, 0.36),
                block(0.92, 0.10, 0.10, 0.01).at(0.0, 0.58, -0.36),
            ],
        ),
        one(DARK, [block(0.19, 0.13, 0.48, 0.02).at(0.24, 0.66, 0.0)]),
        one(
            STEEL,
            [bar(v3(0.24, 0.55, 0.0), v3(0.24, 0.02, 0.0), 0.030)],
        ),
        plated(
            one(
                WHITE,
                [hull(&[
                    section(-0.64, -0.34, 0.20, 0.24, 0.5),
                    section(-0.10, -0.32, 0.27, 0.28, 0.5),
                    section(0.36, -0.38, 0.19, 0.21, 0.5),
                    section(0.68, -0.44, 0.04, 0.05, 0.5),
                ])],
            ),
            19,
        ),
        one(
            light(0.30, 0.90, 1.40),
            [rod(0.135, 0.03, 0.01).at(-0.65, -0.34, 0.0)],
        ),
        one(RED, [block(0.09, 0.30, 0.31, 0.02).at(-0.30, -0.36, 0.0)]),
    ];
    all.push(one(
        DARK,
        [
            block(0.06, 0.12, 0.26, 0.01).at(-0.44, -0.64, 0.0),
            block(0.06, 0.12, 0.26, 0.01).at(0.24, -0.64, 0.0),
        ],
    ));
    made(all)
}

/// A drum with bright floors, on top a sphere in two orbits.
fn research_lab() -> Model {
    made(vec![
        cast(
            one(DARK, [rod(0.86, 0.06, 0.02).up().at(0.0, -0.76, 0.0)]),
            20,
        ),
        plated(
            one(
                WHITE,
                [cone(0.66, 0.54, 0.34, 0.02).up().at(0.0, -0.38, 0.0)],
            ),
            21,
        ),
        one(
            TEAL_LIGHT,
            [
                pipe(0.658, 0.06, 0.050, 0.0).up().at(0.0, -0.46, 0.0),
                pipe(0.612, 0.06, 0.050, 0.0).up().at(0.0, -0.22, 0.0),
            ],
        ),
        one(GREY, [cone(0.42, 0.20, 0.09, 0.02).up().at(0.0, 0.04, 0.0)]),
        one(GEM, [ball(0.21).at(0.0, 0.42, 0.0)]),
        one(
            AMBER,
            [
                torus(0.40, 0.045).up().rz(28.0).at(0.0, 0.42, 0.0),
                torus(0.40, 0.045).up().rz(-52.0).at(0.0, 0.42, 0.0),
            ],
        ),
    ])
}

/// A dark cube that takes itself apart into small bright ones.
fn nanite_factory() -> Model {
    let mut all = vec![
        plated(
            one(
                DARK,
                [
                    block(0.58, 0.52, 0.52, 0.02).at(-0.12, -0.28, 0.0),
                    block(0.30, 0.30, 0.60, 0.0).at(0.36, 0.16, 0.20).cut(),
                ],
            ),
            22,
        ),
        one(
            TEAL_LIGHT,
            [
                block(0.46, 0.035, 0.54, 0.0).at(-0.12, -0.52, 0.02),
                block(0.035, 0.42, 0.54, 0.0).at(-0.44, -0.28, 0.02),
            ],
        ),
    ];
    for (k, (x, y, z, half)) in [
        (0.20, 0.03, 0.18, 0.13),
        (0.50, 0.08, 0.10, 0.11),
        (0.32, 0.36, 0.14, 0.11),
        (0.64, 0.40, 0.06, 0.085),
        (0.44, 0.62, 0.10, 0.075),
        (0.74, 0.70, 0.04, 0.055),
    ]
    .into_iter()
    .enumerate()
    {
        let material = if k % 2 == 0 { TEAL_LIGHT } else { WHITE };
        all.push(one(material, [block(half, half, half, 0.01).at(x, y, z)]));
    }
    made(all)
}

/// Dead ground on one side, green on the other, a tower between them.
fn terraformer() -> Model {
    let land = |side: f32| {
        [
            rock(0.90, 0.36, 0.62, 0.07, 4.0).at(0.0, -0.58, 0.0),
            block(1.0, 0.4, 1.0, 0.0).at(0.0, -1.04, 0.0).cut(),
            block(0.6, 1.0, 1.0, 0.0).at(0.6 * side, -0.5, 0.0).keep(),
        ]
    };
    let tree = |x: f32, z: f32, size: f32| {
        cone(0.17 * size, 0.01, 0.23 * size, 0.0)
            .up()
            .at(x, -0.28 + 0.20 * size, z)
    };
    made(vec![
        one(
            stone().tinted(0.36, 0.11, 0.05).second(0.62, 0.26, 0.12),
            land(-1.0),
        ),
        one(
            stone().tinted(0.05, 0.27, 0.07).second(0.16, 0.50, 0.12),
            land(1.0),
        ),
        one(
            GREEN,
            [
                tree(0.42, 0.20, 1.1),
                tree(0.64, -0.06, 0.9),
                tree(0.36, -0.20, 1.2),
            ],
        ),
        plated(
            one(
                WHITE,
                [cone(0.25, 0.13, 0.46, 0.02).up().at(0.0, 0.10, 0.0)],
            ),
            23,
        ),
        one(DARK, [cone(0.15, 0.29, 0.07, 0.01).up().at(0.0, 0.62, 0.0)]),
        one(TEAL_LIGHT, [dome(0.23).at(0.0, 0.69, 0.0)]),
    ])
}

/// A frame in space, open at the front, with a ship in it.
fn space_dock() -> Model {
    let mut all = vec![
        plated(
            one(
                AMBER,
                [
                    block(0.90, 0.10, 0.13, 0.02).at(0.0, 0.62, -0.20),
                    block(0.90, 0.10, 0.13, 0.02).at(0.0, -0.62, -0.20),
                    block(0.10, 0.70, 0.13, 0.02).at(-0.82, 0.0, -0.20),
                    block(0.07, 0.10, 0.34, 0.01).at(0.70, 0.62, 0.0),
                    block(0.07, 0.10, 0.34, 0.01).at(0.70, -0.62, 0.0),
                ],
            ),
            24,
        ),
        one(
            TEAL_LIGHT,
            [
                block(0.60, 0.022, 0.03, 0.0).at(0.0, 0.51, -0.10),
                block(0.60, 0.022, 0.03, 0.0).at(0.0, -0.51, -0.10),
            ],
        ),
        one(
            GREY,
            [
                bar(v3(-0.10, 0.60, -0.10), v3(-0.10, 0.16, 0.0), 0.045),
                bar(v3(-0.10, -0.60, -0.10), v3(-0.10, -0.16, 0.0), 0.045),
            ],
        ),
    ];
    all.push(plated(
        one(
            WHITE,
            [hull(&[
                section(-0.52, 0.0, 0.16, 0.18, 0.6),
                section(-0.05, 0.0, 0.24, 0.25, 0.6),
                section(0.46, 0.0, 0.17, 0.18, 0.6),
                section(0.90, -0.03, 0.03, 0.04, 0.6),
            ])],
        ),
        25,
    ));
    all.push(one(
        light(0.30, 0.90, 1.40),
        [rod(0.12, 0.05, 0.01).at(-0.54, 0.0, 0.0)],
    ));
    made(all)
}

/// Three joined domes on pale ground.
fn lunar_base() -> Model {
    let shell = |x: f32, z: f32, radius: f32, seed: i32| {
        plated(one(WHITE, [dome(radius).at(x, -0.56, z)]), seed)
    };
    made(vec![
        one(
            stone().tinted(0.30, 0.30, 0.31).second(0.52, 0.52, 0.53),
            [
                cone(0.95, 0.84, 0.10, 0.03).up().at(0.0, -0.66, 0.0),
                ball(0.17).at(-0.66, -0.52, 0.38).cut(),
            ],
        ),
        shell(0.04, -0.10, 0.56, 26),
        shell(-0.54, 0.02, 0.29, 27),
        shell(0.58, 0.16, 0.31, 28),
        one(
            WARM_LIGHT,
            [
                pipe(0.545, 0.05, 0.055, 0.0).up().at(0.04, -0.38, -0.10),
                pipe(0.285, 0.05, 0.045, 0.0).up().at(-0.54, -0.46, 0.02),
                pipe(0.305, 0.05, 0.045, 0.0).up().at(0.58, -0.46, 0.16),
            ],
        ),
        one(DARK, [block(0.13, 0.17, 0.10, 0.02).at(0.04, -0.44, 0.48)]),
        one(
            RED,
            [
                bar(v3(0.04, -0.04, -0.10), v3(0.04, 0.46, -0.10), 0.030),
                block(0.16, 0.10, 0.02, 0.0).at(0.20, 0.37, -0.10),
            ],
        ),
    ])
}

/// A dish that listens.
fn sensor_phalanx() -> Model {
    let way = v3(0.36, 0.46, 0.81).unit();
    let middle = v3(0.0, 0.10, -0.06);
    let hollow = middle + way * 0.40;
    let back = middle - way * 0.52;
    let tip = middle + way * 0.42;
    let (side, up) = (v3(0.914, 0.0, -0.406), v3(-0.187, 0.888, -0.421));
    let rim = |s: f32, u: f32| middle + way * 0.02 + side * (0.60 * s) + up * (0.60 * u);
    made(vec![
        plated(
            one(
                DARK,
                [cone(0.52, 0.42, 0.10, 0.02).up().at(0.0, -0.76, 0.0)],
            ),
            29,
        ),
        one(
            GREY,
            [
                cone(0.26, 0.16, 0.30, 0.02).up().at(0.0, -0.46, -0.10),
                bar(v3(0.0, -0.22, -0.12), back, 0.10),
            ],
        ),
        one(
            WHITE,
            [
                ball(0.70).at(middle.x, middle.y, middle.z),
                ball(0.80).at(hollow.x, hollow.y, hollow.z).cut(),
            ],
        ),
        one(
            AMBER,
            [
                bar(rim(0.0, 1.0), tip, 0.028),
                bar(rim(0.87, -0.5), tip, 0.028),
                bar(rim(-0.87, -0.5), tip, 0.028),
            ],
        ),
        one(RED, [ball(0.10).at(tip.x, tip.y, tip.z)]),
    ])
}

/// A ring that stands upright and holds another place.
fn jump_gate() -> Model {
    let mut all = vec![
        plated(
            one(DARK, [block(0.62, 0.11, 0.34, 0.02).at(0.0, -0.76, 0.0)]),
            30,
        ),
        plated(
            one(
                GREY,
                [pipe(0.78, 0.17, 0.13, 0.03).ry(90.0).at(0.0, 0.08, 0.0)],
            ),
            31,
        ),
        one(
            VIOLET_LIGHT.pattern(crate::material::Pattern::Core),
            [rod(0.62, 0.03, 0.0).ry(90.0).at(0.0, 0.08, 0.0)],
        ),
    ];
    for k in 0..6 {
        let (s, c) = sin_cos((k as f32 + 0.5) * std::f32::consts::TAU / 6.0);
        all.push(one(
            AMBER,
            [rod(0.095, 0.17, 0.01)
                .ry(90.0)
                .at(c * 0.695, 0.08 + s * 0.695, 0.0)],
        ));
    }
    made(all)
}

// --- Defences: the gun alone, its foot no wider than itself -------------------

const RED_LIGHT: Material = light(0.95, 0.030, 0.018);
const COPPER: Material = STEEL.tinted(0.72, 0.27, 0.10);

fn foot(seed: i32) -> Vec<Solid> {
    vec![
        plated(
            one(
                DARK,
                [cone(0.58, 0.46, 0.10, 0.02).up().at(0.0, -0.74, 0.0)],
            ),
            seed,
        ),
        one(
            GREY,
            [cone(0.30, 0.20, 0.20, 0.02).up().at(0.0, -0.46, 0.0)],
        ),
    ]
}

/// A box of rockets with red heads.
fn rocket_launcher() -> Model {
    let mut all = foot(40);
    let (s, c) = sin_cos(32.0_f32.to_radians());
    let place = |x: f32, y: f32| (x * c - y * s, 0.08 + x * s + y * c);
    all.push(clad(
        one(
            WHITE,
            [block(0.52, 0.36, 0.38, 0.02).rz(32.0).at(0.0, 0.08, 0.0)],
        ),
        41,
    ));
    for y in [-0.17, 0.17] {
        for z in [-0.19, 0.19] {
            let (x, y) = place(0.60, y);
            all.push(one(
                RED,
                [cone(0.145, 0.02, 0.16, 0.01).rz(32.0).at(x, y, z)],
            ));
        }
    }
    let (x, y) = place(-0.16, 0.0);
    all.push(one(
        AMBER,
        [block(0.075, 0.375, 0.395, 0.01).rz(32.0).at(x, y, 0.0)],
    ));
    made(all)
}

/// One thin barrel with a red point.
fn light_laser() -> Model {
    let mut all = foot(42);
    all.push(plated(
        one(WHITE, [egg(0.36, 0.27, 0.27).rz(22.0).at(-0.16, 0.0, 0.0)]),
        43,
    ));
    all.push(one(
        STEEL,
        [bar(v3(0.02, 0.07, 0.0), v3(0.74, 0.36, 0.0), 0.070)],
    ));
    all.push(one(RED_LIGHT, [ball(0.125).at(0.80, 0.385, 0.0)]));
    all.push(one(
        AMBER,
        [pipe(0.115, 0.05, 0.05, 0.01).rz(22.0).at(0.30, 0.183, 0.0)],
    ));
    made(all)
}

/// A heavy block with a large red lens.
fn heavy_laser() -> Model {
    let mut all = foot(44);
    all.push(plated(
        one(
            DARK,
            [block(0.46, 0.36, 0.38, 0.03).rz(10.0).at(-0.22, 0.12, 0.0)],
        ),
        45,
    ));
    all.push(one(
        STEEL,
        [cone(0.25, 0.34, 0.20, 0.02).rz(10.0).at(0.42, 0.235, 0.0)],
    ));
    all.push(one(RED_LIGHT, [ball(0.27).at(0.60, 0.266, 0.0)]));
    all.push(one(
        RED,
        [block(0.30, 0.06, 0.24, 0.01).rz(10.0).at(-0.29, 0.52, 0.0)],
    ));
    made(all)
}

/// Two rails held by coils of copper.
fn gauss_cannon() -> Model {
    let mut all = foot(46);
    let along = |t: f32| v3(-0.62 + 1.40 * t, -0.24 + 0.94 * t, 0.0);
    let side = v3(0.0, 0.0, 0.11);
    all.push(one(
        STEEL,
        [
            bar(along(0.10) + side, along(1.0) + side, 0.060),
            bar(along(0.10) - side, along(1.0) - side, 0.060),
        ],
    ));
    for k in 0..5 {
        let at = along(0.36 + 0.13 * k as f32);
        all.push(one(
            COPPER,
            [torus(0.200, 0.062).rz(33.9).at(at.x, at.y, at.z)],
        ));
    }
    let at = along(0.16);
    all.push(plated(
        one(
            WHITE,
            [block(0.27, 0.25, 0.27, 0.02)
                .rz(33.9)
                .at(at.x, at.y + 0.03, 0.0)],
        ),
        47,
    ));
    made(all)
}

/// A blue ball between the arms of a fork.
fn ion_cannon() -> Model {
    let mut all = foot(48);
    all.push(plated(
        one(
            WHITE,
            [
                pipe(0.58, 0.15, 0.13, 0.03).ry(90.0).at(0.0, 0.22, 0.0),
                block(0.30, 0.6, 0.4, 0.0).at(0.0, 0.82, 0.0).cut(),
            ],
        ),
        49,
    ));
    all.push(one(
        light(0.03, 0.30, 1.20),
        [ball(0.28).at(0.0, 0.22, 0.0)],
    ));
    all.push(one(
        AMBER,
        [
            ball(0.13).at(-0.36, 0.60, 0.0),
            ball(0.13).at(0.36, 0.60, 0.0),
        ],
    ));
    made(all)
}

/// A bulb of green fire and a wide mouth.
fn plasma_turret() -> Model {
    let mut all = foot(50);
    let green = light(0.10, 1.35, 0.30);
    all.push(one(green, [ball(0.36).at(-0.24, 0.06, 0.0)]));
    all.push(one(
        DARK,
        [
            torus(0.38, 0.055).rz(24.0).at(-0.24, 0.06, 0.0),
            torus(0.38, 0.055).up().rz(24.0).at(-0.24, 0.06, 0.0),
        ],
    ));
    all.push(one(
        STEEL,
        [
            cone(0.17, 0.42, 0.27, 0.01).rz(24.0).at(0.36, 0.33, 0.0),
            cone(0.10, 0.36, 0.25, 0.0)
                .rz(24.0)
                .at(0.42, 0.355, 0.0)
                .cut(),
        ],
    ));
    all.push(one(
        green,
        [cone(0.12, 0.31, 0.15, 0.0).rz(24.0).at(0.38, 0.337, 0.0)],
    ));
    made(all)
}

/// Half hoops of light over one mast.
fn small_shield_dome() -> Model {
    let blue = light(0.12, 0.95, 1.25);
    let hoop = |turn: f32| torus(0.62, 0.055).ry(turn).at(0.0, -0.50, 0.0);
    made(vec![
        plated(
            one(
                DARK,
                [cone(0.86, 0.78, 0.09, 0.02).up().at(0.0, -0.62, 0.0)],
            ),
            51,
        ),
        solid_of(
            blue,
            vec![
                hoop(20.0),
                hoop(80.0),
                hoop(140.0),
                block(1.0, 0.5, 1.0, 0.0).at(0.0, 0.0, 0.0).keep(),
            ],
        ),
        plated(
            one(
                WHITE,
                [cone(0.20, 0.11, 0.21, 0.02).up().at(0.0, -0.32, 0.0)],
            ),
            52,
        ),
        one(AMBER, [ball(0.13).at(0.0, -0.04, 0.0)]),
    ])
}

/// A closed violet dome with a crown, on a ring of white towers.
fn large_shield_dome() -> Model {
    let shell = Material {
        rough: 0.16,
        ..PALE.tinted(0.20, 0.055, 0.46).glowing(0.10, 0.025, 0.26)
    };
    let mut all = vec![
        plated(
            one(
                GREY,
                [cone(0.96, 0.90, 0.11, 0.02).up().at(0.0, -0.66, 0.0)],
            ),
            53,
        ),
        one(shell, [dome(0.80).at(0.0, -0.55, 0.0)]),
        one(
            light(0.95, 0.45, 1.70),
            [
                pipe(0.735, 0.05, 0.030, 0.0).up().at(0.0, -0.20, 0.0),
                pipe(0.520, 0.05, 0.030, 0.0).up().at(0.0, 0.08, 0.0),
                cone(0.16, 0.05, 0.13, 0.01).up().at(0.0, 0.34, 0.0),
            ],
        ),
    ];
    for k in 0..6 {
        let (s, c) = sin_cos((k as f32 + 0.25) * std::f32::consts::TAU / 6.0);
        all.push(one(
            WHITE,
            [cone(0.105, 0.055, 0.24, 0.01)
                .up()
                .at(c * 0.86, -0.42, s * 0.86)],
        ));
    }
    made(all)
}

// --- Ships that were five grey darts: each has its own plan from above -------

const BURN: Material = light(1.70, 0.62, 0.14);
const PULSE: Material = light(0.20, 0.75, 1.80);
const FOLD: Material = light(0.95, 0.35, 1.75);

/// A plate that lies flat; its outline is x and z.
fn deck(outline: &[[f32; 2]], half: f32) -> Part {
    plate(outline, half, 0.01).rx(90.0)
}

/// Small and swept, with red tips.
fn light_fighter() -> Model {
    made(vec![
        plated(
            one(
                WHITE,
                [hull(&[
                    section(-0.60, 0.0, 0.12, 0.16, 0.6),
                    section(0.00, 0.02, 0.15, 0.17, 0.6),
                    section(0.55, -0.01, 0.07, 0.08, 0.6),
                    section(0.98, -0.03, 0.01, 0.015, 0.6),
                ])],
            ),
            60,
        ),
        plated(
            one(
                GREY,
                [
                    deck(
                        &[[0.22, 0.0], [-0.42, 0.72], [-0.62, 0.72], [-0.50, 0.0]],
                        0.035,
                    ),
                    deck(
                        &[[0.22, 0.0], [-0.50, 0.0], [-0.62, -0.72], [-0.42, -0.72]],
                        0.035,
                    ),
                ],
            ),
            61,
        ),
        one(
            RED,
            [
                block(0.16, 0.055, 0.075, 0.01).at(-0.50, 0.0, 0.74),
                block(0.16, 0.055, 0.075, 0.01).at(-0.50, 0.0, -0.74),
                plate(
                    &[[-0.62, 0.10], [-0.24, 0.10], [-0.52, 0.42], [-0.68, 0.42]],
                    0.030,
                    0.01,
                ),
            ],
        ),
        one(PULSE, [egg(0.20, 0.085, 0.085).at(0.26, 0.13, 0.0)]),
        one(BURN, [ball(0.12).at(-0.64, 0.0, 0.0)]),
    ])
}

/// A slim body between two large engines on a cross beam.
fn cruiser() -> Model {
    let mut all = vec![
        plated(
            one(
                WHITE,
                [hull(&[
                    section(-0.70, 0.0, 0.13, 0.15, 0.4),
                    section(0.10, 0.0, 0.15, 0.17, 0.4),
                    section(0.60, 0.0, 0.13, 0.20, 0.4),
                    section(0.98, -0.02, 0.05, 0.10, 0.4),
                ])],
            ),
            62,
        ),
        one(GREY, [block(0.14, 0.05, 0.62, 0.01).at(-0.38, 0.0, 0.0)]),
        one(
            BLUE_PAINT,
            [block(0.09, 0.17, 0.20, 0.01).at(0.34, 0.0, 0.0)],
        ),
        one(DARK, [block(0.16, 0.10, 0.09, 0.02).at(-0.10, 0.18, 0.0)]),
    ];
    for z in [-0.60, 0.60] {
        all.push(plated(
            one(WHITE, [capsule(0.155, 0.32).at(-0.40, 0.0, z)]),
            63,
        ));
        all.push(one(PULSE, [ball(0.145).at(-0.80, 0.0, z)]));
    }
    made(all)
}

const BLUE_PAINT: Material = PALE.tinted(0.030, 0.15, 0.50);

/// Broad and dark, three amber turrets and a tower.
fn battleship() -> Model {
    let mut all = vec![
        plated(
            one(
                GREY,
                [hull(&[
                    section(-0.90, 0.0, 0.17, 0.30, 0.2),
                    section(-0.40, 0.0, 0.20, 0.38, 0.2),
                    section(0.40, -0.02, 0.17, 0.32, 0.2),
                    section(0.98, -0.05, 0.07, 0.09, 0.2),
                ])],
            ),
            64,
        ),
        plated(
            one(
                WHITE,
                [
                    block(0.20, 0.16, 0.20, 0.02).at(-0.62, 0.30, 0.0),
                    block(0.10, 0.12, 0.12, 0.02).at(-0.64, 0.54, 0.0),
                ],
            ),
            65,
        ),
        one(RED, [block(0.05, 0.03, 0.26, 0.01).at(-0.64, 0.68, 0.0)]),
        one(
            FOLD,
            [
                ball(0.11).at(-0.92, 0.0, 0.17),
                ball(0.11).at(-0.92, 0.0, -0.17),
            ],
        ),
    ];
    for x in [-0.22, 0.16, 0.52] {
        all.push(one(AMBER, [rod(0.150, 0.075, 0.02).up().at(x, 0.21, 0.0)]));
        all.push(one(
            DARK,
            [
                bar(v3(x, 0.24, 0.06), v3(x + 0.27, 0.27, 0.06), 0.035),
                bar(v3(x, 0.24, -0.06), v3(x + 0.27, 0.27, -0.06), 0.035),
            ],
        ));
    }
    made(all)
}

/// A fork with fire between its prongs.
fn battlecruiser() -> Model {
    let prong = |z: f32, seed: i32| {
        plated(
            one(
                WHITE,
                [hull(&[
                    section(-0.60, 0.0, 0.14, 0.13, 0.3),
                    section(0.30, 0.0, 0.13, 0.12, 0.3),
                    section(0.98, 0.0, 0.03, 0.04, 0.3),
                ])
                .at(0.0, 0.0, z)],
            ),
            seed,
        )
    };
    made(vec![
        prong(0.32, 66),
        prong(-0.32, 67),
        plated(
            one(DARK, [block(0.30, 0.17, 0.30, 0.02).at(-0.52, 0.0, 0.0)]),
            68,
        ),
        one(BURN, [capsule(0.095, 0.34).at(0.16, 0.0, 0.0)]),
        one(
            COPPER,
            [
                torus(0.135, 0.045).at(-0.06, 0.0, 0.0),
                torus(0.135, 0.045).at(0.16, 0.0, 0.0),
                torus(0.135, 0.045).at(0.38, 0.0, 0.0),
            ],
        ),
        one(
            VIOLET_PAINT,
            [
                deck(
                    &[[-0.20, 0.40], [-0.62, 0.86], [-0.88, 0.86], [-0.74, 0.40]],
                    0.040,
                ),
                deck(
                    &[
                        [-0.20, -0.40],
                        [-0.74, -0.40],
                        [-0.88, -0.86],
                        [-0.62, -0.86],
                    ],
                    0.040,
                ),
            ],
        ),
        one(
            FOLD,
            [
                ball(0.11).at(-0.80, 0.0, 0.14),
                ball(0.11).at(-0.80, 0.0, -0.14),
            ],
        ),
    ])
}

const VIOLET_PAINT: Material = PALE.tinted(0.22, 0.075, 0.46);

/// A wedge that carries one gun longer than itself.
fn destroyer() -> Model {
    made(vec![
        plated(
            one(
                WHITE,
                [
                    deck(&[[0.72, 0.0], [-0.80, 0.70], [-0.80, -0.70]], 0.13).at(0.0, -0.10, 0.0),
                    block(0.12, 0.3, 0.22, 0.0).at(-0.82, -0.10, 0.0).cut(),
                ],
            ),
            69,
        ),
        plated(
            one(DARK, [block(0.27, 0.15, 0.25, 0.03).at(-0.32, 0.15, 0.0)]),
            70,
        ),
        one(
            STEEL,
            [bar(v3(-0.10, 0.18, 0.0), v3(0.94, 0.18, 0.0), 0.085)],
        ),
        one(
            RED,
            [
                pipe(0.130, 0.07, 0.085, 0.01).at(0.88, 0.18, 0.0),
                pipe(0.125, 0.06, 0.045, 0.01).at(0.30, 0.18, 0.0),
            ],
        ),
        one(
            FOLD,
            [
                ball(0.12).at(-0.80, -0.08, 0.42),
                ball(0.12).at(-0.80, -0.08, -0.42),
            ],
        ),
    ])
}

pub type Small = (&'static str, fn() -> Model);

/// Ships are seen from higher up than on their pages: their plan tells them
/// apart, their side does not.
pub fn small_view(key: &str) -> View {
    let ship = [
        "light_fighter",
        "cruiser",
        "battleship",
        "battlecruiser",
        "destroyer",
    ];
    if ship.contains(&key) {
        View {
            yaw: -138.0,
            pitch: 44.0,
            ..SMALL_VIEW
        }
    } else {
        SMALL_VIEW
    }
}

pub const SMALL: &[Small] = &[
    ("light_fighter", light_fighter),
    ("cruiser", cruiser),
    ("battleship", battleship),
    ("battlecruiser", battlecruiser),
    ("destroyer", destroyer),
    ("rocket_launcher", rocket_launcher),
    ("light_laser", light_laser),
    ("heavy_laser", heavy_laser),
    ("gauss_cannon", gauss_cannon),
    ("ion_cannon", ion_cannon),
    ("plasma_turret", plasma_turret),
    ("small_shield_dome", small_shield_dome),
    ("large_shield_dome", large_shield_dome),
    ("metal_storage", metal_storage),
    ("crystal_storage", crystal_storage),
    ("deuterium_tank", deuterium_tank),
    ("robotics_factory", robotics_factory),
    ("alliance_depot", alliance_depot),
    ("missile_silo", missile_silo),
    ("metal_mine", metal_mine),
    ("crystal_mine", crystal_mine),
    ("deuterium_synthesizer", deuterium_synthesizer),
    ("solar_plant", solar_plant),
    ("fusion_reactor", fusion_reactor),
    ("shipyard", shipyard),
    ("research_lab", research_lab),
    ("nanite_factory", nanite_factory),
    ("terraformer", terraformer),
    ("space_dock", space_dock),
    ("lunar_base", lunar_base),
    ("sensor_phalanx", sensor_phalanx),
    ("jump_gate", jump_gate),
];
