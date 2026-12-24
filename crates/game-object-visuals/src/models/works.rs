//! Buildings that make, explore and serve, and those of moons.

use super::buildings::{gantry, on_land, sheet_metal};
use super::kit::{
    clutter, door, lamp_post, lattice, office, pipes, railing, tank, truck, COLD, WARM,
};
use crate::material::{
    amber, armour, cells, concrete, copper, frame, glass, gold, graphite, hazard, light, steel,
    stone, windows, Pattern, HYPERSPACE, IMPULSE,
};
use crate::math::{sin_cos, v3, V3};
use crate::render::Model;
use crate::shape::{
    ball, bar, block, capsule, cone, crystal, dome, egg, faceted, hull, pipe, plate, rock, rod,
    section, solid, solid_of, torus,
};

fn slab(m: &mut Model, x: f32, z: f32) {
    m.add(solid(concrete(), [block(x, 0.018, z, 0.006)]));
}

/// Puts what was added since `first` at another place.
fn shift_from(m: &mut Model, first: usize, by: V3) {
    let moved: Vec<_> = m.solids.drain(first..).map(|s| s.moved(by)).collect();
    m.solids.extend(moved);
}

/// An arm as on assembly lines: foot, two members, a gripping hand.
fn robot_arm(m: &mut Model, foot: V3, elbow: V3, hand: V3, size: f32) {
    let s = size;
    m.add(solid(
        graphite(),
        [rod(0.055 * s, 0.020 * s, 0.004)
            .up()
            .at(foot.x, foot.y + 0.020 * s, foot.z)],
    ));
    let shoulder = foot + v3(0.0, 0.075 * s, 0.0);
    m.add(solid(
        amber(),
        [
            ball(0.036 * s).at(shoulder.x, shoulder.y, shoulder.z),
            bar(shoulder, elbow, 0.022 * s),
            ball(0.030 * s).at(elbow.x, elbow.y, elbow.z),
            bar(elbow, hand, 0.016 * s),
        ],
    ));
    m.add(solid(
        steel(),
        [
            ball(0.018 * s).at(hand.x, hand.y, hand.z),
            bar(hand, hand + v3(0.020, -0.034, 0.010) * s, 0.006 * s),
            bar(hand, hand + v3(-0.018, -0.036, 0.006) * s, 0.006 * s),
            bar(hand, hand + v3(0.0, -0.034, -0.020) * s, 0.006 * s),
        ],
    ));
}

/// A long hall with a glass front; great arms put machines together outside.
pub fn robotics_factory(stage: u32) -> Model {
    let mut m = on_land();
    slab(&mut m, 1.0, 0.60);
    let halls = stage;
    for k in 0..halls {
        let x = -0.50 + 0.46 * k as f32;
        let wide = 0.215;
        m.add(solid(
            sheet_metal(0.52, 0.55, 0.58),
            [block(wide, 0.150, 0.20, 0.005).at(x, 0.168, -0.28)],
        ));
        // Slanted roofs that let light in from behind.
        m.add(solid(
            armour(0.09),
            [plate(
                &[
                    [-0.21, 0.0],
                    [0.21, 0.0],
                    [0.21, 0.050],
                    [-0.02, 0.115],
                    [-0.21, 0.030],
                ],
                wide,
                0.004,
            )
            .ry(90.0)
            .at(x, 0.32, -0.28)],
        ));
        m.add(solid(
            light(1.5, 1.1, 0.70),
            [block(wide * 0.86, 0.095, 0.003, 0.0).at(x, 0.140, -0.078)],
        ));
        m.add(
            solid(
                frame(0.08),
                [block(0.005, 0.100, 0.006, 0.001).at(x - wide * 0.86, 0.140, -0.074)],
            )
            .row(8, wide * 0.2457, 0.0, 0.0),
        );
        m.add(
            solid(
                frame(0.08),
                [block(wide * 0.88, 0.004, 0.006, 0.001).at(x, 0.045, -0.074)],
            )
            .row(3, 0.0, 0.095, 0.0),
        );
        m.add(solid(
            amber(),
            [block(wide + 0.004, 0.010, 0.012, 0.002).at(x, 0.262, -0.078)],
        ));
        m.spot(v3(x, 0.20, -0.02), v3(0.0, -1.0, 0.9), 0.015, WARM * 0.05);
    }
    // The line: a belt with half-made machines and arms at both sides.
    m.add(solid(
        graphite(),
        [block(0.78, 0.016, 0.055, 0.004).at(-0.02, 0.040, 0.20)],
    ));
    m.add(
        solid(
            steel(),
            [rod(0.010, 0.052, 0.001).ry(90.0).at(-0.77, 0.054, 0.20)],
        )
        .row(34, 0.0455, 0.0, 0.0),
    );
    let count = 2 + stage as usize;
    for k in 0..count {
        let x = -0.62 + 1.22 / (count - 1) as f32 * k as f32;
        m.add(solid(
            armour(0.04),
            [
                block(0.040, 0.026, 0.030, 0.007).at(x, 0.094, 0.20),
                egg(0.022, 0.020, 0.020).at(x, 0.134, 0.20),
            ],
        ));
        m.add(solid(
            graphite(),
            [
                block(0.045, 0.012, 0.036, 0.005).at(x, 0.070, 0.20),
                rod(0.004, 0.020, 0.0).up().at(x + 0.022, 0.140, 0.20),
            ],
        ));
        m.add(solid(
            light(0.4, 2.2, 3.0),
            [block(0.010, 0.004, 0.004, 0.001).at(x, 0.136, 0.219)],
        ));
        if k + 1 < count {
            let foot = v3(x + 0.13, 0.018, 0.36);
            robot_arm(
                &mut m,
                foot,
                foot + v3(0.03, 0.17, -0.02),
                v3(x + 0.050, 0.165, 0.225),
                0.62,
            );
        }
    }
    let spark = v3(-0.56, 0.135, 0.235);
    m.add(solid(
        light(9.0, 11.0, 13.0),
        [ball(0.005).at(spark.x, spark.y, spark.z)],
    ));
    m.lamp(
        spark + v3(0.0, 0.02, 0.03),
        0.006,
        v3(0.65, 0.82, 1.0) * 0.020,
    )
    .always();
    office(&mut m, v3(0.86, 0.018, 0.10), v3(0.085, 0.10, 0.10));
    tank(&mut m, 0.88, -0.34, 0.060, 0.22, armour(0.07));
    truck(&mut m, 0.56, 0.48, 186.0, armour(0.07));
    lamp_post(&mut m, -0.84, 0.50, 0.24, (0.7, -0.7));
    lamp_post(&mut m, 0.20, 0.55, 0.24, (0.1, -1.0));
    clutter(&mut m, 91, 26, 1.0, 2.1);
    m
}

