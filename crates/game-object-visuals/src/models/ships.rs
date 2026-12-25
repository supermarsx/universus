//! Everything that flies. The nose points along x.
//!
//! Fighters are arrows, line ships blades, freighters carry boxes one can see.
//! The colour of the fire tells the drive: orange burns fuel, blue throws ions,
//! violet folds space.

use crate::material::{
    amber, armour, cells, copper, frame, glass, gold, graphite, hazard, light, steel, windows,
    Material, Pattern, COMBUSTION, HYPERSPACE, IMPULSE,
};
use crate::math::{v3, V3};
use crate::render::Model;
use crate::shape::{
    ball, bar, block, capsule, cone, dome, egg, faceted, hull, pipe, plate, rod, section, solid,
    torus, Section,
};

/// A nozzle with its fire. Its rim is at `x`.
fn engine(m: &mut Model, x: f32, y: f32, z: f32, radius: f32, long: f32, fire: V3) {
    m.add(solid(
        steel().tinted(0.34, 0.35, 0.38).rough(0.36),
        [
            cone(radius, radius * 0.72, long * 0.5, radius * 0.08).at(x + long * 0.5, y, z),
            cone(radius * 0.86, radius * 0.5, long * 0.42, 0.0)
                .at(x + long * 0.36, y, z)
                .cut(),
        ],
    ));
    m.add(solid(
        graphite(),
        [torus(radius * 0.93, radius * 0.07).at(x + long * 0.12, y, z)],
    ));
    m.add(solid(
        light(fire.x * 5.0, fire.y * 5.0, fire.z * 5.0),
        [rod(radius * 0.60, long * 0.05, 0.0).at(x + long * 0.42, y, z)],
    ));
    m.flame(v3(x + long * 0.25, y, z), radius * 0.62, radius * 5.0, fire);
}

/// A red, green or white lamp on the skin.
fn beacon(m: &mut Model, x: f32, y: f32, z: f32, colour: V3) {
    m.add(solid(
        light(colour.x * 5.0, colour.y * 5.0, colour.z * 5.0),
        [ball(0.011).at(x, y, z)],
    ));
}

const RED: V3 = v3(1.0, 0.08, 0.05);
const GREEN: V3 = v3(0.08, 1.0, 0.30);

fn turret(m: &mut Model, x: f32, y: f32, z: f32, size: f32) {
    let s = size;
    m.add(solid(
        frame(0.05),
        [
            rod(0.062 * s, 0.014 * s, 0.004).up().at(x, y, z),
            faceted(&[
                section(-0.055 * s, 0.0, 0.026 * s, 0.050 * s, 0.3),
                section(0.030 * s, 0.0, 0.026 * s, 0.048 * s, 0.3),
                section(0.068 * s, -0.008 * s, 0.012 * s, 0.036 * s, 0.3),
            ])
            .at(x, y + 0.036 * s, z),
        ],
    ));
    for side in [-0.022, 0.022] {
        m.add(solid(
            steel(),
            [
                rod(0.0085 * s, 0.10 * s, 0.001).at(x + 0.14 * s, y + 0.036 * s, z + side * s),
                pipe(0.0125 * s, 0.006 * s, 0.014 * s, 0.001).at(
                    x + 0.235 * s,
                    y + 0.036 * s,
                    z + side * s,
                ),
            ],
        ));
    }
}

/// A painted band about a hull, between two places along it.
fn band(m: &mut Model, sections: &[Section], from: f32, to: f32) {
    let wider: Vec<Section> = sections
        .iter()
        .map(|s| {
            section(
                s.x,
                s.y,
                s.half_height + 0.0035,
                s.half_width + 0.0035,
                s.round,
            )
        })
        .collect();
    m.add(solid(
        amber(),
        [
            faceted(&wider),
            block((to - from) * 0.5, 2.0, 2.0, 0.0)
                .at((from + to) * 0.5, 0.0, 0.0)
                .keep(),
        ],
    ));
}

/// Ribbed freight boxes in the colours of a harbour.
fn boxes(m: &mut Model, at: V3, half: V3, count: u32, step: f32) {
    let colours = [
        (0.55, 0.20, 0.06),
        (0.10, 0.23, 0.32),
        (0.42, 0.43, 0.44),
        (0.60, 0.38, 0.08),
    ];
    for index in 0..count {
        let (r, g, b) = colours[(index as usize * 7 + 1) % colours.len()];
        let x = at.x + step * index as f32;
        m.add(solid(
            armour(0.1)
                .tinted(r, g, b)
                .rough(0.5)
                .pattern(Pattern::Ribs(half.x * 0.28)),
            [block(half.x, half.y, half.z, 0.006).at(x, at.y, at.z)],
        ));
        m.add(solid(
            graphite(),
            [
                pipe(1.0, 0.2, half.x * 0.05, 0.0).at(x - half.x * 0.93, at.y, at.z),
                block(half.x * 0.05, half.y + 0.004, half.z + 0.004, 0.002)
                    .at(x - half.x * 0.93, at.y, at.z)
                    .keep(),
            ],
        ));
    }
}

/// Small, quick, one seat: an arrow with bent wings and two guns.
pub fn light_fighter() -> Model {
    let mut m = Model::default();
    m.add(solid(
        armour(0.11),
        [
            hull(&[
                section(-0.70, 0.02, 0.085, 0.150, 0.55),
                section(-0.35, 0.04, 0.130, 0.165, 0.60),
                section(0.05, 0.03, 0.125, 0.125, 0.65),
                section(0.50, -0.01, 0.075, 0.075, 0.80),
                section(1.00, -0.05, 0.014, 0.016, 1.00),
            ]),
            // Groove along the spine and a bay below.
            block(0.24, 0.02, 0.035, 0.006).at(-0.48, 0.175, 0.0).cut(),
            block(0.18, 0.02, 0.06, 0.006).at(-0.05, -0.105, 0.0).cut(),
        ],
    ));
    canopy(&mut m, 0.17, 0.115, (0.235, 0.085, 0.078), -5.0);
    let wing = [
        [-0.58, 0.10],
        [0.10, 0.10],
        [-0.08, 0.38],
        [-0.36, 0.80],
        [-0.54, 0.82],
        [-0.50, 0.42],
    ];
    wings(&mut m, &wing, 9.0, v3(0.0, 0.02, 0.0), 0.62);
    // Guns under the wings.
    m.add(
        solid(
            graphite(),
            [
                rod(0.030, 0.15, 0.012).at(-0.18, -0.075, 0.42),
                rod(0.013, 0.20, 0.002).at(0.14, -0.075, 0.42),
                rod(0.020, 0.025, 0.004).at(0.32, -0.075, 0.42),
                rod(0.008, 0.03, 0.0).at(0.34, -0.075, 0.42).cut(),
            ],
        )
        .both(),
    );
    // Air intakes beside the seat.
    m.add(
        solid(
            frame(0.07),
            [
                hull(&[
                    section(-0.52, 0.03, 0.055, 0.045, 0.5),
                    section(-0.12, 0.03, 0.070, 0.055, 0.4),
                    section(0.02, 0.03, 0.062, 0.050, 0.4),
                ])
                .at(0.0, 0.0, 0.150),
                block(0.05, 0.045, 0.032, 0.010).at(0.02, 0.03, 0.155).cut(),
            ],
        )
        .both(),
    );
    m.add(
        solid(
            armour(0.09),
            [plate(
                &[[-0.80, 0.0], [-0.36, 0.0], [-0.58, 0.29], [-0.76, 0.31]],
                0.012,
                0.008,
            )
            .rx(24.0)
            .at(0.0, 0.09, 0.115)],
        )
        .both(),
    );
    for z in [-0.082, 0.082] {
        engine(&mut m, -0.84, 0.025, z, 0.078, 0.20, COMBUSTION);
    }
    m
}

