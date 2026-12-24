//! Buildings that win, turn and store resources.

use super::buildings::{on_land, sheet_metal};
use super::kit::{
    chimney, clutter, door, lamp_post, lattice, office, pipes, railing, tank, truck, COLD, WARM,
};
use crate::material::{
    amber, armour, cells, concrete, copper, frame, glass, graphite, hazard, light, steel, stone,
    windows, Material, Pattern,
};
use crate::math::{sin_cos, v3, V3};
use crate::render::Model;
use crate::shape::{
    ball, bar, block, cone, crystal, dome, faceted, pipe, rock, rod, section, solid, solid_of,
    torus, Part,
};

fn blue_glass(tone: f32) -> Material {
    Material {
        metal: 0.0,
        rough: 0.08,
        glow: v3(0.005, 0.035, 0.12) * tone,
        pattern: Pattern::Clear,
        ..glass().tinted(0.12, 0.46, 0.95)
    }
}

/// A square slab under everything.
fn slab(m: &mut Model, x: f32, z: f32) {
    m.add(solid(concrete(), [block(x, 0.018, z, 0.006)]));
}

/// An open pit with crystals in its walls, a cutting arm and a washing house.
pub fn crystal_mine(stage: u32) -> Model {
    let mut m = on_land();
    slab(&mut m, 1.0, 0.62);
    // The outcrop they cut into.
    m.add(solid(
        stone().tinted(0.15, 0.13, 0.13).second(0.33, 0.28, 0.26),
        [
            rock(0.50, 0.24, 0.32, 0.12, 6.0).at(-0.42, 0.02, -0.16),
            rock(0.26, 0.16, 0.22, 0.08, 9.0).at(-0.76, 0.0, 0.08),
        ],
    ));
    let count = 5 + stage as usize * 2;
    let grown = [
        (-0.44, 0.20, -0.10, 6.0, 10.0, 0.085, 0.24),
        (-0.62, 0.17, -0.02, 30.0, 40.0, 0.062, 0.17),
        (-0.26, 0.17, -0.02, -28.0, -20.0, 0.060, 0.18),
        (-0.50, 0.12, 0.12, 14.0, 80.0, 0.045, 0.11),
        (-0.74, 0.10, 0.12, 34.0, 60.0, 0.050, 0.13),
        (-0.34, 0.10, 0.12, -20.0, -70.0, 0.040, 0.10),
        (-0.56, 0.22, -0.24, 20.0, -60.0, 0.070, 0.23),
        (-0.18, 0.10, 0.06, -42.0, -40.0, 0.038, 0.10),
        (-0.88, 0.07, 0.16, 44.0, 20.0, 0.034, 0.08),
        (-0.36, 0.20, -0.26, -16.0, 50.0, 0.060, 0.19),
        (-0.66, 0.07, 0.24, 24.0, 85.0, 0.030, 0.07),
    ];
    for (x, y, z, lean, turn, radius, half) in grown.into_iter().take(count) {
        m.add(solid(
            blue_glass(1.0 + half),
            [crystal(radius, half, radius * 1.6, 6)
                .up()
                .rz(lean)
                .ry(turn)
                .at(x, y, z)],
        ));
    }
    m.lamp(v3(-0.44, 0.30, 0.16), 0.02, v3(0.20, 0.55, 1.0) * 0.055)
        .always();
    // The arm: a turning foot, two beams, a cutting head with a thin ray.
    let foot = v3(0.10, 0.02, 0.20);
    m.add(solid(
        frame(0.06),
        [
            rod(0.095, 0.030, 0.008).up().at(foot.x, 0.045, foot.z),
            rod(0.060, 0.050, 0.008).up().at(foot.x, 0.11, foot.z),
        ],
    ));
    let elbow = v3(0.02, 0.56, 0.12);
    let head = v3(-0.30, 0.47, 0.06);
    m.add(solid(
        amber(),
        [
            bar(
                foot + v3(0.0, 0.14, 0.025),
                elbow + v3(0.0, 0.0, 0.025),
                0.017,
            ),
            bar(
                foot + v3(0.0, 0.14, -0.025),
                elbow + v3(0.0, 0.0, -0.025),
                0.017,
            ),
            bar(elbow, head, 0.021),
        ],
    ));
    m.add(solid(
        steel(),
        [
            rod(0.034, 0.045, 0.004)
                .ry(90.0)
                .at(elbow.x, elbow.y, elbow.z),
            bar(foot + v3(-0.04, 0.14, 0.0), foot.mix(elbow, 0.62), 0.008),
            cone(0.030, 0.012, 0.035, 0.003)
                .rz(-90.0)
                .at(head.x, head.y - 0.03, head.z),
        ],
    ));
    let cut = v3(-0.335, 0.27, 0.05);
    m.beam(
        head - v3(0.0, 0.06, 0.0),
        cut,
        (0.0045, 0.0030),
        v3(0.45, 0.85, 1.0),
    );
    m.lamp(
        cut + v3(0.02, 0.02, 0.05),
        0.008,
        v3(0.55, 0.85, 1.0) * 0.035,
    )
    .always();
    // Washing house with round basins and a sorting tower.
    m.add(solid(
        sheet_metal(0.46, 0.52, 0.56),
        [block(0.20, 0.11, 0.17, 0.005).at(0.68, 0.128, -0.24)],
    ));
    m.add(solid(
        windows(0.06),
        [block(0.085, 0.24, 0.085, 0.004).at(0.56, 0.258, -0.24)],
    ));
    m.add(solid(
        armour(0.06),
        [
            block(0.095, 0.012, 0.095, 0.003).at(0.56, 0.505, -0.24),
            block(0.21, 0.010, 0.18, 0.003).at(0.68, 0.245, -0.24),
        ],
    ));
    door(&mut m, 0.76, 0.018, -0.069);
    let basins: &[(f32, f32)] = match stage {
        1 => &[(0.52, 0.18)],
        2 => &[(0.46, 0.18), (0.80, 0.16)],
        _ => &[(0.46, 0.18), (0.80, 0.16), (0.63, 0.44)],
    };
    for &(x, z) in basins {
        m.add(solid(
            armour(0.06),
            [
                rod(0.135, 0.040, 0.004).up().at(x, 0.055, z),
                rod(0.122, 0.040, 0.0).up().at(x, 0.075, z).cut(),
            ],
        ));
        m.add(solid(
            glass().tinted(0.015, 0.11, 0.17).rough(0.05),
            [rod(0.123, 0.004, 0.0).up().at(x, 0.076, z)],
        ));
        m.add(solid(
            steel(),
            [
                bar(v3(x - 0.13, 0.112, z), v3(x + 0.13, 0.112, z), 0.004),
                rod(0.012, 0.020, 0.002).up().at(x, 0.105, z),
            ],
        ));
    }
    // Belt with broken crystal, and crates of the clean one.
    let (low, high) = (v3(0.00, 0.07, -0.02), v3(0.47, 0.26, -0.22));
    let way = high - low;
    m.add(solid(
        frame(0.07),
        [
            bar(low + v3(0.0, 0.0, 0.022), high + v3(0.0, 0.0, 0.022), 0.006),
            bar(low - v3(0.0, 0.0, 0.022), high - v3(0.0, 0.0, 0.022), 0.006),
            bar(
                low + way * 0.5,
                v3(low.x + way.x * 0.5, 0.0, low.z + way.z * 0.5),
                0.006,
            ),
        ],
    ));
    let lumps = way * (1.0 / 13.0);
    m.add(
        solid(
            blue_glass(1.6),
            [crystal(0.013, 0.010, 0.012, 6)
                .rz(30.0)
                .at(low.x, low.y + 0.018, low.z)],
        )
        .row(14, lumps.x, lumps.y, lumps.z),
    );
    for (x, z) in [(0.22, 0.44), (0.32, 0.46), (0.27, 0.53)] {
        m.add(solid(
            frame(0.05),
            [
                block(0.036, 0.024, 0.026, 0.003).at(x, 0.042, z),
                block(0.031, 0.024, 0.021, 0.0).at(x, 0.052, z).cut(),
            ],
        ));
        m.add(solid(
            blue_glass(1.4),
            [
                crystal(0.013, 0.014, 0.012, 6)
                    .rz(25.0)
                    .at(x - 0.012, 0.060, z),
                crystal(0.011, 0.012, 0.012, 6)
                    .rz(-35.0)
                    .at(x + 0.014, 0.060, z + 0.004),
            ],
        ));
    }
    truck(&mut m, -0.06, 0.50, 14.0, blue_glass(1.2));
    if stage > 1 {
        tank(&mut m, 0.90, -0.36, 0.055, 0.24, armour(0.07));
        tank(&mut m, 0.90, -0.14, 0.055, 0.24, armour(0.07));
    }
    if stage > 2 {
        lattice(&mut m, v3(-0.90, 0.0, -0.40), 0.16, 0.08, 0.74, amber());
        m.spot(
            v3(-0.84, 0.72, -0.34),
            v3(0.5, -1.0, 0.45),
            0.012,
            COLD * 0.5,
        );
    }
    lamp_post(&mut m, -0.62, 0.52, 0.24, (0.2, -1.0));
    lamp_post(&mut m, 0.94, 0.48, 0.24, (-0.6, -0.6));
    clutter(&mut m, 34, 26, 1.0, 2.1);
    m
}