/// White round houses about an observatory; the light in them is never out.
pub fn research_lab(stage: u32) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete().tinted(0.46, 0.47, 0.48),
        [
            rod(0.62, 0.018, 0.005).up(),
            block(0.52, 0.016, 0.16, 0.004).at(0.45, 0.0, 0.26),
        ],
    ));
    let white = armour(0.12).tinted(0.74, 0.76, 0.78).metal(0.10);
    // The main house: a drum with two bands of windows and a dome that opens.
    let c = v3(-0.12, 0.0, -0.10);
    m.add(solid(
        white,
        [
            rod(0.30, 0.095, 0.010).up().at(c.x, 0.110, c.z),
            rod(0.235, 0.050, 0.008).up().at(c.x, 0.245, c.z),
        ],
    ));
    for (r, y) in [(0.3015, 0.075), (0.3015, 0.145), (0.2365, 0.245)] {
        m.add(solid(
            glass(),
            [pipe(r, 0.004, 0.018, 0.001).up().at(c.x, y, c.z)],
        ));
        let first = m.solids.len();
        m.add(
            solid(
                light(1.25, 0.98, 0.64),
                [block(0.002, 0.014, 0.024, 0.0).at(r + 0.001, y, 0.0)],
            )
            .around(14, 1),
        );
        m.add(solid(white, [block(0.005, 0.020, 0.004, 0.001).at(r, y, 0.0)]).around(28, 1));
        shift_from(&mut m, first, v3(c.x, 0.0, c.z));
    }
    m.add(solid(
        white,
        [
            ball(0.205).at(c.x, 0.300, c.z),
            block(0.5, 0.5, 0.5, 0.0)
                .at(c.x, 0.80, c.z)
                .keep()
                .blend(0.0),
            ball(0.193).at(c.x, 0.300, c.z).cut(),
            // The slit for the telescope.
            block(0.042, 0.30, 0.30, 0.002)
                .ry(-24.0)
                .at(c.x + 0.12, 0.46, c.z + 0.24)
                .cut(),
        ],
    ));
    m.add(solid(
        graphite(),
        [rod(0.036, 0.13, 0.006)
            .rz(42.0)
            .ry(-66.0)
            .at(c.x + 0.050, 0.415, c.z + 0.105)],
    ));
    m.add(solid(
        light(0.35, 0.75, 1.3),
        [rod(0.16, 0.004, 0.0).up().at(c.x, 0.298, c.z)],
    ));
    m.lamp(v3(c.x, 0.40, c.z), 0.02, COLD * 0.012);
    // Smaller domes, joined by tubes.
    let domes: &[(f32, f32, f32)] = match stage {
        1 => &[(0.40, 0.18, 0.13)],
        2 => &[(0.40, 0.18, 0.14), (-0.46, 0.26, 0.12)],
        _ => &[(0.40, 0.18, 0.15), (-0.46, 0.26, 0.13), (0.46, -0.34, 0.16)],
    };
    for (index, &(x, z, r)) in domes.iter().enumerate() {
        m.add(solid(
            white,
            [rod(r * 1.05, 0.030, 0.006).up().at(x, 0.045, z)],
        ));
        if index == 0 {
            // A garden under glass beams.
            let mut ribs = Vec::new();
            for k in 0..5 {
                ribs.push(
                    pipe(r, 0.007, 0.004, 0.001)
                        .ry(36.0 * k as f32)
                        .at(x, 0.075, z),
                );
            }
            ribs.push(torus(r * 0.80, 0.004).up().at(x, 0.075 + r * 0.6, z));
            ribs.push(block(0.4, 0.4, 0.4, 0.0).at(x, 0.475, z).keep());
            m.add(solid_of(steel(), ribs));
            m.add(solid(
                stone().tinted(0.030, 0.105, 0.028).second(0.07, 0.21, 0.05),
                [
                    rock(r * 0.55, r * 0.42, r * 0.55, r * 0.34, 5.0).at(x, 0.080, z),
                    rock(r * 0.28, r * 0.55, r * 0.28, r * 0.30, 8.0).at(
                        x + r * 0.2,
                        0.10,
                        z - r * 0.2,
                    ),
                ],
            ));
            m.lamp(
                v3(x, 0.075 + r * 0.8, z),
                0.015,
                v3(0.95, 0.75, 1.0) * 0.016,
            );
        } else {
            m.add(solid(white, [dome(r).at(x, 0.072, z)]));
            m.add(solid(
                light(1.25, 0.98, 0.64),
                [pipe(r * 1.052, 0.004, 0.007, 0.0).up().at(x, 0.052, z)],
            ));
        }
        let to = v3(x, 0.055, z);
        let from = v3(c.x, 0.055, c.z);
        let way = (to - from).unit();
        m.add(solid(
            white,
            [bar(from + way * 0.28, to - way * (r * 0.95), 0.034)],
        ));
        let middle = (from + way * 0.28 + to - way * (r * 0.95)) * 0.5;
        m.add(solid(
            steel(),
            [bar(middle - way * 0.008, middle + way * 0.008, 0.038)],
        ));
    }
    // A dish that listens, with a mast.
    let d = v3(0.72, 0.0, 0.20);
    dish(&mut m, d, 0.13, 0.17, 24.0);
    if stage > 1 {
        lattice(&mut m, v3(-0.62, 0.0, -0.24), 0.10, 0.03, 0.72, steel());
        m.add(solid(
            light(4.0, 0.25, 0.12),
            [ball(0.008).at(-0.62, 0.735, -0.24)],
        ));
    }
    door(&mut m, c.x + 0.04, 0.018, c.z + 0.302);
    truck(&mut m, 0.62, 0.42, 12.0, armour(0.07));
    lamp_post(&mut m, -0.22, 0.50, 0.22, (0.2, -1.0));
    lamp_post(&mut m, 0.26, 0.48, 0.22, (0.2, -1.0));
    clutter(&mut m, 105, 26, 0.95, 2.1);
    m
}

/// A radio dish on a turning foot that looks up to the right.
fn dish(m: &mut Model, foot: V3, r: f32, high: f32, lean: f32) {
    let white = armour(0.10).tinted(0.74, 0.76, 0.78).metal(0.10);
    m.add(solid(
        frame(0.05),
        [
            cone(r * 0.42, r * 0.22, high * 0.42, 0.003)
                .up()
                .at(foot.x, high * 0.42, foot.z),
            block(r * 0.24, r * 0.12, r * 0.24, 0.004).at(foot.x, high * 0.88, foot.z),
        ],
    ));
    let c = v3(foot.x, high + r * 0.30, foot.z);
    let axis = {
        let (s, k) = sin_cos((90.0 - lean) * (std::f32::consts::PI / 180.0));
        v3(k * 0.55, s, k * 0.83).unit()
    };
    let ball_at = c + axis * (r * 0.95);
    m.add(solid(
        white,
        [
            ball(r * 1.22).at(ball_at.x, ball_at.y, ball_at.z),
            ball(r * 1.18)
                .at(
                    ball_at.x + axis.x * 0.004,
                    ball_at.y + axis.y * 0.004,
                    ball_at.z + axis.z * 0.004,
                )
                .cut(),
            {
                // Only the cap about the axis stays.
                let far = c - axis * (r * 0.38);
                ball(r * 1.02)
                    .at(
                        far.x + axis.x * r * 0.22,
                        far.y + axis.y * r * 0.22,
                        far.z + axis.z * r * 0.22,
                    )
                    .keep()
            },
        ],
    ));
    let focus = c + axis * (r * 0.92);
    let (a, b) = {
        let side = axis.cross(v3(0.0, 1.0, 0.0)).unit();
        (side, axis.cross(side))
    };
    m.add(solid(
        steel(),
        [
            bar(c + a * (r * 0.62) + axis * (r * 0.12), focus, r * 0.022),
            bar(c - a * (r * 0.62) + axis * (r * 0.12), focus, r * 0.022),
            bar(c + b * (r * 0.62) + axis * (r * 0.12), focus, r * 0.022),
            ball(r * 0.075).at(focus.x, focus.y, focus.z),
        ],
    ));
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(r * 0.035).at(
            focus.x + axis.x * r * 0.1,
            focus.y + axis.y * r * 0.1,
            focus.z + axis.z * r * 0.1,
        )],
    ));
}