/// Glass over a seat with two bows across it.
fn canopy(m: &mut Model, x: f32, y: f32, half: (f32, f32, f32), lean: f32) {
    m.add(solid(
        glass(),
        [egg(half.0, half.1, half.2).at(x, y, 0.0).rz(lean)],
    ));
    m.add(
        solid(
            frame(0.2),
            [
                egg(half.0 + 0.006, half.1 + 0.006, half.2 + 0.006)
                    .at(x, y, 0.0)
                    .rz(lean),
                block(0.006, 0.2, 0.2, 0.0)
                    .at(x - half.0 * 0.3, y, 0.0)
                    .keep(),
            ],
        )
        .row(2, half.0 * 0.55, 0.0, 0.0),
    );
}

/// A pair of wings from their outline seen from above, with painted tips from
/// `tip` outwards.
fn wings(m: &mut Model, outline: &[[f32; 2]], droop: f32, at: V3, tip: f32) {
    let wing = |half: f32| {
        plate(outline, half, 0.012)
            .flat()
            .rx(droop)
            .at(at.x, at.y, at.z)
    };
    m.add(solid(armour(0.10), [wing(0.017)]).both());
    m.add(
        solid(
            amber(),
            [
                wing(0.0185),
                block(3.0, 3.0, 1.0, 0.0).at(0.0, 0.0, tip + 1.0).keep(),
            ],
        )
        .both(),
    );
}

/// Broad and armoured: wings that sweep forward, gun pods below, two tail booms.
pub fn heavy_fighter() -> Model {
    let mut m = Model::default();
    let body = [
        section(-0.72, 0.0, 0.150, 0.190, 0.45),
        section(-0.30, 0.02, 0.200, 0.225, 0.45),
        section(0.20, 0.02, 0.180, 0.180, 0.50),
        section(0.62, -0.02, 0.110, 0.120, 0.45),
        section(0.88, -0.05, 0.050, 0.065, 0.40),
    ];
    m.add(solid(
        armour(0.12),
        [
            faceted(&body),
            block(0.22, 0.03, 0.05, 0.006).at(-0.42, 0.225, 0.0).cut(),
        ],
    ));
    band(&mut m, &body, 0.42, 0.50);
    canopy(&mut m, 0.17, 0.185, (0.20, 0.085, 0.085), -8.0);
    let wing = [
        [-0.62, 0.12],
        [0.00, 0.12],
        [0.06, 0.44],
        [0.38, 0.84],
        [0.26, 0.90],
        [-0.26, 0.62],
        [-0.48, 0.42],
    ];
    wings(&mut m, &wing, 3.0, v3(0.0, 0.0, 0.0), 0.70);
    // Pods with two barrels each, under the wings.
    m.add(
        solid(
            graphite(),
            [
                faceted(&[
                    section(-0.36, 0.0, 0.060, 0.060, 0.4),
                    section(0.16, 0.0, 0.075, 0.070, 0.4),
                    section(0.26, 0.0, 0.050, 0.055, 0.4),
                ])
                .at(0.0, -0.105, 0.47),
                rod(0.017, 0.17, 0.002).at(0.40, -0.095, 0.440),
                rod(0.017, 0.17, 0.002).at(0.40, -0.095, 0.500),
                rod(0.025, 0.030, 0.004).at(0.56, -0.095, 0.440),
                rod(0.025, 0.030, 0.004).at(0.56, -0.095, 0.500),
            ],
        )
        .both(),
    );
    // Booms with fins that lean outwards.
    m.add(
        solid(
            armour(0.10),
            [
                hull(&[
                    section(-1.12, 0.0, 0.040, 0.036, 0.8),
                    section(-0.60, 0.0, 0.075, 0.062, 0.8),
                    section(-0.05, 0.0, 0.050, 0.045, 0.8),
                ])
                .at(0.0, 0.055, 0.365),
                plate(
                    &[[-1.10, 0.0], [-0.68, 0.0], [-0.98, 0.34], [-1.16, 0.36]],
                    0.014,
                    0.008,
                )
                .rx(20.0)
                .at(0.0, 0.08, 0.365),
            ],
        )
        .both(),
    );
    // Armour blocks on the shoulders.
    m.add(
        solid(
            frame(0.08),
            [faceted(&[
                section(-0.62, 0.0, 0.095, 0.070, 0.3),
                section(-0.05, 0.0, 0.100, 0.075, 0.3),
                section(0.16, 0.0, 0.050, 0.040, 0.3),
            ])
            .at(0.0, 0.01, 0.235)],
        )
        .both(),
    );
    for z in [-0.115, 0.115] {
        engine(&mut m, -0.90, 0.0, z, 0.110, 0.24, IMPULSE);
    }
    m
}

/// Long neck, broad shoulders: made to hunt fighters.
pub fn cruiser() -> Model {
    let mut m = Model::default();
    let neck = [
        section(-0.40, 0.0, 0.105, 0.120, 0.35),
        section(0.35, 0.0, 0.080, 0.085, 0.35),
        section(0.70, -0.01, 0.085, 0.120, 0.35),
        section(1.02, -0.03, 0.028, 0.045, 0.40),
    ];
    m.add(solid(armour(0.10), [faceted(&neck)]));
    band(&mut m, &neck, 0.28, 0.34);
    band(&mut m, &neck, 0.37, 0.40);
    // The shoulders with the drive, swept back like a hammer.
    m.add(solid(
        armour(0.11),
        [
            faceted(&[
                section(-1.00, 0.0, 0.110, 0.200, 0.3),
                section(-0.62, 0.02, 0.160, 0.250, 0.3),
                section(-0.22, 0.02, 0.110, 0.150, 0.3),
            ]),
            block(0.24, 0.03, 0.06, 0.006).at(-0.62, 0.185, 0.0).cut(),
        ],
    ));
    m.add(
        solid(
            armour(0.09),
            [plate(
                &[
                    [-1.02, 0.18],
                    [-0.30, 0.18],
                    [-0.52, 0.40],
                    [-0.72, 0.62],
                    [-1.10, 0.62],
                ],
                0.040,
                0.014,
            )
            .flat()
            .rx(6.0)],
        )
        .both(),
    );
    // Launchers for rockets at the wing ends.
    m.add(
        solid(
            frame(0.06),
            [
                faceted(&[
                    section(-1.08, -0.05, 0.070, 0.060, 0.3),
                    section(-0.56, -0.05, 0.070, 0.060, 0.3),
                    section(-0.48, -0.05, 0.055, 0.045, 0.3),
                ])
                .at(0.0, -0.01, 0.64),
                rod(0.017, 0.05, 0.0).at(-0.48, -0.035, 0.620).cut(),
                rod(0.017, 0.05, 0.0).at(-0.48, -0.035, 0.665).cut(),
                rod(0.017, 0.05, 0.0).at(-0.48, -0.080, 0.620).cut(),
                rod(0.017, 0.05, 0.0).at(-0.48, -0.080, 0.665).cut(),
            ],
        )
        .both(),
    );
    // Bridge and mast.
    m.add(solid(
        windows(0.05),
        [faceted(&[
            section(-0.78, 0.225, 0.050, 0.070, 0.2),
            section(-0.52, 0.225, 0.050, 0.070, 0.2),
            section(-0.40, 0.195, 0.022, 0.050, 0.2),
        ])],
    ));
    m.add(solid(
        steel(),
        [
            bar(v3(-0.70, 0.27, 0.0), v3(-0.76, 0.43, 0.0), 0.007),
            bar(v3(-0.75, 0.37, -0.05), v3(-0.75, 0.37, 0.05), 0.005),
        ],
    ));
    turret(&mut m, -0.24, 0.135, 0.0, 0.95);
    turret(&mut m, 0.08, 0.095, 0.0, 0.80);
    m.add(solid(
        windows(0.04),
        [faceted(&[
            section(-0.18, 0.0, 0.022, 0.1115, 0.0),
            section(0.24, 0.0, 0.020, 0.0935, 0.0),
        ])],
    ));
    beacon(&mut m, -0.76, 0.435, 0.0, RED);
    for z in [-0.125, 0.125] {
        engine(&mut m, -1.16, 0.0, z, 0.098, 0.20, IMPULSE);
    }
    m
}