/// Tall columns that part heavy water, with basins and a web of pipes.
pub fn deuterium_synthesizer(stage: u32) -> Model {
    let mut m = on_land();
    slab(&mut m, 1.0, 0.60);
    let green = v3(0.10, 0.95, 0.55);
    let columns: &[(f32, f32, f32, f32)] = match stage {
        1 => &[(-0.20, -0.18, 0.085, 0.86), (0.06, -0.22, 0.070, 0.70)],
        2 => &[
            (-0.26, -0.18, 0.090, 1.00),
            (0.00, -0.22, 0.075, 0.84),
            (0.22, -0.18, 0.065, 0.66),
        ],
        _ => &[
            (-0.30, -0.18, 0.095, 1.10),
            (-0.04, -0.24, 0.085, 0.98),
            (0.20, -0.18, 0.075, 0.82),
            (0.40, -0.26, 0.065, 0.70),
        ],
    };
    for &(x, z, r, tall) in columns {
        m.add(solid(
            armour(0.09).tinted(0.64, 0.67, 0.69),
            [
                rod(r, tall * 0.5, r * 0.5).up().at(x, tall * 0.5, z),
                // A long window onto the green light.
                block(r * 0.24, tall * 0.26, 0.05, 0.004)
                    .at(x, tall * 0.56, z + r)
                    .cut(),
            ],
        ));
        m.add(solid(
            light(green.x * 1.6, green.y * 1.6, green.z * 1.6).pattern(Pattern::Core),
            [rod(r * 0.80, tall * 0.30, 0.0).up().at(x, tall * 0.56, z)],
        ));
        m.add(
            solid(
                frame(0.05),
                [pipe(r * 1.32, r * 0.36, 0.006, 0.001)
                    .up()
                    .at(x, tall * 0.28, z)],
            )
            .row(3, 0.0, tall * 0.29, 0.0),
        );
        for k in 0..3 {
            let y = tall * (0.28 + 0.29 * k as f32) + 0.006;
            m.add(solid(
                amber(),
                [pipe(r * 1.30, 0.003, 0.002, 0.0).up().at(x, y + 0.026, z)],
            ));
        }
        m.add(solid(
            steel(),
            [
                bar(
                    v3(x + r * 1.1, 0.0, z),
                    v3(x + r * 1.1, tall * 0.88, z),
                    0.003,
                ),
                bar(
                    v3(x + r * 1.1, 0.0, z + 0.022),
                    v3(x + r * 1.1, tall * 0.88, z + 0.022),
                    0.003,
                ),
            ],
        ));
        m.lamp(v3(x, tall * 0.56, z + r + 0.10), 0.02, green * 0.022)
            .always();
        m.add(solid(
            light(4.0, 0.25, 0.12),
            [ball(0.007).at(x, tall + 0.012, z)],
        ));
    }
    // Pipes between the heads and down to the tanks.
    let (a, b) = (columns[0], columns[columns.len() - 1]);
    pipes(
        &mut m,
        &[
            v3(a.0, a.3 * 0.94, a.1 + 0.02),
            v3(b.0 + 0.16, a.3 * 0.94, a.1 + 0.02),
            v3(b.0 + 0.16, 0.10, a.1 + 0.02),
            v3(b.0 + 0.16, 0.10, 0.20),
        ],
        0.016,
        copper(),
    );
    for (k, z) in [0.05, 0.095, 0.14].into_iter().enumerate() {
        pipes(
            &mut m,
            &[
                v3(-0.66, 0.085, z),
                v3(0.30 + 0.05 * k as f32, 0.085, z),
                v3(0.30 + 0.05 * k as f32, 0.085, z - 0.16),
            ],
            0.012,
            if k == 1 { copper() } else { steel() },
        );
    }
    m.add(
        solid(
            graphite(),
            [
                block(0.006, 0.040, 0.075, 0.001).at(-0.60, 0.04, 0.095),
                block(0.006, 0.006, 0.085, 0.001).at(-0.60, 0.070, 0.095),
            ],
        )
        .row(6, 0.17, 0.0, 0.0),
    );
    // Round basins with grating arms, and ball tanks.
    for x in [-0.72, -0.40] {
        m.add(solid(
            concrete(),
            [
                rod(0.135, 0.030, 0.004).up().at(x, 0.045, 0.36),
                rod(0.120, 0.030, 0.0).up().at(x, 0.062, 0.36).cut(),
            ],
        ));
        m.add(solid(
            glass().tinted(0.01, 0.15, 0.11).rough(0.05),
            [rod(0.121, 0.004, 0.0).up().at(x, 0.060, 0.36)],
        ));
        m.add(solid(
            steel(),
            [bar(
                v3(x - 0.13, 0.088, 0.36),
                v3(x + 0.13, 0.088, 0.36),
                0.004,
            )],
        ));
    }
    let globes = if stage > 1 { 3 } else { 2 };
    for k in 0..globes {
        let (x, z) = (0.62 + 0.0 * k as f32, 0.40 - 0.27 * k as f32);
        m.add(solid(
            armour(0.10).tinted(0.70, 0.72, 0.73),
            [ball(0.105).at(x + 0.12, 0.165, z)],
        ));
        m.add(solid(
            amber().tinted(0.05, 0.42, 0.28),
            [torus(0.105, 0.005).up().at(x + 0.12, 0.165, z)],
        ));
        let mut legs = Vec::new();
        for turn in 0..6 {
            let (s, c) = sin_cos(turn as f32 * std::f32::consts::TAU / 6.0);
            let (dx, dz) = (c * 0.095, s * 0.095);
            legs.push(bar(
                v3(x + 0.12 + dx, 0.0, z + dz),
                v3(x + 0.12 + dx, 0.17, z + dz),
                0.006,
            ));
        }
        m.add(solid_of(graphite(), legs));
    }
    office(&mut m, v3(-0.76, 0.018, -0.30), v3(0.15, 0.10, 0.10));
    truck(
        &mut m,
        0.18,
        0.50,
        6.0,
        armour(0.08).tinted(0.20, 0.55, 0.42),
    );
    lamp_post(&mut m, -0.16, 0.54, 0.24, (0.2, -1.0));
    lamp_post(&mut m, 0.52, 0.55, 0.24, (0.2, -1.0));
    clutter(&mut m, 47, 26, 1.0, 2.1);
    m
}