/// A black many-sided hall; at its core a sphere is built atom by atom.
pub fn nanite_factory(stage: u32) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete().tinted(0.30, 0.31, 0.33),
        [
            rod(0.66, 0.018, 0.005).up(),
            block(0.34, 0.016, 0.12, 0.004).at(0.70, 0.0, 0.24),
        ],
    ));
    let violet = v3(0.46, 0.34, 1.0);
    let dark = frame(0.09)
        .tinted(0.075, 0.080, 0.095)
        .metal(0.75)
        .rough(0.30);
    // Six leaning wedges hold the core between them.
    let count = 6;
    m.add(
        solid(
            dark,
            [plate(
                &[
                    [0.24, 0.0],
                    [0.56, 0.0],
                    [0.50, 0.17],
                    [0.31, 0.50 + 0.05 * stage as f32],
                    [0.25, 0.48],
                    [0.29, 0.22],
                ],
                0.105,
                0.010,
            )],
        )
        .around_from(count, 1, 30.0),
    );
    m.add(
        solid(
            light(violet.x * 2.6, violet.y * 2.6, violet.z * 2.6),
            [
                bar(v3(0.555, 0.035, 0.0), v3(0.503, 0.17, 0.0), 0.0045),
                bar(v3(0.503, 0.17, 0.0), v3(0.322, 0.49, 0.0), 0.0045),
            ],
        )
        .around_from(count, 1, 30.0),
    );
    // Lines of light between the wedges.
    m.add(
        solid(
            light(violet.x * 1.4, violet.y * 1.4, violet.z * 1.4),
            [block(0.10, 0.0015, 0.003, 0.0).at(0.47, 0.019, 0.0)],
        )
        .around(count * 2, 1),
    );
    let y = 0.40;
    m.add(solid(
        steel().tinted(0.80, 0.82, 0.88).rough(0.10),
        [ball(0.150).at(0.0, y, 0.0)],
    ));
    for (turn, lean) in [(0.0, 18.0), (60.0, -24.0), (120.0, 70.0)] {
        m.add(solid(
            light(violet.x * 2.0, violet.y * 2.0, violet.z * 2.0),
            [torus(0.196, 0.0035).up().rz(lean).ry(turn).at(0.0, y, 0.0)],
        ));
    }
    m.lamp(v3(0.0, y + 0.26, 0.0), 0.03, violet * 0.05).always();
    m.lamp(v3(0.12, 0.10, 0.30), 0.03, violet * 0.035).always();
    m.add(solid(
        frame(0.05),
        [
            cone(0.20, 0.09, 0.09, 0.004).up().at(0.0, 0.105, 0.0),
            rod(0.05, 0.03, 0.003).up().at(0.0, 0.215, 0.0),
        ],
    ));
    for k in 0..(4 * stage) {
        let (s, c) = sin_cos(k as f32 * 2.4 + 0.4);
        let far = 0.20 + 0.012 * k as f32;
        let high = y + 0.10 * s + 0.02 * (k % 3) as f32;
        m.add(solid(
            steel(),
            [crystal(0.008, 0.004, 0.006, 6)
                .rz(k as f32 * 40.0)
                .at(c * far, high, s * far)],
        ));
    }
    // Black houses around it.
    let houses: &[(f32, f32, f32, f32)] = match stage {
        1 => &[(-0.72, 0.10, 0.12, 0.10)],
        2 => &[(-0.76, 0.10, 0.12, 0.12), (0.66, -0.30, 0.13, 0.14)],
        _ => &[
            (-0.76, 0.10, 0.12, 0.15),
            (0.66, -0.30, 0.13, 0.18),
            (-0.58, -0.42, 0.13, 0.22),
        ],
    };
    for &(x, z, wide, tall) in houses {
        m.add(solid(
            windows(0.07).tinted(0.10, 0.105, 0.12),
            [block(wide, tall, wide * 0.8, 0.006).at(x, tall, z)],
        ));
        m.add(solid(
            dark,
            [block(wide + 0.006, 0.010, wide * 0.8 + 0.006, 0.003).at(x, tall * 2.0, z)],
        ));
        m.add(solid(
            light(violet.x * 1.6, violet.y * 1.6, violet.z * 1.6),
            [block(wide * 0.9, 0.003, 0.002, 0.0).at(
                x,
                tall * 2.0 - 0.018,
                z + wide * 0.8 + 0.001,
            )],
        ));
        door(&mut m, x + wide * 0.4, 0.010, z + wide * 0.8);
    }
    truck(
        &mut m,
        0.72,
        0.24,
        180.0,
        armour(0.07).tinted(0.18, 0.18, 0.22),
    );
    lamp_post(&mut m, 0.40, 0.56, 0.22, (-0.4, -1.0));
    lamp_post(&mut m, -0.52, 0.48, 0.22, (0.5, -1.0));
    clutter(&mut m, 118, 26, 1.0, 2.1);
    m
}

/// A great drill with air towers; about it the ground is already green.
pub fn terraformer(stage: u32) -> Model {
    let mut m = on_land();
    let grass = || stone().tinted(0.052, 0.125, 0.030).second(0.13, 0.22, 0.06);
    // Meadow and water that did not exist before.
    let green = 0.62 + 0.10 * stage as f32;
    m.add(solid(
        grass().pattern(Pattern::Ground),
        [egg(green, 0.030, green * 0.74).at(0.04, 0.0, 0.12)],
    ));
    m.add(solid(
        glass().tinted(0.015, 0.10, 0.13).rough(0.05),
        [egg(0.23, 0.036, 0.095).at(-0.42, 0.004, 0.42)],
    ));
    for k in 0..(16 + 12 * stage as i32) {
        use crate::math::hash;
        let (s, c) = sin_cos(hash(k, 127, 1) * std::f32::consts::TAU);
        let far = 0.40 + (green * 0.88 - 0.40) * hash(k, 127, 2);
        let (x, z) = (0.04 + c * far, 0.12 + s * far * 0.74);
        if (x + 0.42).abs() < 0.26 && (z - 0.42).abs() < 0.12 || z < -0.30 {
            continue;
        }
        let tall = 0.040 + 0.035 * hash(k, 127, 3);
        m.add(solid(
            grass()
                .tinted(0.025, 0.085, 0.022)
                .second(0.07, 0.17, 0.045),
            [
                rock(
                    tall * 0.42,
                    tall * 0.62,
                    tall * 0.42,
                    tall * 0.26,
                    k as f32 * 3.1,
                )
                .at(x, tall * 0.95 + 0.02, z),
                bar(v3(x, 0.0, z), v3(x, tall * 0.8, z), 0.0035),
            ],
        ));
    }
    // The machine: a tripod, a turning ring, a drill with threads.
    m.add(solid(
        concrete(),
        [pipe(0.31, 0.060, 0.030, 0.006).up().at(0.0, 0.032, 0.0)],
    ));
    let top = 0.62 + 0.05 * stage as f32;
    m.add(
        solid(
            amber(),
            [
                bar(v3(0.29, 0.05, 0.0), v3(0.115, top, 0.0), 0.022),
                bar(v3(0.215, 0.32, -0.050), v3(0.215, 0.32, 0.050), 0.010),
            ],
        )
        .around_from(4, 1, 45.0),
    );
    m.add(solid(
        armour(0.08),
        [
            rod(0.150, 0.060, 0.010).up().at(0.0, top + 0.03, 0.0),
            rod(0.105, 0.045, 0.008).up().at(0.0, top + 0.13, 0.0),
        ],
    ));
    m.add(solid(
        windows(0.05),
        [pipe(0.152, 0.004, 0.022, 0.001)
            .up()
            .at(0.0, top + 0.03, 0.0)],
    ));
    m.add(solid(
        steel(),
        [cone(0.022, 0.075, top * 0.44, 0.003)
            .up()
            .at(0.0, top * 0.50, 0.0)],
    ));
    m.add(
        solid(
            steel().rough(0.35),
            [torus(0.062, 0.017).up().rz(9.0).at(0.0, 0.12, 0.0)],
        )
        .row(8, 0.0, top * 0.10, 0.0),
    );
    let life = v3(0.30, 1.0, 0.45);
    m.add(solid(
        light(life.x * 2.4, life.y * 2.4, life.z * 2.4).pattern(Pattern::Core),
        [rod(0.245, 0.004, 0.0).up().at(0.0, 0.034, 0.0)],
    ));
    m.lamp(v3(0.0, 0.12, 0.16), 0.03, life * 0.05).always();
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.008).at(0.0, top + 0.186, 0.0)],
    ));
    // Towers that breathe out air.
    let towers: &[(f32, f32)] = match stage {
        1 => &[(0.60, -0.20)],
        2 => &[(0.60, -0.20), (-0.60, -0.16)],
        _ => &[(0.60, -0.20), (-0.60, -0.16), (0.78, 0.18)],
    };
    for &(x, z) in towers {
        m.add(solid(
            armour(0.09).tinted(0.70, 0.73, 0.73),
            [
                hull(&[
                    section(0.0, 0.0, 0.105, 0.105, 1.0),
                    section(0.22, 0.0, 0.065, 0.065, 1.0),
                    section(0.42, 0.0, 0.095, 0.095, 1.0),
                    section(0.46, 0.0, 0.120, 0.120, 1.0),
                ])
                .up()
                .at(x, 0.0, z),
                rod(0.095, 0.05, 0.0).up().at(x, 0.46, z).cut(),
            ],
        ));
        m.add(
            solid(
                graphite(),
                [block(0.045, 0.003, 0.012, 0.001)
                    .rx(28.0)
                    .at(0.045, 0.425, 0.0)],
            )
            .around(8, 1)
            .moved(v3(x, 0.0, z)),
        );
        m.add(solid(
            light(life.x * 1.6, life.y * 1.6, life.z * 1.6),
            [torus(0.0785, 0.004).up().at(x, 0.32, z)],
        ));
    }
    pipes(
        &mut m,
        &[v3(0.30, 0.045, -0.10), v3(0.50, 0.045, -0.20)],
        0.022,
        steel(),
    );
    truck(&mut m, 0.42, 0.40, 26.0, amber());
    lamp_post(&mut m, -0.18, 0.50, 0.22, (0.3, -1.0));
    lamp_post(&mut m, 0.60, 0.44, 0.22, (-0.4, -1.0));
    clutter(&mut m, 127, 26, 1.05, 2.1);
    m
}