/// The backbone of a fleet: a long armoured blade with towers and turrets.
pub fn battleship() -> Model {
    let mut m = Model::default();
    // Lower hull, a chisel that ends in a ram.
    let blade = [
        section(-1.10, -0.02, 0.150, 0.23, 0.25),
        section(-0.72, 0.00, 0.190, 0.29, 0.25),
        section(0.05, 0.00, 0.165, 0.25, 0.25),
        section(0.75, -0.03, 0.105, 0.145, 0.25),
        section(1.22, -0.07, 0.030, 0.035, 0.30),
    ];
    m.add(solid(
        armour(0.10),
        [
            faceted(&blade),
            // A long notch in each side, where the crew lives.
            block(0.74, 0.030, 0.10, 0.006)
                .at(-0.18, 0.015, 0.315)
                .cut(),
            block(0.74, 0.030, 0.10, 0.006)
                .at(-0.18, 0.015, -0.315)
                .cut(),
        ],
    ));
    m.add(solid(
        windows(0.055),
        [faceted(&[
            section(-0.95, 0.015, 0.034, 0.245, 0.0),
            section(0.05, 0.015, 0.034, 0.228, 0.0),
            section(0.55, 0.0, 0.030, 0.150, 0.0),
        ])],
    ));
    // Keel.
    m.add(solid(
        frame(0.09),
        [plate(
            &[
                [-0.98, -0.14],
                [0.50, -0.10],
                [0.18, -0.25],
                [-0.40, -0.33],
                [-0.90, -0.27],
            ],
            0.055,
            0.012,
        )],
    ));
    // Deck and stepped tower.
    m.add(solid(
        frame(0.08),
        [faceted(&[
            section(-1.02, 0.190, 0.035, 0.155, 0.2),
            section(-0.10, 0.180, 0.032, 0.150, 0.2),
            section(0.62, 0.095, 0.024, 0.070, 0.2),
        ])],
    ));
    m.add(solid(
        armour(0.07),
        [
            faceted(&[
                section(-0.94, 0.27, 0.070, 0.105, 0.2),
                section(-0.52, 0.27, 0.070, 0.105, 0.2),
                section(-0.36, 0.235, 0.030, 0.080, 0.2),
            ]),
            faceted(&[
                section(-0.88, 0.375, 0.050, 0.070, 0.2),
                section(-0.64, 0.375, 0.050, 0.070, 0.2),
                section(-0.55, 0.355, 0.028, 0.055, 0.2),
            ]),
        ],
    ));
    m.add(solid(
        windows(0.045),
        [
            block(0.13, 0.020, 0.090, 0.004).at(-0.72, 0.445, 0.0),
            block(0.035, 0.012, 0.150, 0.003).at(-0.66, 0.450, 0.0),
        ],
    ));
    m.add(solid(
        steel(),
        [
            bar(v3(-0.80, 0.45, 0.0), v3(-0.84, 0.64, 0.0), 0.007),
            bar(v3(-0.76, 0.45, 0.03), v3(-0.77, 0.56, 0.03), 0.005),
            bar(v3(-0.86, 0.565, -0.06), v3(-0.80, 0.565, 0.06), 0.005),
        ],
    ));
    band(&mut m, &blade, 0.578, 0.622);
    band(&mut m, &blade, 0.678, 0.722);
    // Three turrets with two barrels each, on the deck.
    for (x, y, size) in [(-0.17, 0.215, 1.0), (0.13, 0.180, 0.9), (0.40, 0.145, 0.75)] {
        turret(&mut m, x, y, 0.0, size);
    }
    // Side guns.
    m.add(
        solid(
            graphite(),
            [
                egg(0.042, 0.036, 0.034).at(-0.62, -0.085, 0.275),
                rod(0.010, 0.075, 0.002).at(-0.52, -0.085, 0.295),
            ],
        )
        .both()
        .row(4, 0.21, 0.004, -0.008),
    );
    // Shields of the engines and their fire.
    m.add(
        solid(
            armour(0.08),
            [faceted(&[
                section(-1.22, 0.0, 0.115, 0.085, 0.4),
                section(-0.85, 0.0, 0.130, 0.095, 0.4),
                section(-0.55, 0.0, 0.060, 0.040, 0.4),
            ])
            .at(0.0, -0.02, 0.270)],
        )
        .both(),
    );
    for z in [-0.270, 0.270] {
        engine(&mut m, -1.32, -0.02, z, 0.085, 0.16, HYPERSPACE);
    }
    for y in [-0.085, 0.085] {
        engine(&mut m, -1.22, y - 0.01, 0.0, 0.072, 0.16, HYPERSPACE);
    }
    m
}

/// Quick and heavy: a split bow like a tuning fork about one long gun.
pub fn battlecruiser() -> Model {
    let mut m = Model::default();
    let prong = [
        section(-0.55, 0.0, 0.120, 0.100, 0.3),
        section(0.10, 0.0, 0.110, 0.090, 0.3),
        section(0.75, -0.01, 0.070, 0.060, 0.3),
        section(1.15, -0.03, 0.020, 0.018, 0.4),
    ];
    m.add(solid(armour(0.10), [faceted(&prong).at(0.0, 0.0, 0.215)]).both());
    let wide = prong.map(|s| {
        section(
            s.x,
            s.y,
            s.half_height + 0.0035,
            s.half_width + 0.0035,
            s.round,
        )
    });
    for x in [0.50, 0.58] {
        m.add(
            solid(
                amber(),
                [
                    faceted(&wide).at(0.0, 0.0, 0.215),
                    block(0.020, 1.0, 1.0, 0.0).at(x, 0.0, 0.215).keep(),
                ],
            )
            .both(),
        );
    }
    // The gun between them, with its coils.
    m.add(solid(
        graphite(),
        [rod(0.050, 0.62, 0.008).at(0.30, 0.0, 0.0)],
    ));
    m.add(solid(copper(), [torus(0.062, 0.016).at(-0.10, 0.0, 0.0)]).row(8, 0.115, 0.0, 0.0));
    m.add(solid(
        light(1.6, 0.8, 2.6),
        [rod(0.030, 0.012, 0.0).at(0.915, 0.0, 0.0)],
    ));
    m.add(solid(
        armour(0.11),
        [
            faceted(&[
                section(-1.05, 0.0, 0.150, 0.270, 0.3),
                section(-0.65, 0.02, 0.190, 0.310, 0.3),
                section(-0.20, 0.01, 0.125, 0.200, 0.3),
            ]),
            block(0.20, 0.03, 0.05, 0.006).at(-0.70, 0.215, 0.12).cut(),
            block(0.20, 0.03, 0.05, 0.006).at(-0.70, 0.215, -0.12).cut(),
        ],
    ));
    // Swept fins above and below.
    for (y, turn) in [(0.12, 32.0), (-0.10, 148.0)] {
        m.add(
            solid(
                armour(0.09),
                [plate(
                    &[[-1.12, 0.0], [-0.50, 0.0], [-0.84, 0.30], [-1.18, 0.36]],
                    0.018,
                    0.010,
                )
                .rx(turn)
                .at(0.0, y, 0.22)],
            )
            .both(),
        );
    }
    m.add(solid(
        windows(0.05),
        [
            faceted(&[
                section(-0.86, 0.25, 0.060, 0.080, 0.2),
                section(-0.58, 0.25, 0.060, 0.080, 0.2),
                section(-0.42, 0.21, 0.020, 0.055, 0.2),
            ]),
            block(0.040, 0.014, 0.135, 0.003).at(-0.72, 0.325, 0.0),
        ],
    ));
    turret(&mut m, -0.28, 0.150, 0.0, 0.9);
    for z in [-0.215, 0.215] {
        turret(&mut m, 0.05, 0.110, z, 0.7);
    }
    for z in [-0.20, 0.0, 0.20] {
        engine(&mut m, -1.22, 0.0, z, 0.090, 0.20, HYPERSPACE);
    }
    m
}