/// A field of mirrors about a tower whose head glows with gathered light.
pub fn solar_plant(stage: u32) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete(),
        [
            rod(0.30, 0.018, 0.005).up().at(0.0, 0.0, -0.22),
            block(0.98, 0.012, 0.05, 0.004).at(0.0, 0.004, 0.18),
        ],
    ));
    let tall = 0.76 + 0.12 * stage as f32;
    let foot = v3(0.0, 0.0, -0.22);
    m.add(solid(
        concrete().tinted(0.55, 0.54, 0.52),
        [cone(0.085, 0.048, tall * 0.5, 0.004)
            .up()
            .at(foot.x, tall * 0.5, foot.z)],
    ));
    m.add(solid(
        light(6.5, 4.3, 1.9),
        [rod(0.066, 0.070, 0.006)
            .up()
            .at(foot.x, tall + 0.06, foot.z)],
    ));
    m.add(
        solid(
            graphite(),
            [block(0.004, 0.074, 0.005, 0.001).at(foot.x + 0.067, tall + 0.06, 0.0)],
        )
        .around(12, 1),
    );
    let count = m.solids.len();
    let bars = m.solids.remove(count - 1).moved(v3(0.0, 0.0, foot.z));
    m.add(bars);
    m.add(solid(
        frame(0.05),
        [
            rod(0.086, 0.012, 0.003)
                .up()
                .at(foot.x, tall - 0.022, foot.z),
            rod(0.080, 0.016, 0.004)
                .up()
                .at(foot.x, tall + 0.146, foot.z),
        ],
    ));
    m.lamp(
        v3(foot.x, tall + 0.06, foot.z + 0.17),
        0.03,
        v3(1.0, 0.74, 0.38) * 0.10,
    )
    .always();
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.008).at(foot.x, tall + 0.178, foot.z)],
    ));
    // Rows of panels that all look to the light.
    let rows: &[(f32, u32, f32)] = match stage {
        1 => &[(0.40, 5, 0.34), (0.05, 2, 1.36)],
        2 => &[(0.52, 6, 0.33), (0.28, 6, 0.33), (-0.02, 2, 1.36)],
        _ => &[
            (0.56, 6, 0.33),
            (0.32, 6, 0.33),
            (0.02, 2, 1.36),
            (-0.24, 2, 1.36),
            (-0.50, 6, 0.33),
        ],
    };
    for &(z, count, apart) in rows {
        let first = -apart * (count - 1) as f32 * 0.5;
        m.add(
            solid(
                cells(),
                [block(0.145, 0.004, 0.088, 0.001)
                    .rx(34.0)
                    .at(first, 0.108, z)],
            )
            .row(count, apart, 0.0, 0.0),
        );
        m.add(
            solid(
                steel(),
                [
                    block(0.149, 0.003, 0.092, 0.001)
                        .rx(34.0)
                        .at(first, 0.1045, z - 0.002),
                    bar(v3(first - 0.09, 0.0, z), v3(first - 0.09, 0.10, z), 0.007),
                    bar(v3(first + 0.09, 0.0, z), v3(first + 0.09, 0.10, z), 0.007),
                    bar(
                        v3(first - 0.13, 0.095, z),
                        v3(first + 0.13, 0.095, z),
                        0.006,
                    ),
                ],
            )
            .row(count, apart, 0.0, 0.0),
        );
    }
    // Transformers beside the tower.
    office(&mut m, v3(0.25, 0.0, -0.42), v3(0.12, 0.075, 0.08));
    for x in [-0.30, -0.22] {
        m.add(solid(
            frame(0.03).pattern(Pattern::Ribs(0.018)),
            [block(0.026, 0.040, 0.034, 0.003).at(x, 0.042, -0.40)],
        ));
        m.add(
            solid(
                copper(),
                [rod(0.005, 0.020, 0.001).up().at(x - 0.012, 0.10, -0.40)],
            )
            .row(2, 0.024, 0.0, 0.0),
        );
    }
    truck(&mut m, 0.62, 0.17, 184.0, armour(0.08));
    lamp_post(&mut m, -0.78, 0.20, 0.22, (1.0, -0.3));
    lamp_post(&mut m, 0.78, 0.16, 0.22, (-1.0, -0.3));
    clutter(&mut m, 58, 26, 1.05, 2.1);
    m
}