/// Doors in the ground, one of them open with a missile that looks out.
pub fn missile_silo(stage: u32) -> Model {
    let mut m = on_land();
    let pits: &[(f32, f32)] = match stage {
        1 => &[(-0.18, 0.10)],
        2 => &[(-0.44, 0.12), (0.16, 0.12)],
        _ => &[(-0.60, 0.14), (-0.06, 0.14), (0.46, 0.14)],
    };
    let mut ground = vec![block(1.0, 0.030, 0.58, 0.006)];
    for &(x, z) in pits {
        ground.push(rod(0.150, 0.20, 0.0).up().at(x, 0.0, z).cut());
    }
    m.add(solid_of(concrete(), ground));
    for (index, &(x, z)) in pits.iter().enumerate() {
        let open = index == pits.len() / 2;
        m.add(solid(
            hazard(),
            [pipe(0.188, 0.032, 0.012, 0.002).up().at(x, 0.040, z)],
        ));
        m.add(solid(
            frame(0.06),
            [pipe(0.152, 0.014, 0.036, 0.002).up().at(x, 0.026, z)],
        ));
        for side in [-1.0, 1.0] {
            let half = rod(0.150, 0.016, 0.003).up();
            let keep = block(0.2, 0.2, 0.2, 0.0);
            let slide = if open { 0.245 } else { 0.0 };
            m.add(solid(
                armour(0.08),
                [
                    half.at(x + side * slide, 0.068, z),
                    keep.at(x + side * (slide + 0.203), 0.068, z).keep(),
                    block(0.05, 0.02, 0.012, 0.002)
                        .at(x + side * (slide + 0.075), 0.090, z)
                        .cut(),
                ],
            ));
            if open {
                m.add(solid(
                    steel(),
                    [
                        bar(
                            v3(x + side * 0.14, 0.046, z - 0.16),
                            v3(x + side * 0.42, 0.046, z - 0.16),
                            0.006,
                        ),
                        bar(
                            v3(x + side * 0.14, 0.046, z + 0.16),
                            v3(x + side * 0.42, 0.046, z + 0.16),
                            0.006,
                        ),
                    ],
                ));
            }
        }
        if open {
            let up = 0.10 + 0.04 * stage as f32;
            m.add(solid(
                armour(0.09).tinted(0.60, 0.62, 0.60),
                [hull(&[
                    section(-0.30, 0.0, 0.072, 0.072, 1.0),
                    section(up + 0.10, 0.0, 0.072, 0.072, 1.0),
                    section(up + 0.13, 0.0, 0.070, 0.070, 1.0),
                ])
                .up()
                .at(x, 0.0, z)],
            ));
            m.add(solid(
                amber().tinted(0.62, 0.055, 0.035).rough(0.32),
                [hull(&[
                    section(up + 0.125, 0.0, 0.0715, 0.0715, 1.0),
                    section(up + 0.21, 0.0, 0.055, 0.055, 1.0),
                    section(up + 0.28, 0.0, 0.022, 0.022, 1.0),
                    section(up + 0.30, 0.0, 0.004, 0.004, 1.0),
                ])
                .up()
                .at(x, 0.0, z)],
            ));
            m.add(solid(
                graphite(),
                [pipe(0.0735, 0.003, 0.010, 0.001).up().at(x, up + 0.05, z)],
            ));
            m.lamp(
                v3(x - 0.09, 0.06, z + 0.10),
                0.012,
                v3(1.0, 0.45, 0.18) * 0.035,
            )
            .always();
            m.lamp(
                v3(x + 0.10, 0.06, z + 0.08),
                0.012,
                v3(1.0, 0.45, 0.18) * 0.030,
            )
            .always();
        }
    }
    // Bunker with slits, radar and an earth wall behind.
    m.add(solid(
        concrete().tinted(0.42, 0.42, 0.41),
        [
            faceted(&[
                section(-0.20, 0.0, 0.10, 0.15, 0.1),
                section(0.20, 0.0, 0.10, 0.15, 0.1),
            ])
            .at(0.56, 0.115, -0.32),
            block(0.15, 0.010, 0.05, 0.002).at(0.56, 0.155, -0.18).cut(),
        ],
    ));
    m.add(solid(
        light(1.2, 0.82, 0.45),
        [block(0.145, 0.007, 0.002, 0.0).at(0.56, 0.155, -0.222)],
    ));
    door(&mut m, 0.66, 0.030, -0.165);
    dish(&mut m, v3(0.52, 0.0, -0.34), 0.085, 0.27, 40.0);
    let heap = stone().tinted(0.19, 0.12, 0.085).second(0.33, 0.22, 0.15);
    for (x, size) in [(-0.62, 0.24), (-0.30, 0.20), (0.02, 0.22)] {
        m.add(solid(
            heap,
            [rock(size, 0.13, 0.13, 0.05, x * 9.0 + 12.0).at(x, 0.0, -0.46)],
        ));
    }
    truck(
        &mut m,
        0.76,
        0.40,
        160.0,
        armour(0.08).tinted(0.30, 0.34, 0.28),
    );
    railing(&mut m, v3(-0.92, 0.030, 0.52), v3(-0.30, 0.030, 0.52));
    lamp_post(&mut m, -0.86, 0.40, 0.24, (1.0, -0.5));
    lamp_post(&mut m, 0.30, 0.54, 0.24, (-0.3, -1.0));
    clutter(&mut m, 133, 26, 1.05, 2.1);
    m
}

/// Landing places with a ship of a friend, tanks and a tower.
pub fn alliance_depot(stage: u32) -> Model {
    let mut m = on_land();
    slab(&mut m, 0.98, 0.58);
    let pads: &[(f32, f32)] = match stage {
        1 => &[(-0.30, 0.14)],
        2 => &[(-0.54, 0.16), (0.12, 0.16)],
        _ => &[(-0.62, 0.18), (0.0, 0.18), (0.62, 0.18)],
    };
    for (index, &(x, z)) in pads.iter().enumerate() {
        m.add(solid(
            frame(0.14).tinted(0.14, 0.15, 0.165),
            [cone(0.285, 0.265, 0.024, 0.004).up().at(x, 0.040, z)],
        ));
        m.add(solid(
            amber(),
            [pipe(0.235, 0.012, 0.001, 0.0).up().at(x, 0.0645, z)],
        ));
        let first = m.solids.len();
        m.add(solid(light(0.6, 3.2, 1.1), [ball(0.007).at(0.262, 0.066, 0.0)]).around(12, 1));
        shift_from(&mut m, first, v3(x, 0.0, z));
        m.lamp(v3(x, 0.12, z + 0.25), 0.02, v3(0.25, 1.0, 0.45) * 0.012);
        if index % 2 == 0 {
            guest(
                &mut m,
                v3(x, 0.066, z),
                if index == 0 { 24.0 } else { 152.0 },
            );
        } else {
            // A free place with its sign.
            m.add(solid(
                amber(),
                [
                    block(0.012, 0.0008, 0.075, 0.0).at(x - 0.050, 0.0645, z),
                    block(0.012, 0.0008, 0.075, 0.0).at(x + 0.050, 0.0645, z),
                    block(0.040, 0.0008, 0.012, 0.0).at(x, 0.0645, z),
                ],
            ));
        }
    }
    // Hall and tower behind, fuel beside.
    m.add(solid(
        sheet_metal(0.50, 0.54, 0.57),
        [
            block(0.36, 0.080, 0.13, 0.004).at(-0.40, 0.098, -0.42),
            rod(0.13, 0.36, 0.004).at(-0.40, 0.125, -0.42),
        ],
    ));
    m.add(solid(
        light(1.4, 1.0, 0.60),
        [block(0.24, 0.058, 0.003, 0.0).at(-0.40, 0.080, -0.288)],
    ));
    m.add(
        solid(
            frame(0.1),
            [block(0.005, 0.062, 0.006, 0.001).at(-0.64, 0.080, -0.285)],
        )
        .row(7, 0.080, 0.0, 0.0),
    );
    let t = v3(0.12, 0.0, -0.42);
    m.add(solid(
        concrete(),
        [cone(0.050, 0.036, 0.26, 0.003).up().at(t.x, 0.26, t.z)],
    ));
    m.add(solid(
        glass(),
        [cone(0.070, 0.098, 0.028, 0.003).up().at(t.x, 0.548, t.z)],
    ));
    m.add(solid(
        light(1.2, 0.9, 0.55),
        [pipe(0.066, 0.02, 0.016, 0.0).up().at(t.x, 0.548, t.z)],
    ));
    m.add(solid(
        armour(0.05),
        [
            cone(0.098, 0.050, 0.012, 0.003).up().at(t.x, 0.588, t.z),
            rod(0.072, 0.007, 0.002).up().at(t.x, 0.514, t.z),
        ],
    ));
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.007).at(t.x, 0.606, t.z)],
    ));
    for k in 0..(1 + stage) {
        tank(
            &mut m,
            0.40 + 0.155 * k as f32,
            -0.42,
            0.066,
            0.24,
            armour(0.07),
        );
    }
    pipes(
        &mut m,
        &[
            v3(0.40, 0.05, -0.33),
            v3(0.40, 0.05, -0.18),
            v3(0.10, 0.05, -0.18),
        ],
        0.012,
        copper(),
    );
    // Flags of the alliance.
    for (k, x) in [-0.92, -0.86, -0.80].into_iter().enumerate() {
        let colour = [(0.62, 0.05, 0.04), (0.80, 0.42, 0.05), (0.05, 0.20, 0.52)][k];
        m.add(solid(
            steel(),
            [bar(v3(x, 0.0, -0.20), v3(x, 0.40, -0.20), 0.003)],
        ));
        m.add(solid(
            amber().tinted(colour.0, colour.1, colour.2).rough(0.8),
            [block(0.024, 0.036, 0.0015, 0.0)
                .ry(-18.0)
                .at(x + 0.027, 0.355, -0.192)],
        ));
    }
    truck(&mut m, 0.36, 0.48, 6.0, steel().rough(0.4));
    lamp_post(&mut m, -0.92, 0.44, 0.24, (0.9, -0.5));
    lamp_post(&mut m, 0.30, 0.54, 0.24, (-0.3, -1.0));
    clutter(&mut m, 149, 26, 1.0, 2.1);
    m
}