/// A flying wing with a fat belly full of bombs.
pub fn bomber() -> Model {
    let mut m = Model::default();
    let wing = [
        [-0.55, 0.0],
        [0.62, 0.0],
        [0.40, 0.22],
        [-0.26, 0.98],
        [-0.55, 1.02],
        [-0.42, 0.55],
        [-0.62, 0.30],
    ];
    m.add(
        solid(
            armour(0.13),
            [plate(&wing, 0.055, 0.040).flat().rx(4.0).at(0.0, 0.02, 0.0)],
        )
        .both(),
    );
    m.add(
        solid(
            amber(),
            [
                plate(&wing, 0.057, 0.040).flat().rx(4.0).at(0.0, 0.02, 0.0),
                block(3.0, 3.0, 1.0, 0.0).at(0.0, 0.0, 1.82).keep(),
            ],
        )
        .both(),
    );
    // Belly with open doors.
    m.add(solid(
        armour(0.11),
        [
            hull(&[
                section(-0.62, 0.0, 0.130, 0.200, 0.6),
                section(-0.10, -0.03, 0.210, 0.260, 0.6),
                section(0.42, -0.01, 0.150, 0.180, 0.65),
                section(0.80, -0.02, 0.030, 0.050, 0.9),
            ]),
            block(0.30, 0.12, 0.12, 0.010).at(-0.10, -0.24, 0.0).cut(),
        ],
    ));
    m.add(
        solid(
            frame(0.08),
            [block(0.30, 0.065, 0.007, 0.003)
                .rx(-22.0)
                .at(-0.10, -0.285, 0.150)],
        )
        .both(),
    );
    // The load.
    m.add(
        solid(
            graphite().tinted(0.10, 0.12, 0.09),
            [capsule(0.045, 0.075).at(-0.30, -0.235, 0.060)],
        )
        .both()
        .row(3, 0.21, 0.0, 0.0),
    );
    m.add(
        solid(hazard(), [rod(0.0465, 0.014, 0.0).at(-0.26, -0.235, 0.060)])
            .both()
            .row(3, 0.21, 0.0, 0.0),
    );
    canopy(&mut m, 0.42, 0.115, (0.17, 0.075, 0.100), -12.0);
    m.add(solid(
        frame(0.07),
        [
            block(0.30, 0.030, 0.075, 0.012).at(-0.18, 0.185, 0.0),
            block(0.10, 0.020, 0.050, 0.004).at(0.09, 0.190, 0.0).cut(),
        ],
    ));
    m.add(
        solid(
            armour(0.08),
            [plate(
                &[[-0.70, 0.0], [-0.34, 0.0], [-0.60, 0.20], [-0.76, 0.21]],
                0.012,
                0.008,
            )
            .rx(14.0)
            .at(0.0, 0.08, 0.36)],
        )
        .both(),
    );
    for z in [-0.36, -0.13, 0.13, 0.36] {
        engine(&mut m, -0.74, 0.02, z, 0.075, 0.20, IMPULSE);
    }
    m
}

/// A fortress in flight: a thick wedge with a gun as long as itself on top.
pub fn destroyer() -> Model {
    let mut m = Model::default();
    let wedge = [
        section(-1.05, -0.03, 0.230, 0.420, 0.15),
        section(-0.55, -0.02, 0.240, 0.430, 0.15),
        section(0.35, -0.05, 0.165, 0.270, 0.15),
        section(1.10, -0.10, 0.055, 0.080, 0.20),
    ];
    m.add(solid(
        armour(0.13),
        [
            faceted(&wedge),
            // Steps in the flanks.
            block(1.0, 0.045, 0.10, 0.004)
                .at(-0.15, -0.035, 0.455)
                .cut(),
            block(1.0, 0.045, 0.10, 0.004)
                .at(-0.15, -0.035, -0.455)
                .cut(),
        ],
    ));
    band(&mut m, &wedge, 0.60, 0.66);
    m.add(solid(
        windows(0.055),
        [faceted(&[
            section(-1.00, -0.035, 0.050, 0.375, 0.0),
            section(-0.45, -0.035, 0.050, 0.370, 0.0),
            section(0.30, -0.050, 0.045, 0.255, 0.0),
        ])],
    ));
    m.add(solid(
        frame(0.09),
        [
            faceted(&[
                section(-1.00, 0.215, 0.045, 0.340, 0.15),
                section(-0.45, 0.215, 0.045, 0.330, 0.15),
                section(0.20, 0.150, 0.030, 0.210, 0.15),
            ]),
            faceted(&[
                section(-0.98, 0.31, 0.085, 0.200, 0.15),
                section(-0.62, 0.31, 0.085, 0.200, 0.15),
                section(-0.48, 0.27, 0.040, 0.170, 0.15),
            ]),
        ],
    ));
    // The great gun, with a breech one sees from afar.
    m.add(solid(
        armour(0.08),
        [
            faceted(&[
                section(-0.55, 0.345, 0.085, 0.105, 0.3),
                section(-0.12, 0.345, 0.085, 0.105, 0.3),
                section(0.02, 0.335, 0.060, 0.070, 0.3),
            ]),
            rod(0.140, 0.040, 0.008).up().at(-0.30, 0.240, 0.0),
        ],
    ));
    for z in [-0.038, 0.038] {
        m.add(solid(
            steel().rough(0.35),
            [
                rod(0.026, 0.52, 0.004).at(0.52, 0.335, z),
                rod(0.034, 0.16, 0.006).at(0.16, 0.335, z),
                rod(0.035, 0.045, 0.006).at(1.02, 0.335, z),
                rod(0.016, 0.06, 0.0).at(1.06, 0.335, z).cut(),
            ],
        ));
    }
    // Bridge on two arms.
    m.add(solid(
        windows(0.05),
        [
            block(0.060, 0.060, 0.115, 0.006).at(-0.84, 0.450, 0.0),
            block(0.045, 0.022, 0.235, 0.004).at(-0.82, 0.495, 0.0),
        ],
    ));
    m.add(
        solid(
            steel(),
            [bar(v3(-0.86, 0.51, 0.13), v3(-0.90, 0.66, 0.13), 0.007)],
        )
        .both(),
    );
    beacon(&mut m, -0.90, 0.665, 0.13, RED);
    for z in [-0.275, 0.275] {
        turret(&mut m, -0.52, 0.262, z, 1.05);
        turret(&mut m, -0.14, 0.215, z * 0.80, 0.95);
    }
    for (y, z) in [
        (-0.10, -0.28),
        (-0.10, 0.0),
        (-0.10, 0.28),
        (0.085, -0.15),
        (0.085, 0.15),
    ] {
        engine(&mut m, -1.22, y - 0.01, z, 0.092, 0.20, HYPERSPACE);
    }
    m
}