/// A great round silo with a painted band; its size grows with the stage.
fn silo(m: &mut Model, x: f32, z: f32, r: f32, tall: f32, skin: Material, band: Material) {
    m.add(solid(
        skin,
        [
            rod(r, tall * 0.5, 0.006).up().at(x, tall * 0.5, z),
            cone(r, r * 0.30, r * 0.16, 0.004)
                .up()
                .at(x, tall + r * 0.15, z),
        ],
    ));
    m.add(solid(
        band,
        [pipe(r + 0.002, 0.004, tall * 0.055, 0.001)
            .up()
            .at(x, tall * 0.80, z)],
    ));
    m.add(
        solid(steel(), [torus(r, r * 0.018).up().at(x, tall * 0.14, z)]).row(
            6,
            0.0,
            tall * 0.17,
            0.0,
        ),
    );
    m.add(solid(
        frame(0.04),
        [
            rod(r * 0.28, 0.018, 0.003).up().at(x, tall + r * 0.32, z),
            pipe(r * 1.10, r * 0.10, 0.004, 0.001)
                .up()
                .at(x, tall * 0.98, z),
        ],
    ));
    m.add(solid(
        amber(),
        [pipe(r * 1.10, 0.003, 0.002, 0.0)
            .up()
            .at(x, tall * 0.98 + 0.028, z)],
    ));
    // Ladder with its cage.
    let side = v3(x + r * 0.62, 0.0, z + r * 0.80);
    m.add(solid(
        steel(),
        [
            bar(side, side + v3(0.0, tall, 0.0), 0.0026),
            bar(
                side + v3(0.018, 0.0, -0.012),
                side + v3(0.018, tall, -0.012),
                0.0026,
            ),
        ],
    ));
    m.add(
        solid(
            steel(),
            [bar(
                side + v3(0.0, 0.02, 0.0),
                side + v3(0.018, 0.02, -0.012),
                0.002,
            )],
        )
        .row((tall / 0.030) as u32, 0.0, 0.030, 0.0),
    );
}