/// A small freighter that stands on its legs.
fn guest(m: &mut Model, at: V3, turn: f32) {
    let (s, c) = sin_cos(turn * (std::f32::consts::PI / 180.0));
    let put = |part: crate::shape::Part, x: f32, y: f32, z: f32| {
        part.ry(turn)
            .at(at.x + x * c + z * s, at.y + y, at.z - x * s + z * c)
    };
    m.add(solid(
        armour(0.05),
        [
            put(
                hull(&[
                    section(-0.17, 0.0, 0.040, 0.055, 0.5),
                    section(-0.04, 0.005, 0.052, 0.070, 0.5),
                    section(0.10, 0.0, 0.042, 0.052, 0.6),
                    section(0.19, -0.012, 0.010, 0.016, 0.9),
                ]),
                0.0,
                0.090,
                0.0,
            ),
            put(block(0.050, 0.006, 0.150, 0.004), -0.080, 0.092, 0.0),
        ],
    ));
    m.add(solid(
        amber(),
        [
            put(block(0.051, 0.0065, 0.022, 0.004), -0.080, 0.092, 0.130),
            put(block(0.051, 0.0065, 0.022, 0.004), -0.080, 0.092, -0.130),
        ],
    ));
    m.add(solid(
        glass(),
        [put(egg(0.040, 0.018, 0.022), 0.100, 0.120, 0.0)],
    ));
    m.add(solid(
        graphite(),
        [
            put(rod(0.004, 0.024, 0.0).up(), 0.090, 0.024, 0.0),
            put(rod(0.004, 0.024, 0.0).up(), -0.080, 0.024, 0.070),
            put(rod(0.004, 0.024, 0.0).up(), -0.080, 0.024, -0.070),
            put(cone(0.024, 0.018, 0.018, 0.002), -0.180, 0.092, 0.026),
            put(cone(0.024, 0.018, 0.018, 0.002), -0.180, 0.092, -0.026),
        ],
    ));
}

/// A dock in orbit: a frame of girders about a hull that is being mended.
pub fn space_dock(stage: u32) -> Model {
    let mut m = Model::default();
    let frames = 3 + stage;
    let apart = 1.44 / (frames - 1) as f32;
    // Great open frames in a row, joined by four beams.
    m.add(
        solid(
            armour(0.08),
            [
                block(0.040, 0.40, 0.46, 0.05).at(-0.72, 0.0, 0.0),
                block(0.08, 0.335, 0.395, 0.04).at(-0.72, 0.0, 0.0).cut(),
            ],
        )
        .row(frames, apart, 0.0, 0.0),
    );
    m.add(
        solid(
            amber(),
            [
                block(0.012, 0.404, 0.464, 0.05).at(-0.72, 0.0, 0.0),
                block(0.08, 0.331, 0.391, 0.04).at(-0.72, 0.0, 0.0).cut(),
            ],
        )
        .row(frames, apart, 0.0, 0.0),
    );
    for y in [-0.36, 0.36] {
        for z in [-0.42, 0.42] {
            m.add(solid(
                steel(),
                [bar(v3(-0.76, y, z), v3(0.76, y, z), 0.018)],
            ));
        }
    }
    let lamps = frames - 1;
    for k in 0..lamps {
        let x = -0.72 + apart * (k as f32 + 0.5);
        m.add(solid(
            light(4.0, 4.6, 5.2),
            [block(0.040, 0.006, 0.014, 0.002).at(x, 0.340, 0.10)],
        ));
        m.spot(v3(x, 0.32, 0.10), v3(0.0, -1.0, 0.0), 0.02, COLD * 0.16)
            .always();
    }
    // The ship inside: plates are missing in the middle.
    let line = [
        section(-0.60, 0.0, 0.110, 0.150, 0.40),
        section(-0.15, 0.0, 0.150, 0.190, 0.40),
        section(0.35, 0.0, 0.110, 0.140, 0.45),
        section(0.86, -0.02, 0.020, 0.028, 0.80),
    ];
    let thin =
        |by: f32| line.map(|s| section(s.x, s.y, s.half_height - by, s.half_width - by, s.round));
    m.add(solid(
        armour(0.08),
        [
            faceted(&line),
            faceted(&thin(0.012)).cut(),
            block(0.18, 0.12, 0.3, 0.0)
                .rz(14.0)
                .at(0.02, 0.14, 0.16)
                .cut(),
        ],
    ));
    m.add(solid(
        frame(0.05),
        [
            faceted(&thin(0.004)),
            faceted(&thin(0.022)).cut(),
            crate::shape::slices(0.055, 0.009).keep(),
        ],
    ));
    m.add(solid(
        light(1.3, 0.72, 0.30),
        [faceted(&[
            section(-0.30, 0.0, 0.030, 0.040, 0.3),
            section(0.34, 0.0, 0.030, 0.040, 0.3),
        ])],
    ));
    m.add(solid(
        steel().tinted(0.4, 0.38, 0.37),
        [
            cone(0.060, 0.040, 0.06, 0.004).at(-0.64, 0.0, -0.075),
            cone(0.060, 0.040, 0.06, 0.004).at(-0.64, 0.0, 0.075),
        ],
    ));
    // Arms that weld.
    for (x, hand) in [
        (-0.10, v3(-0.02, 0.185, 0.15)),
        (0.30, v3(0.17, 0.165, 0.13)),
    ] {
        let foot = v3(x, 0.345, 0.30);
        let elbow = v3(x + 0.06, 0.28, 0.24);
        m.add(solid(
            amber(),
            [
                ball(0.026).at(foot.x, foot.y, foot.z),
                bar(foot, elbow, 0.014),
                ball(0.020).at(elbow.x, elbow.y, elbow.z),
                bar(elbow, hand, 0.010),
            ],
        ));
        m.add(solid(
            light(9.0, 11.0, 13.0),
            [ball(0.009).at(hand.x, hand.y, hand.z)],
        ));
        m.lamp(
            hand + v3(0.0, 0.03, 0.03),
            0.008,
            v3(0.65, 0.82, 1.0) * 0.030,
        )
        .always();
    }
    // Where the crew lives, with wings of cells.
    m.add(solid(
        windows(0.06),
        [
            block(0.17, 0.085, 0.13, 0.012).at(-0.36, 0.52, 0.0),
            block(0.10, 0.040, 0.09, 0.008).at(-0.36, 0.63, 0.0),
        ],
    ));
    m.add(solid(
        frame(0.05),
        [
            block(0.05, 0.06, 0.05, 0.004).at(-0.36, 0.41, 0.0),
            block(0.178, 0.010, 0.138, 0.004).at(-0.36, 0.606, 0.0),
        ],
    ));
    for side in [-1.0, 1.0] {
        m.add(solid(
            cells(),
            [block(0.26, 0.004, 0.15, 0.002)
                .rx(24.0)
                .at(0.36, 0.52, side * 0.24)],
        ));
        m.add(solid(
            steel(),
            [block(0.266, 0.003, 0.156, 0.002)
                .rx(24.0)
                .at(0.36, 0.516, side * 0.24 - 0.002)],
        ));
    }
    m.add(solid(
        steel(),
        [
            bar(v3(0.36, 0.38, 0.0), v3(0.36, 0.52, 0.0), 0.012),
            bar(v3(0.36, 0.52, -0.36), v3(0.36, 0.52, 0.36), 0.010),
        ],
    ));
    if stage > 2 {
        for z in [-0.54, 0.54] {
            m.add(
                solid(armour(0.07), [capsule(0.075, 0.09).at(-0.40, -0.10, z)])
                    .row(3, 0.36, 0.0, 0.0),
            );
        }
    }
    // A little tug on its way.
    m.add(solid(
        amber(),
        [block(0.040, 0.026, 0.030, 0.010).at(0.80, 0.30, 0.42)],
    ));
    m.add(solid(
        glass(),
        [block(0.008, 0.012, 0.022, 0.003).at(0.838, 0.306, 0.42)],
    ));
    m.beam(
        v3(0.76, 0.30, 0.42),
        v3(0.66, 0.30, 0.42),
        (0.012, 0.004),
        IMPULSE,
    );
    for (x, colour) in [
        (-0.74, light(4.0, 0.25, 0.12)),
        (0.74, light(0.3, 4.0, 1.1)),
    ] {
        for y in [-0.41, 0.41] {
            m.add(solid(colour, [ball(0.010).at(x, y, 0.42)]));
        }
    }
    // It floats in the middle of the picture, not on a ground.
    let up = v3(0.0, 0.33, 0.0);
    shift_from(&mut m, 0, up);
    for beam in &mut m.beams {
        beam.from = beam.from + up;
        beam.to = beam.to + up;
    }
    for lamp in &mut m.lamps {
        lamp.at = lamp.at + up;
    }
    m
}