/// A fortress about a captive star: twelve armoured claws hold it, a crown of
/// towers stands above and a lance looks out in front.
pub fn deathstar() -> Model {
    let mut m = Model::default();
    let fire = v3(1.0, 0.40, 0.09);
    m.add(solid(
        light(3.4, 1.05, 0.20).pattern(Pattern::Core),
        [ball(0.40)],
    ));
    // Two armoured crowns, above and below, with the star between them.
    for side in [-1.0, 1.0] {
        let turn = if side > 0.0 { 90.0 } else { -90.0 };
        let shape = |from: f32, high: f32, r: f32, top: f32| {
            faceted(&[
                section(from, 0.0, r, r, 0.75),
                section(from + high * 0.45, 0.0, r * 0.96, r * 0.96, 0.75),
                section(from + high, 0.0, top, top, 0.75),
            ])
            .rz(turn)
        };
        m.add(solid(
            armour(0.13),
            [shape(0.44, 0.24, 0.66, 0.44), ball(0.50).cut()],
        ));
        m.add(solid(windows(0.05), [shape(0.66, 0.13, 0.36, 0.33)]));
        m.add(solid(armour(0.09), [shape(0.78, 0.09, 0.40, 0.24)]));
        m.add(solid(
            amber(),
            [pipe(0.655, 0.03, 0.012, 0.002)
                .up()
                .at(0.0, side * 0.50, 0.0)],
        ));
        // A town of towers on each crown.
        for (index, (x, z, tall)) in [
            (0.0, 0.0, 0.30),
            (0.13, 0.05, 0.17),
            (-0.10, 0.10, 0.21),
            (-0.06, -0.13, 0.14),
            (0.09, -0.11, 0.11),
        ]
        .into_iter()
        .enumerate()
        {
            let wide = 0.050 - 0.005 * index as f32;
            m.add(solid(
                windows(0.045),
                [block(wide, tall * 0.5, wide, 0.004).at(x, side * (0.86 + tall * 0.5), z)],
            ));
            m.add(solid(
                frame(0.05),
                [block(wide + 0.006, 0.010, wide + 0.006, 0.002).at(x, side * (0.86 + tall), z)],
            ));
        }
        m.add(solid(
            steel(),
            [bar(
                v3(0.0, side * 1.15, 0.0),
                v3(0.0, side * 1.36, 0.0),
                0.009,
            )],
        ));
        beacon(&mut m, 0.0, side * 1.37, 0.0, RED);
    }
    // Claws from crown to crown; they stand open like the staves of a barrel.
    let claw = |half: f32| {
        plate(
            &[
                [0.56, -0.56],
                [0.80, -0.50],
                [1.02, -0.20],
                [1.02, 0.20],
                [0.80, 0.50],
                [0.56, 0.56],
                [0.58, 0.44],
                [0.78, 0.16],
                [0.78, -0.16],
                [0.58, -0.44],
            ],
            half,
            0.012,
        )
    };
    m.add(solid(armour(0.12), [claw(0.075)]).around_from(12, 1, 15.0));
    m.add(
        solid(
            frame(0.07),
            [
                block(0.030, 0.13, 0.050, 0.008).at(1.03, 0.0, 0.0),
                rod(0.022, 0.05, 0.003).at(1.09, 0.06, 0.0),
                rod(0.022, 0.05, 0.003).at(1.09, -0.06, 0.0),
            ],
        )
        .around_from(12, 1, 15.0),
    );
    m.add(
        solid(
            light(fire.x * 3.0, fire.y * 3.0, fire.z * 3.0),
            [block(0.004, 0.10, 0.010, 0.0).at(0.776, 0.0, 0.0)],
        )
        .around_from(12, 1, 15.0),
    );
    // The lance: rails about a tube through the gap between two claws.
    m.add(solid(
        graphite(),
        [
            rod(0.085, 0.42, 0.010).at(1.04, 0.0, 0.0),
            rod(0.055, 0.20, 0.0).at(1.40, 0.0, 0.0).cut(),
        ],
    ));
    m.add(solid(copper(), [torus(0.095, 0.022).at(0.86, 0.0, 0.0)]).row(5, 0.13, 0.0, 0.0));
    m.add(
        solid(
            armour(0.07),
            [block(0.38, 0.022, 0.034, 0.006).at(1.16, 0.135, 0.0)],
        )
        .around_from(4, 0, 45.0),
    );
    m.add(solid(
        light(fire.x * 5.0, fire.y * 5.0, fire.z * 5.0),
        [ball(0.052).at(1.38, 0.0, 0.0)],
    ));
    m.lamp(v3(1.52, 0.0, 0.0), 0.02, fire * 0.05).always();
    m
}

/// Cab, two rows of boxes, and engines at the back.
pub fn small_cargo() -> Model {
    let mut m = Model::default();
    m.add(solid(
        armour(0.11),
        [
            hull(&[
                section(0.36, 0.03, 0.190, 0.190, 0.45),
                section(0.62, 0.02, 0.175, 0.175, 0.50),
                section(0.90, -0.05, 0.060, 0.090, 0.70),
            ]),
            block(0.03, 0.07, 0.2, 0.0)
                .rz(-40.0)
                .at(0.80, 0.155, 0.0)
                .cut(),
        ],
    ));
    m.add(solid(
        glass(),
        [egg(0.17, 0.095, 0.130).at(0.70, 0.095, 0.0).rz(-18.0)],
    ));
    // The spine that carries everything.
    m.add(solid(
        frame(0.09),
        [
            block(0.62, 0.045, 0.075, 0.010).at(-0.14, 0.185, 0.0),
            block(0.62, 0.030, 0.090, 0.008).at(-0.14, -0.150, 0.0),
        ],
    ));
    for z in [-0.125, 0.125] {
        boxes(
            &mut m,
            v3(-0.46, 0.015, z),
            v3(0.130, 0.125, 0.110),
            3,
            0.285,
        );
    }
    m.add(solid(
        amber(),
        [
            pipe(1.0, 0.8, 0.020, 0.0).at(0.345, 0.03, 0.0),
            block(0.022, 0.195, 0.200, 0.010)
                .at(0.345, 0.03, 0.0)
                .keep(),
        ],
    ));
    m.add(solid(
        armour(0.09),
        [faceted(&[
            section(-0.92, 0.02, 0.150, 0.220, 0.35),
            section(-0.66, 0.02, 0.195, 0.245, 0.35),
            section(-0.62, 0.02, 0.180, 0.225, 0.35),
        ])],
    ));
    m.add(
        solid(
            armour(0.08),
            [plate(
                &[[-0.98, 0.0], [-0.64, 0.0], [-0.80, 0.24], [-0.98, 0.26]],
                0.014,
                0.008,
            )
            .rx(58.0)
            .at(0.0, 0.05, 0.22)],
        )
        .both(),
    );
    for z in [-0.115, 0.115] {
        engine(&mut m, -1.06, 0.02, z, 0.092, 0.20, COMBUSTION);
    }
    m
}

/// A freight train of space: a long frame with boxes above, below and beside.
pub fn large_cargo() -> Model {
    let mut m = Model::default();
    m.add(solid(
        armour(0.09),
        [
            faceted(&[
                section(0.78, 0.06, 0.230, 0.250, 0.25),
                section(1.00, 0.04, 0.210, 0.230, 0.25),
                section(1.20, -0.02, 0.100, 0.150, 0.30),
            ]),
            block(0.10, 0.030, 0.26, 0.004).at(1.13, 0.125, 0.0).cut(),
        ],
    ));
    m.add(solid(
        windows(0.045),
        [
            block(0.10, 0.032, 0.150, 0.004).at(1.02, 0.130, 0.0),
            block(0.090, 0.050, 0.120, 0.006).at(0.90, 0.330, 0.0),
        ],
    ));
    m.add(solid(
        steel(),
        [bar(v3(0.88, 0.37, 0.05), v3(0.86, 0.52, 0.05), 0.007)],
    ));
    beacon(&mut m, 0.86, 0.525, 0.05, RED);
    m.add(solid(
        frame(0.10),
        [
            block(0.95, 0.040, 0.050, 0.006).at(-0.10, 0.0, 0.0),
            block(0.95, 0.018, 0.330, 0.004).at(-0.10, 0.0, 0.0),
        ],
    ));
    for y in [-0.135, 0.145] {
        for z in [-0.180, 0.180] {
            boxes(&mut m, v3(-0.68, y, z), v3(0.125, 0.115, 0.145), 5, 0.275);
        }
    }
    // Frames that hold the boxes.
    m.add(
        solid(
            amber(),
            [
                block(0.012, 0.285, 0.350, 0.006).at(-0.542, 0.005, 0.0),
                block(0.05, 0.262, 0.327, 0.0).at(-0.542, 0.005, 0.0).cut(),
            ],
        )
        .row(4, 0.275, 0.0, 0.0),
    );
    m.add(solid(
        armour(0.10),
        [faceted(&[
            section(-1.16, 0.0, 0.200, 0.310, 0.3),
            section(-0.92, 0.0, 0.265, 0.350, 0.3),
            section(-0.84, 0.0, 0.250, 0.335, 0.3),
        ])],
    ));
    for (y, z) in [(-0.09, -0.17), (-0.09, 0.17), (0.09, -0.17), (0.09, 0.17)] {
        engine(&mut m, -1.32, y, z, 0.088, 0.22, COMBUSTION);
    }
    m
}