/// How the silos stand in each stage: x, z, radius, height.
fn silos(stage: u32) -> &'static [(f32, f32, f32, f32)] {
    match stage {
        1 => &[(-0.24, -0.10, 0.24, 0.50)],
        2 => &[(-0.42, -0.12, 0.25, 0.60), (0.16, -0.14, 0.25, 0.60)],
        _ => &[
            (-0.60, -0.10, 0.23, 0.62),
            (-0.10, -0.14, 0.25, 0.74),
            (0.42, -0.12, 0.23, 0.62),
        ],
    }
}

/// Bins of ribbed steel with bars stacked in front.
pub fn metal_storage(stage: u32) -> Model {
    let mut m = on_land();
    slab(&mut m, 0.98, 0.58);
    for &(x, z, r, tall) in silos(stage) {
        silo(
            &mut m,
            x,
            z,
            r,
            tall,
            armour(0.10).tinted(0.50, 0.50, 0.50),
            amber(),
        );
    }
    // A bridge crane over stacks of bars.
    for (row, count) in [(0.0, 5), (1.0, 4), (2.0, 3)] {
        m.add(
            solid(
                steel().tinted(0.60, 0.61, 0.64),
                [faceted(&[
                    section(-0.080, 0.0, 0.016, 0.022, 0.2),
                    section(0.080, 0.0, 0.016, 0.022, 0.2),
                ])
                .ry(90.0)
                .at(-0.52 + 0.026 * row, 0.036 + 0.034 * row, 0.36)],
            )
            .row(count, 0.052, 0.0, 0.0),
        );
        m.add(
            solid(
                steel().tinted(0.60, 0.61, 0.64),
                [faceted(&[
                    section(-0.080, 0.0, 0.016, 0.022, 0.2),
                    section(0.080, 0.0, 0.016, 0.022, 0.2),
                ])
                .ry(90.0)
                .at(-0.10 + 0.026 * row, 0.036 + 0.034 * row, 0.36)],
            )
            .row(count, 0.052, 0.0, 0.0),
        );
    }
    for x in [-0.66, 0.22] {
        m.add(solid(
            amber(),
            [
                bar(v3(x, 0.0, 0.24), v3(x, 0.27, 0.26), 0.010),
                bar(v3(x, 0.0, 0.50), v3(x, 0.27, 0.48), 0.010),
                bar(v3(x, 0.27, 0.24), v3(x, 0.27, 0.50), 0.010),
            ],
        ));
    }
    m.add(solid(
        amber(),
        [
            bar(v3(-0.70, 0.285, 0.34), v3(0.26, 0.285, 0.34), 0.010),
            bar(v3(-0.70, 0.285, 0.40), v3(0.26, 0.285, 0.40), 0.010),
        ],
    ));
    m.add(solid(
        frame(0.05),
        [
            block(0.040, 0.020, 0.050, 0.004).at(-0.18, 0.305, 0.37),
            bar(v3(-0.18, 0.29, 0.37), v3(-0.18, 0.17, 0.37), 0.002),
            rod(0.030, 0.008, 0.002).up().at(-0.18, 0.165, 0.37),
        ],
    ));
    m.spot(
        v3(-0.18, 0.275, 0.37),
        v3(0.0, -1.0, 0.0),
        0.01,
        COLD * 0.06,
    );
    office(&mut m, v3(0.78, 0.018, -0.26), v3(0.13, 0.08, 0.11));
    truck(&mut m, 0.52, 0.34, 24.0, steel().rough(0.4));
    truck(&mut m, 0.80, 0.22, 200.0, sheet_metal(0.42, 0.43, 0.45));
    lamp_post(&mut m, -0.82, 0.50, 0.24, (0.8, -0.6));
    lamp_post(&mut m, 0.42, 0.53, 0.24, (0.1, -1.0));
    clutter(&mut m, 63, 26, 1.0, 2.1);
    m
}