/// Only the light and the level ground of a moon count for a building.
fn on_moon() -> Model {
    Model {
        land: super::grounds::moon().land,
        ..Model::default()
    }
}

/// Round houses under moon dust, with tubes, cells and a rover.
pub fn lunar_base(stage: u32) -> Model {
    let mut m = on_moon();
    let white = armour(0.11).tinted(0.70, 0.71, 0.73).metal(0.15);
    let domes: &[(f32, f32, f32)] = match stage {
        1 => &[(-0.12, -0.06, 0.32)],
        2 => &[(-0.24, -0.10, 0.34), (0.42, 0.02, 0.22)],
        _ => &[
            (-0.18, -0.16, 0.36),
            (0.48, -0.04, 0.24),
            (-0.72, 0.08, 0.20),
            (0.18, 0.38, 0.14),
        ],
    };
    for (index, &(x, z, r)) in domes.iter().enumerate() {
        m.add(solid(
            white,
            [
                rod(r * 1.03, 0.040, 0.008).up().at(x, 0.035, z),
                dome(r).at(x, 0.070, z).blend(0.02),
            ],
        ));
        // Rings of light and a lock with a door.
        let ring = |k: f32| (1.0 - k * k).sqrt() * r;
        for k in [0.30, 0.62] {
            m.add(solid(
                frame(0.05),
                [torus(ring(k), 0.010).up().at(x, 0.070 + r * k, z)],
            ));
        }
        let first = m.solids.len();
        let count = (r * 46.0) as u32;
        m.add(
            solid(
                light(1.35, 1.0, 0.62),
                [block(0.006, 0.017, 0.013, 0.004).at(ring(0.45) + 0.001, 0.070 + r * 0.45, 0.0)],
            )
            .around(count, 1),
        );
        m.add(
            solid(
                frame(0.05),
                [block(0.005, 0.022, 0.018, 0.005).at(ring(0.45), 0.070 + r * 0.45, 0.0)],
            )
            .around(count, 1),
        );
        shift_from(&mut m, first, v3(x, 0.0, z));
        m.add(solid(
            steel(),
            [
                rod(r * 0.20, 0.018, 0.004).up().at(x, 0.076 + r, z),
                bar(v3(x, 0.07 + r, z), v3(x, 0.24 + r, z), 0.004),
            ],
        ));
        m.add(solid(
            light(4.0, 0.25, 0.12),
            [ball(0.008).at(x, 0.245 + r, z)],
        ));
        if index < 2 {
            m.add(solid(
                white,
                [block(0.062, 0.050, 0.07, 0.010).at(x + r * 0.30, 0.050, z + r * 0.96)],
            ));
            door(&mut m, x + r * 0.30, 0.004, z + r * 0.96 + 0.071);
        }
        if index > 0 {
            let from = v3(domes[0].0, 0.05, domes[0].1);
            let to = v3(x, 0.05, z);
            let way = (to - from).unit();
            let (a, b) = (from + way * (domes[0].2 * 0.95), to - way * (r * 0.95));
            m.add(solid(white, [bar(a, b, 0.040)]));
            let middle = (a + b) * 0.5;
            m.add(solid(
                amber(),
                [bar(middle - way * 0.007, middle + way * 0.007, 0.044)],
            ));
        }
    }
    m.lamp(
        v3(domes[0].0 + 0.1, 0.20, domes[0].1 + domes[0].2 + 0.16),
        0.02,
        WARM * 0.030,
    );
    // Cells that turn after the sun.
    for k in 0..(1 + stage) {
        let (x, z) = (-0.80 + 0.30 * k as f32, 0.46);
        m.add(solid(
            cells(),
            [block(0.105, 0.004, 0.070, 0.001).rx(38.0).at(x, 0.105, z)],
        ));
        m.add(solid(
            steel(),
            [
                block(0.109, 0.003, 0.074, 0.001)
                    .rx(38.0)
                    .at(x, 0.1015, z - 0.002),
                bar(v3(x, 0.0, z), v3(x, 0.10, z), 0.007),
                block(0.030, 0.004, 0.030, 0.002).at(x, 0.006, z),
            ],
        ));
    }
    rover(&mut m, v3(0.54, 0.0, 0.46), 18.0);
    dish(&mut m, v3(0.84, 0.0, 0.10), 0.085, 0.14, 30.0);
    lamp_post(&mut m, 0.30, 0.56, 0.20, (0.2, -1.0));
    lamp_post(&mut m, -0.52, 0.30, 0.20, (0.6, -0.6));
    moon_clutter(&mut m, 161);
    m
}

fn moon_clutter(m: &mut Model, seed: i32) {
    clutter(m, seed, 16, 1.05, 1.6);
}

/// A car with six wheels and a round cabin.
fn rover(m: &mut Model, at: V3, turn: f32) {
    let (s, c) = sin_cos(turn * (std::f32::consts::PI / 180.0));
    let put = |part: crate::shape::Part, x: f32, y: f32, z: f32| {
        part.ry(turn)
            .at(at.x + x * c + z * s, at.y + y, at.z - x * s + z * c)
    };
    m.add(solid(
        armour(0.04).tinted(0.70, 0.71, 0.73),
        [
            put(block(0.075, 0.020, 0.034, 0.008), -0.010, 0.046, 0.0),
            put(egg(0.036, 0.030, 0.032), 0.045, 0.062, 0.0),
        ],
    ));
    m.add(solid(
        glass(),
        [put(egg(0.030, 0.022, 0.029), 0.054, 0.066, 0.0)],
    ));
    m.add(solid(
        gold(),
        [put(block(0.026, 0.012, 0.026, 0.003), -0.045, 0.076, 0.0)],
    ));
    m.add(solid_of(
        graphite().rough(0.8),
        [-0.060, 0.0, 0.055]
            .into_iter()
            .flat_map(|x| {
                [
                    put(rod(0.020, 0.008, 0.003).ry(90.0), x, 0.020, 0.042),
                    put(rod(0.020, 0.008, 0.003).ry(90.0), x, 0.020, -0.042),
                ]
            })
            .collect(),
    ));
}