/// A wide open mouth with arms that gather wreckage.
pub fn recycler() -> Model {
    let mut m = Model::default();
    // The scoop: a funnel of ribs that opens to the front.
    m.add(solid(
        armour(0.11),
        [
            faceted(&[
                section(-0.10, 0.0, 0.210, 0.260, 0.35),
                section(0.45, 0.0, 0.330, 0.440, 0.25),
                section(0.86, 0.0, 0.390, 0.520, 0.20),
            ]),
            faceted(&[
                section(-0.02, 0.0, 0.150, 0.200, 0.35),
                section(0.45, 0.0, 0.295, 0.405, 0.25),
                section(0.90, 0.0, 0.362, 0.492, 0.20),
            ])
            .cut(),
            // Open at the top, so that one sees the grinder.
            block(0.24, 0.3, 0.26, 0.03).at(0.62, 0.42, 0.0).cut(),
        ],
    ));
    m.add(solid(
        hazard(),
        [
            faceted(&[
                section(0.82, 0.0, 0.392, 0.522, 0.20),
                section(0.90, 0.0, 0.396, 0.526, 0.20),
            ]),
            faceted(&[
                section(0.70, 0.0, 0.350, 0.480, 0.20),
                section(0.98, 0.0, 0.366, 0.496, 0.20),
            ])
            .cut(),
        ],
    ));
    // Rollers with teeth, and the glow of the furnace behind them.
    for y in [-0.10, 0.10] {
        m.add(solid(
            steel().tinted(0.42, 0.40, 0.38),
            [rod(0.075, 0.33, 0.006).ry(90.0).at(0.36, y, 0.0)],
        ));
        m.add(
            solid(steel(), [torus(0.080, 0.016).ry(90.0).at(0.36, y, -0.28)])
                .row(8, 0.0, 0.0, 0.08),
        );
    }
    m.add(solid(
        light(3.2, 0.95, 0.16).pattern(Pattern::Core),
        [block(0.02, 0.14, 0.19, 0.0).at(0.08, 0.0, 0.0)],
    ));
    m.lamp(v3(0.20, 0.0, 0.0), 0.05, v3(1.0, 0.38, 0.09) * 0.16)
        .always();
    // Wreckage on its way into the mouth.
    for (index, (x, y, z)) in [
        (1.08, -0.10, 0.10),
        (1.24, 0.06, -0.12),
        (0.92, 0.10, -0.05),
    ]
    .into_iter()
    .enumerate()
    {
        let turn = index as f32 * 47.0 + 20.0;
        m.add(solid(
            armour(0.05).tinted(0.36, 0.38, 0.41),
            [plate(
                &[
                    [-0.10, -0.05],
                    [0.03, -0.07],
                    [0.09, 0.01],
                    [0.02, 0.07],
                    [-0.07, 0.04],
                ],
                0.016,
                0.004,
            )
            .ry(turn)
            .rx(turn * 1.7)
            .at(x, y, z)],
        ));
    }
    // Body and tanks for what is won.
    m.add(solid(
        frame(0.10),
        [faceted(&[
            section(-0.90, 0.0, 0.180, 0.250, 0.3),
            section(-0.10, 0.0, 0.215, 0.265, 0.3),
        ])],
    ));
    for (z, colour) in [(-0.30, (0.42, 0.43, 0.45)), (0.30, (0.42, 0.43, 0.45))] {
        m.add(
            solid(
                armour(0.08).tinted(colour.0, colour.1, colour.2),
                [capsule(0.125, 0.085).at(-0.68, 0.045, z)],
            )
            .row(2, 0.40, 0.0, 0.0),
        );
        m.add(solid(amber(), [torus(0.124, 0.010).at(-0.68, 0.045, z)]).row(2, 0.40, 0.0, 0.0));
    }
    m.add(solid(
        windows(0.05),
        [faceted(&[
            section(-0.52, 0.275, 0.065, 0.105, 0.25),
            section(-0.26, 0.275, 0.065, 0.105, 0.25),
            section(-0.16, 0.245, 0.030, 0.085, 0.25),
        ])],
    ));
    // Two arms with claws.
    m.add(
        solid(
            amber(),
            [
                ball(0.060).at(0.30, 0.24, 0.47),
                bar(v3(0.30, 0.24, 0.47), v3(0.72, 0.50, 0.55), 0.028),
                ball(0.044).at(0.72, 0.50, 0.55),
                bar(v3(0.72, 0.50, 0.55), v3(1.10, 0.26, 0.42), 0.021),
            ],
        )
        .both(),
    );
    m.add(
        solid(
            steel(),
            [
                ball(0.036).at(1.10, 0.26, 0.42),
                bar(v3(1.10, 0.26, 0.42), v3(1.19, 0.22, 0.47), 0.012),
                bar(v3(1.19, 0.22, 0.47), v3(1.23, 0.14, 0.44), 0.010),
                bar(v3(1.10, 0.26, 0.42), v3(1.19, 0.24, 0.34), 0.012),
                bar(v3(1.19, 0.24, 0.34), v3(1.23, 0.15, 0.36), 0.010),
            ],
        )
        .both(),
    );
    for z in [-0.125, 0.125] {
        engine(&mut m, -1.06, 0.0, z, 0.105, 0.22, COMBUSTION);
    }
    m
}

/// A dish, an eye and long feelers on a tiny body.
pub fn espionage_probe() -> Model {
    let mut m = Model::default();
    m.add(solid(
        armour(0.17).tinted(0.30, 0.33, 0.38),
        [
            hull(&[
                section(-0.42, 0.0, 0.140, 0.140, 1.0),
                section(-0.10, 0.0, 0.230, 0.230, 1.0),
                section(0.28, 0.0, 0.215, 0.215, 1.0),
                section(0.44, 0.0, 0.150, 0.150, 1.0),
            ]),
            rod(0.115, 0.08, 0.0).at(0.44, 0.0, 0.0).cut(),
        ],
    ));
    // The eye.
    m.add(solid(steel(), [torus(0.128, 0.020).at(0.44, 0.0, 0.0)]));
    m.add(solid(
        glass(),
        [egg(0.075, 0.112, 0.112).at(0.385, 0.0, 0.0)],
    ));
    m.add(solid(
        light(0.35, 2.6, 3.2),
        [ball(0.028).at(0.448, 0.0, 0.0)],
    ));
    m.add(solid(gold(), [torus(0.226, 0.014).at(0.08, 0.0, 0.0)]).row(2, 0.09, 0.0, 0.0));
    // Panels at both sides.
    m.add(
        solid(
            cells(),
            [block(0.150, 0.006, 0.260, 0.003).at(-0.08, 0.0, 0.62)],
        )
        .both(),
    );
    m.add(
        solid(
            steel(),
            [
                bar(v3(-0.08, 0.0, 0.18), v3(-0.08, 0.0, 0.89), 0.012),
                bar(v3(-0.235, 0.0, 0.36), v3(0.075, 0.0, 0.36), 0.008),
                bar(v3(-0.235, 0.0, 0.88), v3(0.075, 0.0, 0.88), 0.008),
            ],
        )
        .both(),
    );
    // The dish on top, tipped forward.
    m.add(solid(
        steel().tinted(0.72, 0.74, 0.77).rough(0.35),
        [
            ball(0.30).at(0.05, 0.62, 0.0),
            ball(0.288).at(0.075, 0.645, 0.0).cut(),
            block(0.6, 0.6, 0.6, 0.0)
                .rz(-42.0)
                .at(0.45, 1.00, 0.0)
                .cut(),
        ],
    ));
    m.add(solid(
        graphite(),
        [
            bar(v3(-0.06, 0.20, 0.0), v3(-0.06, 0.42, 0.0), 0.018),
            bar(v3(-0.06, 0.48, 0.0), v3(0.21, 0.78, 0.0), 0.009),
            ball(0.024).at(0.215, 0.785, 0.0),
        ],
    ));
    // Feelers.
    m.add(solid(
        steel(),
        [
            bar(v3(0.20, -0.18, 0.08), v3(0.82, -0.42, 0.20), 0.007),
            bar(v3(0.20, -0.18, -0.08), v3(0.82, -0.42, -0.20), 0.007),
            bar(v3(-0.25, -0.16, 0.0), v3(-0.62, -0.46, 0.0), 0.007),
            ball(0.018).at(0.82, -0.42, 0.20),
            ball(0.018).at(0.82, -0.42, -0.20),
        ],
    ));
    beacon(&mut m, -0.62, -0.46, 0.0, RED);
    engine(&mut m, -0.60, 0.0, 0.0, 0.100, 0.20, COMBUSTION);
    m
}