/// Halls of glass with shelves of blue crystal behind it.
pub fn crystal_storage(stage: u32) -> Model {
    let mut m = on_land();
    slab(&mut m, 0.98, 0.58);
    let vaults: &[(f32, f32, f32)] = match stage {
        1 => &[(-0.18, -0.10, 0.30)],
        2 => &[(-0.44, -0.10, 0.29), (0.20, -0.10, 0.29)],
        _ => &[
            (-0.62, -0.06, 0.27),
            (0.0, -0.20, 0.33),
            (0.62, -0.06, 0.27),
        ],
    };
    for (index, &(x, z, r)) in vaults.iter().enumerate() {
        m.add(solid(
            concrete(),
            [
                rod(r + 0.030, 0.040, 0.006).up().at(x, 0.045, z),
                rod(r - 0.020, 0.060, 0.0).up().at(x, 0.10, z).cut(),
            ],
        ));
        // Ribs of a dome that stands open to the sky, glass would only mirror.
        let mut ribs = Vec::new();
        for k in 0..4 {
            ribs.push(
                pipe(r, 0.012, 0.006, 0.001)
                    .ry(90.0 + 45.0 * k as f32)
                    .at(x, 0.08, z),
            );
        }
        ribs.push(
            block(r + 0.1, r + 0.1, r + 0.1, 0.0)
                .at(x, 0.08 + r + 0.1, z)
                .keep(),
        );
        m.add(solid_of(steel(), ribs));
        for y in [0.35_f32, 0.68] {
            let ring = (1.0 - y * y).sqrt() * r;
            m.add(solid(
                steel(),
                [torus(ring, 0.005).up().at(x, 0.08 + y * r, z)],
            ));
        }
        m.add(solid(
            armour(0.05),
            [
                dome(r * 0.26).at(x, 0.08 + r * 0.955, z),
                rod(0.006, 0.05, 0.0).up().at(x, 0.08 + r * 1.25, z),
            ],
        ));
        // What is stored: crystals in rings, the tallest in the middle.
        m.add(solid(
            blue_glass(1.8),
            [crystal(r * 0.17, r * 0.44, r * 0.24, 6)
                .up()
                .at(x, 0.08 + r * 0.24, z)],
        ));
        for k in 0..7 {
            let (s, c) = sin_cos(k as f32 * std::f32::consts::TAU / 7.0 + index as f32);
            let far = r * 0.52;
            m.add(solid(
                blue_glass(1.4),
                [crystal(r * 0.105, r * 0.26, r * 0.15, 6)
                    .up()
                    .rz(-c * 10.0)
                    .rx(s * 10.0)
                    .at(x + c * far, 0.08 + r * 0.14, z + s * far)],
            ));
        }
        m.lamp(
            v3(x, 0.08 + r * 0.72, z + r * 0.45),
            0.02,
            v3(0.30, 0.62, 1.0) * 0.030,
        );
        door(&mut m, x, 0.018, z + r + 0.032);
    }
    office(&mut m, v3(-0.80, 0.018, 0.36), v3(0.10, 0.060, 0.08));
    // Crates on their way in.
    for (x, z) in [(0.30, 0.42), (0.40, 0.42), (0.35, 0.51)] {
        m.add(solid(
            armour(0.05),
            [
                block(0.036, 0.022, 0.026, 0.004).at(x, 0.040, z),
                block(0.030, 0.022, 0.020, 0.0).at(x, 0.052, z).cut(),
            ],
        ));
        m.add(solid(
            blue_glass(1.4),
            [
                crystal(0.012, 0.014, 0.012, 6)
                    .rz(25.0)
                    .at(x - 0.012, 0.058, z),
                crystal(0.011, 0.012, 0.012, 6)
                    .rz(-35.0)
                    .at(x + 0.013, 0.058, z),
            ],
        ));
    }
    railing(&mut m, v3(-0.52, 0.018, 0.50), v3(0.20, 0.018, 0.50));
    truck(
        &mut m,
        0.66,
        0.44,
        176.0,
        armour(0.07).tinted(0.30, 0.46, 0.66),
    );
    lamp_post(&mut m, -0.36, 0.54, 0.24, (0.2, -1.0));
    lamp_post(&mut m, 0.88, 0.36, 0.24, (-0.8, -0.4));
    clutter(&mut m, 71, 26, 1.0, 2.1);
    m
}