/// A field of tall plates about a turning eye that sees fleets far away.
pub fn sensor_phalanx(stage: u32) -> Model {
    let mut m = on_moon();
    m.add(solid(
        concrete().tinted(0.33, 0.33, 0.34),
        [rod(0.60, 0.016, 0.004).up()],
    ));
    let teal = v3(0.16, 0.85, 1.0);
    // The great dish in the middle.
    dish(&mut m, v3(0.0, 0.0, -0.05), 0.33, 0.34, 34.0);
    m.add(solid(
        windows(0.06),
        [rod(0.165, 0.040, 0.006).up().at(0.0, 0.055, -0.05)],
    ));
    m.add(solid(
        light(teal.x * 1.8, teal.y * 1.8, teal.z * 1.8),
        [torus(0.168, 0.004).up().at(0.0, 0.100, -0.05)],
    ));
    // Antenna plates that stand like stones in a ring; more with each stage.
    let count = 6 + 3 * stage;
    m.add(
        solid(
            armour(0.07),
            [plate(
                &[
                    [0.50, 0.0],
                    [0.56, 0.0],
                    [0.60, 0.30],
                    [0.575, 0.40],
                    [0.545, 0.38],
                ],
                0.052,
                0.006,
            )],
        )
        .around_from(count, 1, 14.0),
    );
    m.add(
        solid(
            light(teal.x * 1.5, teal.y * 1.5, teal.z * 1.5),
            [block(0.0025, 0.130, 0.006, 0.0)
                .rz(-8.0)
                .at(0.519, 0.21, 0.0)],
        )
        .around_from(count, 1, 14.0),
    );
    m.add(
        solid(
            light(teal.x * 0.9, teal.y * 0.9, teal.z * 0.9),
            [block(0.13, 0.0012, 0.0025, 0.0).at(0.34, 0.017, 0.0)],
        )
        .around_from(count, 1, 14.0),
    );
    m.lamp(v3(0.10, 0.14, 0.32), 0.02, teal * 0.030).always();
    m.add(solid(
        armour(0.08).tinted(0.70, 0.71, 0.73),
        [
            block(0.13, 0.060, 0.085, 0.010).at(0.80, 0.062, 0.16),
            block(0.05, 0.020, 0.05, 0.005).at(0.76, 0.14, 0.16),
        ],
    ));
    door(&mut m, 0.84, 0.004, 0.247);
    m.add(solid(
        light(1.25, 0.98, 0.64),
        [block(0.05, 0.012, 0.002, 0.0).at(0.75, 0.085, 0.246)],
    ));
    rover(&mut m, v3(-0.36, 0.016, 0.66), -14.0);
    lamp_post(&mut m, 0.36, 0.62, 0.20, (-0.2, -1.0));
    moon_clutter(&mut m, 173);
    m
}

/// Two great horns; between them space is torn open.
pub fn jump_gate(stage: u32) -> Model {
    let mut m = on_moon();
    m.add(solid(
        concrete().tinted(0.33, 0.33, 0.34),
        [
            block(0.78, 0.022, 0.36, 0.006),
            block(0.40, 0.045, 0.20, 0.006),
        ],
    ));
    let c = v3(0.0, 0.52, 0.0);
    let violet = HYPERSPACE;
    // Two horns that lean towards each other and never meet; between their
    // tips space tears open like an eye that stands upright.
    for side in [-1.0, 1.0] {
        let horn = |by: f32| {
            [
                [0.74 + by, 0.02],
                [0.66 + by, 0.40],
                [0.50 + by, 0.76],
                [0.17, 1.12 + by],
                [0.24, 0.94],
                [0.38 - by, 0.68],
                [0.42 - by, 0.42],
                [0.34 - by, 0.02],
            ]
            .map(|p| [p[0] * side, p[1]])
        };
        m.add(solid(armour(0.10), [plate(&horn(0.0), 0.085, 0.016)]));
        m.add(solid(frame(0.06), [plate(&horn(0.022), 0.050, 0.010)]));
        // Bands on the horns; with each stage there are more.
        for k in 0..(stage + 1) {
            let t = 0.18 + 0.20 * k as f32;
            m.add(solid(
                amber(),
                [
                    plate(&horn(0.004), 0.089, 0.016),
                    block(0.6, 0.012, 0.3, 0.0)
                        .rz(side * (6.0 + 34.0 * t))
                        .at(side * 0.55, t, 0.0)
                        .keep(),
                ],
            ));
        }
        m.add(solid(
            light(violet.x * 3.0, violet.y * 3.0, violet.z * 3.0),
            [
                bar(
                    v3(side * 0.418, 0.42, 0.0),
                    v3(side * 0.378, 0.68, 0.0),
                    0.012,
                ),
                bar(
                    v3(side * 0.378, 0.68, 0.0),
                    v3(side * 0.238, 0.94, 0.0),
                    0.012,
                ),
                bar(
                    v3(side * 0.345, 0.06, 0.0),
                    v3(side * 0.418, 0.42, 0.0),
                    0.012,
                ),
            ],
        ));
        for (y, x) in [(0.30, 0.39), (0.56, 0.39), (0.84, 0.29)] {
            m.beam(
                v3(side * x, y, 0.0),
                v3(side * 0.12, c.y + (y - c.y) * 0.45, 0.0),
                (0.007, 0.012),
                violet,
            );
        }
    }
    // The tear: bright at its rim, dark within.
    m.add(solid(
        light(violet.x * 1.25, violet.y * 1.1, violet.z * 1.5).pattern(Pattern::Core),
        [egg(0.150, 0.360, 0.022).at(c.x, c.y, 0.0)],
    ));
    m.add(solid(
        glass().tinted(0.004, 0.002, 0.010).rough(0.10),
        [egg(0.088, 0.275, 0.048).at(c.x, c.y, 0.0)],
    ));
    m.lamp(v3(0.0, 0.55, 0.26), 0.05, violet * 0.10).always();
    m.lamp(v3(0.0, 0.55, -0.26), 0.05, violet * 0.08).always();
    // Feet that hold them upright.
    for side in [-1.0, 1.0] {
        m.add(solid(
            frame(0.08),
            [plate(
                &[[0.28, 0.02], [0.84, 0.02], [0.78, 0.15], [0.36, 0.15]]
                    .map(|p: [f32; 2]| [p[0] * side, p[1]]),
                0.150,
                0.012,
            )],
        ));
        pipes(
            &mut m,
            &[
                v3(side * 0.70, 0.05, 0.14),
                v3(side * 0.70, 0.05, 0.28),
                v3(side * 0.30, 0.05, 0.28),
            ],
            0.015,
            copper(),
        );
    }
    // Steps up to it with lamps at both sides.
    for k in 0..4 {
        let k = k as f32;
        m.add(solid(
            concrete().tinted(0.38, 0.38, 0.39),
            [block(0.15, 0.010, 0.030, 0.002).at(0.0, 0.050 - 0.011 * k, 0.215 + 0.030 * k)],
        ));
    }
    m.add(
        solid(
            light(violet.x * 1.8, violet.y * 1.8, violet.z * 1.8),
            [block(0.004, 0.014, 0.004, 0.001).at(0.19, 0.035, 0.24)],
        )
        .both()
        .row(1, 1.0, 0.0, 0.0),
    );
    if stage > 1 {
        m.add(solid(
            windows(0.07),
            [block(0.12, 0.075, 0.09, 0.008).at(-0.86, 0.075, 0.02)],
        ));
        door(&mut m, -0.82, 0.004, 0.111);
    }
    if stage > 2 {
        dish(&mut m, v3(0.92, 0.0, -0.06), 0.10, 0.18, 30.0);
    }
    rover(&mut m, v3(0.46, 0.0, 0.52), 160.0);
    lamp_post(&mut m, -0.44, 0.50, 0.20, (0.3, -1.0));
    moon_clutter(&mut m, 188);
    m
}

/// What HW1 shows while something is being built: posts, a pit, a crane.
pub fn site(stage: u32) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete().tinted(0.40, 0.38, 0.36),
        [
            block(0.62, 0.020, 0.40, 0.004),
            block(0.52, 0.030, 0.30, 0.0).at(0.0, 0.02, 0.0).cut(),
        ],
    ));
    super::industry::earth_heap(&mut m, -0.72, 0.30, 0.14);
    super::industry::earth_heap(&mut m, -0.60, 0.42, 0.10);
    let floors = stage;
    for floor in 0..floors {
        let y = 0.02 + 0.16 * floor as f32;
        for x in [-0.40, -0.13, 0.14, 0.40] {
            m.add(solid(amber(), [bar(v3(x, y, 0.20), v3(x, y + 0.16, 0.20), 0.009)]).both());
        }
        m.add(
            solid(
                amber(),
                [
                    bar(v3(-0.42, y + 0.16, 0.20), v3(0.42, y + 0.16, 0.20), 0.009),
                    bar(v3(-0.40, y + 0.16, 0.0), v3(-0.40, y + 0.16, 0.20), 0.009),
                    bar(v3(0.40, y + 0.16, 0.0), v3(0.40, y + 0.16, 0.20), 0.009),
                ],
            )
            .both(),
        );
        if floor + 1 < floors {
            m.add(solid(
                concrete().tinted(0.45, 0.45, 0.45),
                [block(0.42, 0.010, 0.21, 0.002).at(0.0, y + 0.172, 0.0)],
            ));
            m.add(solid(
                armour(0.10),
                [block(0.13, 0.066, 0.004, 0.001).at(-0.265, y + 0.080, 0.205)],
            ));
        }
    }
    // The crane: mast, arm, rope.
    let mast = v3(0.56, 0.0, -0.10);
    lattice(&mut m, mast, 0.085, 0.085, 0.92, amber());
    m.add(solid(
        amber(),
        [
            bar(v3(0.86, 0.92, -0.10), v3(-0.34, 0.92, -0.10), 0.010),
            bar(v3(0.56, 1.06, -0.10), v3(-0.20, 0.93, -0.10), 0.005),
            bar(v3(0.56, 1.06, -0.10), v3(0.84, 0.93, -0.10), 0.005),
            bar(v3(0.56, 0.92, -0.10), v3(0.56, 1.06, -0.10), 0.010),
        ],
    ));
    m.add(solid(
        concrete(),
        [block(0.050, 0.045, 0.035, 0.004).at(0.80, 0.875, -0.10)],
    ));
    m.add(solid(
        glass(),
        [block(0.030, 0.030, 0.026, 0.004).at(0.500, 0.865, -0.05)],
    ));
    let load = 0.36 + 0.10 * stage as f32;
    m.add(solid(
        graphite(),
        [bar(v3(-0.10, 0.91, -0.10), v3(-0.10, load, -0.10), 0.0022)],
    ));
    m.add(solid(
        steel(),
        [block(0.10, 0.008, 0.012, 0.002).at(-0.10, load, -0.10)],
    ));
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.009).at(0.56, 1.072, -0.10)],
    ));
    m.spot(
        v3(0.46, 0.84, -0.06),
        v3(-0.6, -1.0, 0.1),
        0.012,
        COLD * 0.45,
    );
    truck(&mut m, 0.30, 0.48, 10.0, stone().tinted(0.24, 0.15, 0.10));
    lamp_post(&mut m, -0.50, 0.46, 0.22, (0.4, -1.0));
    clutter(&mut m, 201, 16, 0.95, 1.9);
    m
}