/// A travelling town: a turning ring for people and a garden under glass.
pub fn colony_ship() -> Model {
    let mut m = Model::default();
    m.add(solid(
        armour(0.10),
        [hull(&[
            section(-0.90, 0.0, 0.130, 0.130, 1.0),
            section(-0.40, 0.0, 0.150, 0.150, 1.0),
            section(0.42, 0.0, 0.130, 0.130, 1.0),
            section(0.55, 0.0, 0.180, 0.180, 1.0),
        ])],
    ));
    // Ring with windows and spokes.
    m.add(solid(
        windows(0.07).tinted(0.50, 0.54, 0.59),
        [pipe(0.56, 0.115, 0.095, 0.030).at(-0.05, 0.0, 0.0)],
    ));
    m.add(solid(
        amber(),
        [
            pipe(0.566, 0.020, 0.016, 0.004).at(-0.125, 0.0, 0.0),
            pipe(0.566, 0.020, 0.016, 0.004).at(0.025, 0.0, 0.0),
        ],
    ));
    m.add(
        solid(
            frame(0.08),
            [
                bar(v3(-0.05, 0.10, 0.0), v3(-0.05, 0.46, 0.0), 0.034),
                block(0.055, 0.03, 0.055, 0.010).at(-0.05, 0.45, 0.0),
            ],
        )
        .around_from(6, 0, 0.0),
    );
    // Garden in the bow.
    m.add(solid(
        steel(),
        [pipe(0.262, 0.050, 0.030, 0.010).at(0.585, 0.0, 0.0)],
    ));
    m.add(solid(
        glass().tinted(0.03, 0.20, 0.10),
        [egg(0.330, 0.245, 0.245).at(0.600, 0.0, 0.0)],
    ));
    m.add(
        solid(
            steel(),
            [
                egg(0.336, 0.251, 0.251).at(0.600, 0.0, 0.0),
                block(1.0, 1.0, 0.008, 0.0).at(0.6, 0.0, 0.0).keep(),
                block(1.0, 1.0, 1.0, 0.0).at(1.6, 0.0, 0.0).keep(),
            ],
        )
        .around(6, 0),
    );
    m.add(solid(
        light(0.30, 1.0, 0.40),
        [torus(0.225, 0.007).at(0.700, 0.0, 0.0)],
    ));
    // Tanks about the stern.
    m.add(
        solid(
            armour(0.09).tinted(0.66, 0.68, 0.70),
            [capsule(0.088, 0.15).at(-0.62, 0.225, 0.0)],
        )
        .around_from(6, 0, 30.0),
    );
    m.add(solid(gold(), [torus(0.088, 0.008).at(-0.62, 0.225, 0.0)]).around_from(6, 0, 30.0));
    // A lander that waits below.
    m.add(solid(
        armour(0.07),
        [faceted(&[
            section(0.12, -0.225, 0.050, 0.075, 0.3),
            section(0.34, -0.225, 0.055, 0.080, 0.3),
            section(0.46, -0.240, 0.020, 0.040, 0.3),
        ])],
    ));
    m.add(solid(
        frame(0.10),
        [cone(0.215, 0.140, 0.055, 0.010).at(-0.92, 0.0, 0.0)],
    ));
    for turn in 0..3 {
        let (s, c) = crate::math::sin_cos(turn as f32 * std::f32::consts::TAU / 3.0 + 0.5);
        engine(&mut m, -1.14, 0.110 * c, 0.110 * s, 0.085, 0.20, IMPULSE);
    }
    m
}

/// Two great wings of cells on a mast that turns to the sun.
pub fn solar_satellite() -> Model {
    let mut m = Model::default();
    m.add(solid(
        gold().rough(0.42),
        [block(0.120, 0.150, 0.120, 0.020)],
    ));
    m.add(solid(
        armour(0.08),
        [
            block(0.128, 0.030, 0.128, 0.008).at(0.0, 0.150, 0.0),
            block(0.128, 0.030, 0.128, 0.008).at(0.0, -0.150, 0.0),
        ],
    ));
    for side in [-1.0, 1.0] {
        for place in [0.42, 0.87] {
            m.add(solid(
                cells(),
                [block(0.210, 0.250, 0.007, 0.003).at(side * place, 0.0, 0.0)],
            ));
            m.add(solid(
                steel(),
                [
                    block(0.222, 0.262, 0.012, 0.004).at(side * place, 0.0, 0.0),
                    block(0.208, 0.248, 0.05, 0.0)
                        .at(side * place, 0.0, 0.0)
                        .cut(),
                ],
            ));
        }
        m.add(solid(
            steel(),
            [bar(
                v3(side * 0.12, 0.0, -0.014),
                v3(side * 1.08, 0.0, -0.014),
                0.013,
            )],
        ));
    }
    // Dish that sends the power down.
    m.add(solid(
        steel().tinted(0.74, 0.76, 0.79).rough(0.33),
        [
            dome(0.185).at(0.0, -0.40, 0.0),
            ball(0.173).at(0.0, -0.412, 0.0).cut(),
        ],
    ));
    m.add(solid(
        graphite(),
        [
            bar(v3(0.0, -0.17, 0.0), v3(0.0, -0.30, 0.0), 0.024),
            bar(v3(0.0, -0.24, 0.0), v3(0.0, -0.46, 0.0), 0.010),
        ],
    ));
    m.add(solid(
        light(0.9, 2.4, 3.4),
        [ball(0.026).at(0.0, -0.47, 0.0)],
    ));
    m.add(solid(
        steel(),
        [bar(v3(0.06, 0.17, 0.0), v3(0.06, 0.40, 0.0), 0.007)],
    ));
    beacon(&mut m, 0.06, 0.405, 0.0, GREEN);
    m
}

fn rocket(m: &mut Model, long: f32, radius: f32, skin: Material, tip: Material) {
    let r = radius;
    m.add(solid(
        skin,
        [hull(&[
            section(-long, 0.0, r, r, 1.0),
            section(long * 0.52, 0.0, r, r, 1.0),
            section(long * 0.60, 0.0, r * 0.98, r * 0.98, 1.0),
        ])],
    ));
    m.add(solid(
        tip,
        [hull(&[
            section(long * 0.58, 0.0, r * 0.99, r * 0.99, 1.0),
            section(long * 0.80, 0.0, r * 0.76, r * 0.76, 1.0),
            section(long * 0.95, 0.0, r * 0.30, r * 0.30, 1.0),
            section(long, 0.0, r * 0.06, r * 0.06, 1.0),
        ])],
    ));
}

/// Slim and quick, with small wings to turn on the spot.
pub fn anti_ballistic_missile() -> Model {
    let mut m = Model::default();
    rocket(
        &mut m,
        1.0,
        0.105,
        armour(0.17).tinted(0.70, 0.72, 0.74),
        graphite().tinted(0.13, 0.15, 0.18),
    );
    for x in [-0.25, 0.38] {
        m.add(solid(
            amber(),
            [pipe(0.1075, 0.02, 0.026, 0.002).at(x, 0.0, 0.0)],
        ));
    }
    m.add(
        solid(
            armour(0.10),
            [plate(
                &[[-0.98, 0.08], [-0.58, 0.08], [-0.82, 0.32], [-1.02, 0.34]],
                0.011,
                0.006,
            )],
        )
        .around_from(4, 0, 45.0),
    );
    m.add(
        solid(
            graphite(),
            [plate(
                &[[0.12, 0.08], [0.34, 0.08], [0.20, 0.22], [0.10, 0.22]],
                0.009,
                0.005,
            )],
        )
        .around_from(4, 0, 45.0),
    );
    m.add(solid(glass(), [ball(0.030).at(0.965, 0.0, 0.0)]));
    engine(&mut m, -1.14, 0.0, 0.0, 0.085, 0.20, COMBUSTION);
    m
}