/// Cold ball tanks on legs with frost pipes and a green light.
pub fn deuterium_tank(stage: u32) -> Model {
    let mut m = on_land();
    slab(&mut m, 0.98, 0.58);
    let green = v3(0.10, 0.95, 0.55);
    let globes: &[(f32, f32, f32)] = match stage {
        1 => &[(-0.14, -0.10, 0.28)],
        2 => &[(-0.42, -0.10, 0.27), (0.24, -0.12, 0.27)],
        _ => &[
            (-0.62, -0.06, 0.24),
            (0.0, -0.18, 0.29),
            (0.60, -0.06, 0.24),
        ],
    };
    for &(x, z, r) in globes {
        let y = r + 0.13;
        m.add(solid(
            armour(0.13).tinted(0.72, 0.745, 0.76).rough(0.32),
            [ball(r).at(x, y, z)],
        ));
        // Belt with a lit gauge.
        m.add(solid(
            frame(0.05),
            [
                pipe(r + 0.012, 0.018, 0.022, 0.003).up().at(x, y, z),
                pipe(r + 0.060, 0.050, 0.004, 0.001)
                    .up()
                    .at(x, y - 0.026, z),
            ],
        ));
        m.add(solid(
            light(green.x * 2.2, green.y * 2.2, green.z * 2.2),
            [pipe(r + 0.0135, 0.002, 0.006, 0.0).up().at(x, y, z)],
        ));
        m.add(solid(
            amber(),
            [
                pipe(r + 0.060, 0.003, 0.002, 0.0).up().at(x, y + 0.004, z),
                pipe(r + 0.060, 0.003, 0.002, 0.0).up().at(x, y - 0.010, z),
            ],
        ));
        let mut legs: Vec<Part> = Vec::new();
        for turn in 0..8 {
            let at = |turn: f32| {
                let (s, c) = sin_cos((turn + 0.5) * std::f32::consts::TAU / 8.0);
                (x + c * r * 0.98, z + s * r * 0.98)
            };
            let ((ax, az), (bx, bz)) = (at(turn as f32), at(turn as f32 + 1.0));
            legs.push(bar(v3(ax, 0.0, az), v3(ax, y, az), 0.012));
            legs.push(bar(v3(ax, 0.03, az), v3(bx, y * 0.62, bz), 0.0045));
            legs.push(bar(v3(bx, 0.03, bz), v3(ax, y * 0.62, az), 0.0045));
        }
        m.add(solid_of(concrete().tinted(0.50, 0.51, 0.52), legs));
        m.add(solid(
            steel(),
            [
                rod(0.045, 0.030, 0.004).up().at(x, y + r + 0.020, z),
                rod(0.018, 0.050, 0.003).up().at(x + 0.05, y + r + 0.030, z),
                bar(v3(x, y - r, z), v3(x, 0.03, z), 0.026),
            ],
        ));
        m.lamp(v3(x, 0.10, z + r * 0.4), 0.02, green * 0.030);
        m.add(solid(
            light(4.0, 0.25, 0.12),
            [ball(0.007).at(x, y + r + 0.056, z)],
        ));
    }
    for (k, z) in [0.30, 0.34, 0.38].into_iter().enumerate() {
        pipes(
            &mut m,
            &[
                v3(-0.82, 0.07, z),
                v3(0.70, 0.07, z),
                v3(0.70, 0.07, z - 0.10 - 0.03 * k as f32),
            ],
            0.012,
            if k == 1 { copper() } else { steel() },
        );
    }
    m.add(
        solid(
            graphite(),
            [
                block(0.006, 0.034, 0.066, 0.001).at(-0.74, 0.034, 0.34),
                block(0.006, 0.005, 0.075, 0.001).at(-0.74, 0.058, 0.34),
            ],
        )
        .row(8, 0.19, 0.0, 0.0),
    );
    office(&mut m, v3(0.82, 0.018, 0.34), v3(0.10, 0.065, 0.09));
    truck(
        &mut m,
        -0.36,
        0.50,
        8.0,
        armour(0.08).tinted(0.20, 0.55, 0.42),
    );
    if stage > 2 {
        chimney(&mut m, 0.86, -0.42, 0.030, 0.52);
    }
    m.add(solid(
        hazard(),
        [block(0.92, 0.0015, 0.010, 0.0).at(0.0, 0.019, 0.44)],
    ));
    m.spot(
        v3(0.40, 0.24, 0.48),
        v3(0.0, -1.0, -0.2),
        0.008,
        WARM * 0.05,
    );
    lamp_post(&mut m, -0.70, 0.53, 0.24, (0.2, -1.0));
    lamp_post(&mut m, 0.24, 0.53, 0.24, (0.1, -1.0));
    clutter(&mut m, 86, 26, 1.0, 2.1);
    m
}

/// Used by the picture of an empty site as well.
pub fn earth_heap(m: &mut Model, x: f32, z: f32, size: f32) {
    let soil = stone().tinted(0.19, 0.12, 0.085).second(0.33, 0.22, 0.15);
    let at: V3 = v3(x, 0.0, z);
    m.add(solid(
        soil,
        [rock(size, size * 0.55, size * 0.8, size * 0.16, x * 7.0 + 1.0).at(at.x, at.y, at.z)],
    ));
}