/// The bridge crane of the shipyard alone.
pub fn crane() -> Model {
    let mut m = on_land();
    gantry(&mut m, 0.0, 0.0, 0.62);
    m
}

/// A tower crane alone.
pub fn mast_crane() -> Model {
    let mut m = on_land();
    lattice(&mut m, v3(0.20, 0.0, 0.0), 0.085, 0.085, 0.92, amber());
    m.add(solid(
        amber(),
        [
            bar(v3(0.52, 0.92, 0.0), v3(-0.62, 0.92, 0.0), 0.010),
            bar(v3(0.20, 1.06, 0.0), v3(-0.48, 0.93, 0.0), 0.005),
            bar(v3(0.20, 1.06, 0.0), v3(0.50, 0.93, 0.0), 0.005),
            bar(v3(0.20, 0.92, 0.0), v3(0.20, 1.06, 0.0), 0.010),
        ],
    ));
    m.add(solid(
        concrete(),
        [
            block(0.050, 0.045, 0.035, 0.004).at(0.46, 0.875, 0.0),
            block(0.10, 0.020, 0.10, 0.004).at(0.20, 0.0, 0.0),
        ],
    ));
    m.add(solid(
        glass(),
        [block(0.030, 0.030, 0.026, 0.004).at(0.140, 0.865, 0.05)],
    ));
    m.add(solid(
        graphite(),
        [bar(v3(-0.36, 0.91, 0.0), v3(-0.36, 0.42, 0.0), 0.0022)],
    ));
    m.add(solid(
        steel(),
        [block(0.09, 0.008, 0.012, 0.002).at(-0.36, 0.42, 0.0)],
    ));
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.009).at(0.20, 1.072, 0.0)],
    ));
    m.spot(
        v3(0.10, 0.84, 0.04),
        v3(-0.6, -1.0, 0.1),
        0.012,
        COLD * 0.45,
    );
    m
}

/// A hull without its slip: bare ribs, half plated, nearly done.
pub fn unfinished(stage: u32) -> Model {
    let mut m = on_land();
    let line = [
        section(-0.60, 0.0, 0.095, 0.125, 0.45),
        section(-0.20, 0.0, 0.125, 0.150, 0.45),
        section(0.30, 0.0, 0.100, 0.120, 0.55),
        section(0.70, -0.02, 0.030, 0.035, 0.80),
    ];
    let y = 0.215;
    let thin = |by: f32| {
        faceted(&line.map(|s| section(s.x, s.y, s.half_height - by, s.half_width - by, s.round)))
            .at(0.0, y, 0.0)
    };
    if stage > 1 {
        let end = if stage == 2 { -0.02 } else { 0.42 };
        m.add(solid(
            armour(0.075),
            [
                thin(0.0),
                thin(0.010).cut(),
                plate(
                    &[
                        [end + 0.05, -0.5],
                        [2.0, -0.5],
                        [2.0, 0.9],
                        [end - 0.05, 0.9],
                    ],
                    1.0,
                    0.0,
                )
                .cut(),
            ],
        ));
    }
    if stage > 2 {
        m.add(solid(
            windows(0.045),
            [block(0.10, 0.040, 0.055, 0.004).at(-0.24, y + 0.150, 0.0)],
        ));
        m.add(solid(
            amber(),
            [block(0.108, 0.006, 0.060, 0.002).at(-0.24, y + 0.194, 0.0)],
        ));
    }
    m.add(solid(
        frame(0.05),
        [
            thin(0.004),
            thin(0.018).cut(),
            crate::shape::slices(0.045, 0.008).keep(),
        ],
    ));
    m.add(solid(
        steel(),
        [
            bar(v3(-0.58, y - 0.10, 0.0), v3(0.68, y - 0.045, 0.0), 0.010),
            bar(v3(-0.58, y + 0.09, 0.0), v3(0.68, y + 0.005, 0.0), 0.006),
        ],
    ));
    m.add(
        solid(
            graphite(),
            [block(0.018, 0.050, 0.07, 0.003).at(-0.48, 0.045, 0.0)],
        )
        .row(7, 0.16, 0.0, 0.0),
    );
    m.add(solid(
        steel().tinted(0.4, 0.38, 0.37),
        [
            cone(0.055, 0.035, 0.05, 0.004).at(-0.64, y, -0.055),
            cone(0.055, 0.035, 0.05, 0.004).at(-0.64, y, 0.055),
        ],
    ));
    m
}

/// The slip of the shipyard, seen from the ground; with a hull on it or free.
pub fn slip(busy: bool) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete(),
        [
            block(0.86, 0.030, 0.42, 0.005),
            block(0.72, 0.030, 0.18, 0.003).at(0.0, 0.030, 0.0).cut(),
        ],
    ));
    m.add(
        solid(
            hazard(),
            [block(0.72, 0.002, 0.012, 0.0).at(0.0, 0.031, 0.20)],
        )
        .row(2, 0.0, 0.0, -0.40),
    );
    m.add(
        solid(
            graphite(),
            [block(0.018, 0.045, 0.07, 0.003).at(-0.48, 0.045, 0.0)],
        )
        .row(7, 0.16, 0.0, 0.0),
    );
    if busy {
        let line = [
            section(-0.60, 0.0, 0.095, 0.125, 0.45),
            section(-0.20, 0.0, 0.125, 0.150, 0.45),
            section(0.30, 0.0, 0.100, 0.120, 0.55),
            section(0.70, -0.02, 0.030, 0.035, 0.80),
        ];
        let thin = |by: f32| {
            line.map(|s| section(s.x, s.y, s.half_height - by, s.half_width - by, s.round))
        };
        m.add(solid(
            armour(0.075),
            [
                faceted(&line).at(0.0, 0.205, 0.0),
                faceted(&thin(0.010)).at(0.0, 0.205, 0.0).cut(),
                plate(
                    &[[0.08, -0.5], [2.0, -0.5], [2.0, 0.6], [-0.04, 0.6]],
                    1.0,
                    0.0,
                )
                .cut(),
            ],
        ));
        m.add(solid(
            frame(0.05),
            [
                faceted(&thin(0.004)).at(0.0, 0.205, 0.0),
                faceted(&thin(0.018)).at(0.0, 0.205, 0.0).cut(),
                crate::shape::slices(0.045, 0.008).keep(),
            ],
        ));
        m.add(solid(
            steel(),
            [bar(v3(-0.4, 0.095, 0.0), v3(0.68, 0.160, 0.0), 0.010)],
        ));
        let spark = v3(0.10, 0.30, 0.10);
        m.add(solid(
            light(9.0, 11.0, 13.0),
            [ball(0.006).at(spark.x, spark.y, spark.z)],
        ));
        m.lamp(
            spark + v3(0.01, 0.015, 0.03),
            0.008,
            v3(0.65, 0.82, 1.0) * 0.045,
        )
        .always();
    }
    gantry(&mut m, -0.40, 0.0, 0.62);
    gantry(&mut m, 0.38, 0.0, 0.56);
    m
}