/// Thick, in stages, with a warhead under a red cap.
pub fn interplanetary_missile() -> Model {
    let mut m = Model::default();
    rocket(
        &mut m,
        1.0,
        0.205,
        armour(0.19).tinted(0.36, 0.39, 0.36),
        amber().tinted(0.62, 0.055, 0.035).rough(0.32),
    );
    for x in [-0.52, 0.02] {
        m.add(solid(
            graphite(),
            [pipe(0.212, 0.02, 0.022, 0.003).at(x, 0.0, 0.0)],
        ));
    }
    m.add(solid(
        hazard(),
        [pipe(0.2075, 0.02, 0.045, 0.002).at(0.46, 0.0, 0.0)],
    ));
    // Boosters at the sides.
    m.add(
        solid(
            armour(0.10).tinted(0.58, 0.60, 0.62),
            [hull(&[
                section(-1.02, 0.0, 0.080, 0.080, 1.0),
                section(-0.30, 0.0, 0.080, 0.080, 1.0),
                section(-0.10, 0.0, 0.012, 0.012, 1.0),
            ])
            .at(0.0, 0.280, 0.0)],
        )
        .around_from(4, 0, 45.0),
    );
    m.add(
        solid(
            frame(0.10),
            [plate(
                &[[-1.05, 0.15], [-0.60, 0.15], [-0.92, 0.44], [-1.10, 0.46]],
                0.016,
                0.008,
            )],
        )
        .around(4, 0),
    );
    engine(&mut m, -1.20, 0.0, 0.0, 0.150, 0.24, COMBUSTION);
    for turn in 0..4 {
        let (s, c) = crate::math::sin_cos((turn as f32 + 0.5) * std::f32::consts::FRAC_PI_2);
        engine(&mut m, -1.14, 0.280 * c, 0.280 * s, 0.062, 0.14, COMBUSTION);
    }
    m
}

/// An armoured catamaran. Twin tractor rails leave a clear recovery bay
/// below the elevated bridge, out of the turrets' line of fire.
pub fn salvager() -> Model {
    let mut m = Model::default();
    m.add(solid(
        frame(0.08),
        [
            block(0.39, 0.18, 0.48, 0.05).at(-0.49, 0.0, 0.0),
            block(0.17, 0.10, 0.44, 0.04).at(-0.25, 0.25, 0.0),
        ],
    ));
    m.add(solid(
        windows(0.04),
        [block(0.13, 0.055, 0.29, 0.025).at(-0.20, 0.37, 0.0)],
    ));
    m.add(solid(
        armour(0.07),
        [block(0.16, 0.03, 0.32, 0.025).at(-0.20, 0.435, 0.0)],
    ));
    boxes(&mut m, v3(-0.65, -0.22, 0.0), v3(0.10, 0.09, 0.23), 3, 0.22);
    for side in [-1.0, 1.0] {
        let z = 0.42 * side;
        let spine = [
            section(-0.94, 0.0, 0.18, 0.14, 0.45),
            section(-0.42, 0.0, 0.30, 0.22, 0.30),
            section(0.39, 0.0, 0.21, 0.14, 0.25),
            section(1.05, -0.07, 0.09, 0.08, 0.35),
        ];
        m.add(solid(
            armour(0.10).tinted(0.28, 0.36, 0.42),
            [faceted(&spine).at(0.0, 0.0, z)],
        ));
        engine(&mut m, -1.11, 0.0, z, 0.15, 0.23, HYPERSPACE);
        turret(&mut m, -0.50, 0.29, z, 1.45);
        turret(&mut m, 0.23, 0.22, z, 1.15);
        m.add(solid(
            hazard(),
            [block(0.12, 0.132, 0.10, 0.02).at(0.88, -0.06, z)],
        ));
        m.add(solid(
            copper(),
            [rod(0.065, 0.51, 0.016).at(0.42, -0.045, side * 0.28)],
        ));
        m.add(solid(
            light(0.15, 3.0, 3.5),
            [rod(0.039, 0.52, 0.006).at(0.42, -0.04, side * 0.245)],
        ));
    }
    m
}

/// A slender impulse craft with swept outriggers and a gold sensor array.
pub fn surveyor() -> Model {
    let mut m = Model::default();
    let spine = [
        section(-0.84, 0.0, 0.09, 0.11, 0.45),
        section(-0.18, 0.0, 0.16, 0.19, 0.5),
        section(0.70, 0.0, 0.065, 0.095, 0.4),
        section(1.10, 0.0, 0.025, 0.025, 0.5),
    ];
    m.add(solid(
        armour(0.08).tinted(0.74, 0.77, 0.81),
        [faceted(&spine)],
    ));
    band(&mut m, &spine, 0.51, 0.61);
    m.add(solid(
        glass(),
        [egg(0.22, 0.095, 0.105).at(0.28, 0.10, 0.0).rz(-8.0)],
    ));
    m.add(solid(gold(), [torus(0.32, 0.029).at(-0.28, 0.0, 0.0)]));
    for side in [-1.0, 1.0] {
        let z = 0.67 * side;
        m.add(solid(
            armour(0.05).tinted(0.15, 0.44, 0.63),
            [
                bar(v3(0.11, 0.0, 0.10 * side), v3(-0.62, 0.0, z), 0.064),
                bar(v3(-0.31, 0.0, 0.12 * side), v3(-0.72, 0.0, z), 0.045),
                cone(0.094, 0.02, 0.38, 0.008).at(-0.48, 0.0, z),
            ],
        ));
        engine(&mut m, -0.99, 0.0, z, 0.09, 0.19, IMPULSE);
        beacon(&mut m, -0.10, 0.0, z, if side > 0.0 { GREEN } else { RED });
    }
    engine(&mut m, -1.0, 0.0, 0.0, 0.10, 0.21, IMPULSE);
    m
}

/// A vertical drill suspended between four articulated anchor feet.
pub fn excavator() -> Model {
    let mut m = Model::default();
    m.add(solid(
        amber(),
        [
            rod(0.34, 0.19, 0.045).up().at(0.0, 0.13, 0.0),
            block(0.18, 0.12, 0.18, 0.035).at(-0.10, 0.40, 0.0),
        ],
    ));
    m.add(solid(
        glass(),
        [block(0.19, 0.065, 0.19, 0.025).at(-0.10, 0.41, 0.0)],
    ));
    m.add(solid(
        graphite(),
        [cone(0.025, 0.22, 0.34, 0.008).up().at(0.0, -0.36, 0.0)],
    ));
    for i in 0..5 {
        let t = i as f32;
        m.add(solid(
            copper(),
            [torus(0.20 - t * 0.032, 0.034)
                .up()
                .at(0.0, -0.11 - t * 0.115, 0.0)],
        ));
    }
    for x in [-0.56, 0.56] {
        for z in [-0.48, 0.48] {
            let joint = v3(x, 0.14, z);
            m.add(solid(
                frame(0.09),
                [
                    bar(v3(0.0, 0.04, 0.0), joint, 0.095),
                    bar(joint, v3(x * 1.28, -0.48, z * 1.28), 0.065),
                    block(0.17, 0.055, 0.11, 0.02).at(x * 1.28, -0.48, z * 1.28),
                ],
            ));
            m.add(solid(hazard(), [ball(0.115).at(x, 0.14, z)]));
            beacon(&mut m, x, 0.25, z, RED);
        }
    }
    m
}
