//! Defences in their positions, with earth walls, crews and ammunition.

use super::buildings::on_land;
use super::kit::{clutter, lamp_post, pipes, truck, COLD, WARM};
use crate::material::{
    amber, armour, concrete, copper, frame, glass, graphite, hazard, light, steel, windows,
    Pattern, HYPERSPACE, IMPULSE,
};
use crate::math::{sin_cos, v3, V3};
use crate::render::{Model, Shell};
use crate::shape::{
    ball, bar, block, cone, dome, faceted, hull, pipe, plate, rod, section, solid, solid_of, torus,
    Part,
};

/// Turns parts that were made about the origin with their muzzle along x.
#[derive(Clone, Copy)]
struct Aim {
    at: V3,
    /// Degrees up and about.
    up: f32,
    turn: f32,
}

impl Aim {
    fn part(self, part: Part, x: f32, y: f32, z: f32) -> Part {
        let p = self.place(x, y, z);
        part.rz(self.up).ry(self.turn).at(p.x, p.y, p.z)
    }
    fn place(self, x: f32, y: f32, z: f32) -> V3 {
        let r = std::f32::consts::PI / 180.0;
        let (s, c) = sin_cos(self.up * r);
        let (x, y) = (x * c - y * s, x * s + y * c);
        let (s, c) = sin_cos(self.turn * r);
        self.at + v3(x * c + z * s, y, z * c - x * s)
    }
}

/// A round position: slab, low wall of concrete blocks with a gap, lamps.
fn position(m: &mut Model, radius: f32) {
    m.add(solid(concrete(), [rod(radius, 0.020, 0.005).up()]));
    m.add(
        solid(
            concrete().tinted(0.42, 0.42, 0.41),
            [plate(
                &[[-0.050, 0.0], [0.050, 0.0], [0.022, 0.085], [-0.022, 0.085]],
                radius * 0.155,
                0.004,
            )
            .at(radius * 0.93, 0.015, 0.0)],
        )
        .around_from(17, 1, 12.0),
    );
    m.add(
        solid(
            hazard(),
            [block(0.0235, 0.004, radius * 0.150, 0.001).at(radius * 0.93, 0.100, 0.0)],
        )
        .around_from(17, 1, 12.0),
    );
    lamp_post(m, -radius * 0.72, radius * 0.80, 0.22, (0.6, -1.0));
    lamp_post(m, radius * 0.86, radius * 0.62, 0.22, (-0.8, -0.8));
}

/// A generator with a cable to the gun.
fn generator(m: &mut Model, x: f32, z: f32, colour: V3) {
    m.add(solid(
        frame(0.05).pattern(Pattern::Ribs(0.020)),
        [block(0.090, 0.055, 0.050, 0.006).at(x, 0.075, z)],
    ));
    m.add(solid(
        amber(),
        [block(0.094, 0.006, 0.054, 0.002).at(x, 0.134, z)],
    ));
    m.add(solid(
        light(colour.x * 2.4, colour.y * 2.4, colour.z * 2.4),
        [block(0.026, 0.008, 0.002, 0.0).at(x + 0.040, 0.100, z + 0.051)],
    ));
    m.lamp(v3(x + 0.04, 0.10, z + 0.12), 0.01, colour * 0.006)
        .always();
}

/// Six tubes on a turning cradle, two of them already empty.
pub fn rocket_launcher() -> Model {
    let mut m = on_land();
    position(&mut m, 0.72);
    m.add(solid(
        frame(0.07),
        [
            rod(0.26, 0.030, 0.006).up().at(0.0, 0.050, 0.0),
            cone(0.17, 0.12, 0.085, 0.005).up().at(0.0, 0.165, 0.0),
        ],
    ));
    let aim = Aim {
        at: v3(-0.02, 0.44, 0.0),
        up: 36.0,
        turn: -38.0,
    };
    m.add(solid(
        armour(0.08),
        [plate(
            &[[-0.13, 0.20], [0.13, 0.20], [0.075, 0.50], [-0.075, 0.50]],
            0.018,
            0.006,
        )
        .ry(-38.0)
        .at(0.122, 0.0, 0.156)],
    ));
    m.add(solid(
        armour(0.08),
        [plate(
            &[[-0.13, 0.20], [0.13, 0.20], [0.075, 0.50], [-0.075, 0.50]],
            0.018,
            0.006,
        )
        .ry(-38.0)
        .at(-0.122, 0.0, -0.156)],
    ));
    m.add(solid(
        armour(0.10),
        [aim.part(block(0.33, 0.125, 0.175, 0.012), 0.0, 0.0, 0.0)],
    ));
    m.add(solid(
        amber(),
        [aim.part(block(0.018, 0.129, 0.179, 0.012), 0.24, 0.0, 0.0)],
    ));
    for (k, (y, z)) in [
        (0.060, -0.115),
        (0.060, 0.0),
        (0.060, 0.115),
        (-0.060, -0.115),
        (-0.060, 0.0),
        (-0.060, 0.115),
    ]
    .into_iter()
    .enumerate()
    {
        m.add(solid(
            graphite(),
            [
                aim.part(pipe(0.052, 0.008, 0.030, 0.002), 0.340, y, z),
                aim.part(rod(0.044, 0.012, 0.0), 0.330, y, z),
            ],
        ));
        if k % 5 != 2 {
            m.add(solid(
                amber().tinted(0.62, 0.055, 0.035).rough(0.35),
                [aim.part(
                    hull(&[
                        section(-0.06, 0.0, 0.040, 0.040, 1.0),
                        section(0.02, 0.0, 0.038, 0.038, 1.0),
                        section(0.075, 0.0, 0.016, 0.016, 1.0),
                        section(0.090, 0.0, 0.003, 0.003, 1.0),
                    ]),
                    0.345,
                    y,
                    z,
                )],
            ));
        }
    }
    // Reloads on a rack.
    for k in 0..4 {
        let (x, y) = (
            0.46 + 0.045 * (k % 2) as f32,
            0.055 + 0.075 * (k / 2) as f32,
        );
        m.add(solid(
            armour(0.05).tinted(0.62, 0.63, 0.62),
            [rod(0.030, 0.13, 0.004)
                .ry(90.0)
                .at(x + 0.04 * (k % 2) as f32, y, 0.22)],
        ));
        m.add(solid(
            amber().tinted(0.62, 0.055, 0.035),
            [cone(0.030, 0.006, 0.030, 0.002)
                .ry(-90.0)
                .at(x + 0.04 * (k % 2) as f32, y, 0.38)],
        ));
    }
    generator(&mut m, -0.46, 0.30, v3(0.3, 1.0, 0.4));
    truck(&mut m, 0.30, 0.86, 8.0, frame(0.05));
    clutter(&mut m, 301, 18, 1.02, 1.5);
    m
}

/// Slim double barrel with a glass eye: a quick, cheap ray.
pub fn light_laser() -> Model {
    let mut m = on_land();
    position(&mut m, 0.72);
    let red = v3(1.0, 0.12, 0.07);
    m.add(solid(
        frame(0.07),
        [
            cone(0.22, 0.15, 0.055, 0.005).up().at(0.0, 0.070, 0.0),
            rod(0.105, 0.11, 0.004).up().at(0.0, 0.230, 0.0),
        ],
    ));
    let aim = Aim {
        at: v3(0.0, 0.46, 0.0),
        up: 24.0,
        turn: -34.0,
    };
    m.add(solid(
        armour(0.08),
        [
            aim.part(
                faceted(&[
                    section(-0.24, 0.0, 0.075, 0.105, 0.35),
                    section(-0.05, 0.0, 0.115, 0.140, 0.35),
                    section(0.16, 0.0, 0.070, 0.095, 0.35),
                ]),
                0.0,
                0.0,
                0.0,
            ),
            aim.part(block(0.06, 0.02, 0.05, 0.004), -0.10, 0.118, 0.0)
                .cut(),
        ],
    ));
    for z in [-0.048, 0.048] {
        m.add(solid(
            steel(),
            [
                aim.part(rod(0.022, 0.20, 0.003), 0.34, 0.0, z),
                aim.part(rod(0.032, 0.030, 0.004), 0.52, 0.0, z),
            ],
        ));
        m.add(solid_of(
            copper(),
            (0..4)
                .map(|k| aim.part(torus(0.026, 0.006), 0.22 + 0.055 * k as f32, 0.0, z))
                .collect(),
        ));
        m.add(solid(
            light(red.x * 5.0, red.y * 5.0, red.z * 5.0),
            [aim.part(rod(0.020, 0.004, 0.0), 0.553, 0.0, z)],
        ));
    }
    m.lamp(aim.place(0.62, 0.0, 0.0), 0.01, red * 0.018)
        .always();
    m.add(solid(
        glass(),
        [aim.part(rod(0.034, 0.050, 0.004), 0.03, 0.130, 0.0)],
    ));
    generator(&mut m, -0.40, 0.26, red);
    pipes(
        &mut m,
        &[v3(-0.36, 0.035, 0.22), v3(-0.14, 0.035, 0.10)],
        0.012,
        graphite(),
    );
    truck(&mut m, -0.34, 0.88, 172.0, frame(0.05));
    clutter(&mut m, 311, 18, 1.02, 1.5);
    m
}

/// A squat turret with one thick lens tube and great cooling fins.
pub fn heavy_laser() -> Model {
    let mut m = on_land();
    position(&mut m, 0.78);
    let red = v3(1.0, 0.16, 0.05);
    m.add(solid(
        frame(0.09),
        [
            rod(0.36, 0.045, 0.008).up().at(0.0, 0.060, 0.0),
            cone(0.30, 0.25, 0.050, 0.006).up().at(0.0, 0.150, 0.0),
        ],
    ));
    let aim = Aim {
        at: v3(0.0, 0.40, 0.0),
        up: 18.0,
        turn: -34.0,
    };
    let level = Aim { up: 0.0, ..aim };
    m.add(solid(
        armour(0.11),
        [
            level.part(
                faceted(&[
                    section(-0.34, -0.02, 0.150, 0.180, 0.25),
                    section(-0.06, -0.02, 0.190, 0.270, 0.25),
                    section(0.20, -0.04, 0.130, 0.190, 0.25),
                ]),
                0.0,
                0.0,
                0.0,
            ),
            aim.part(block(0.30, 0.095, 0.075, 0.010), 0.20, 0.03, 0.0)
                .cut(),
        ],
    ));
    m.add(solid(
        steel().rough(0.33),
        [
            aim.part(rod(0.080, 0.28, 0.006), 0.32, 0.03, 0.0),
            aim.part(cone(0.085, 0.115, 0.045, 0.005), 0.64, 0.03, 0.0),
            aim.part(rod(0.095, 0.05, 0.0), 0.69, 0.03, 0.0).cut(),
        ],
    ));
    m.add(solid_of(
        graphite(),
        (0..6)
            .map(|k| aim.part(rod(0.108, 0.007, 0.002), 0.26 + 0.050 * k as f32, 0.03, 0.0))
            .collect(),
    ));
    m.add(solid(
        light(red.x * 4.0, red.y * 4.0, red.z * 4.0).pattern(Pattern::Core),
        [aim.part(rod(0.094, 0.006, 0.0), 0.650, 0.03, 0.0)],
    ));
    m.lamp(aim.place(0.78, 0.03, 0.0), 0.02, red * 0.045)
        .always();
    // Fins that carry the heat away, glowing at their feet.
    m.add(solid_of(
        frame(0.04),
        (0..7)
            .map(|k| {
                level.part(
                    block(0.006, 0.105, 0.130, 0.002),
                    -0.36 - 0.030 * k as f32,
                    0.04,
                    0.0,
                )
            })
            .collect(),
    ));
    m.add(solid(
        light(1.6, 0.34, 0.06),
        [level.part(block(0.10, 0.030, 0.100, 0.0), -0.45, 0.02, 0.0)],
    ));
    m.add(solid(
        windows(0.05),
        [level.part(block(0.055, 0.034, 0.060, 0.004), -0.08, 0.200, 0.0)],
    ));
    generator(&mut m, -0.50, 0.28, red);
    generator(&mut m, 0.46, 0.34, red);
    truck(&mut m, 0.10, 0.92, 4.0, frame(0.05));
    clutter(&mut m, 323, 18, 1.05, 1.5);
    m
}

/// Two long rails; copper coils hurl a slug between them.
pub fn gauss_cannon() -> Model {
    let mut m = on_land();
    position(&mut m, 0.76);
    let blue = IMPULSE;
    m.add(solid(
        frame(0.08),
        [
            rod(0.30, 0.040, 0.007).up().at(0.0, 0.055, 0.0),
            rod(0.20, 0.050, 0.005).up().at(0.0, 0.140, 0.0),
        ],
    ));
    let aim = Aim {
        at: v3(-0.05, 0.42, 0.0),
        up: 27.0,
        turn: -32.0,
    };
    let level = Aim { up: 0.0, ..aim };
    for z in [-0.135, 0.135] {
        m.add(solid(
            armour(0.08),
            [level.part(
                plate(
                    &[
                        [-0.17, -0.25],
                        [0.15, -0.25],
                        [0.085, 0.045],
                        [-0.075, 0.065],
                    ],
                    0.030,
                    0.008,
                ),
                0.0,
                0.0,
                z,
            )],
        ));
    }
    m.add(solid(
        armour(0.09),
        [aim.part(
            faceted(&[
                section(-0.36, 0.0, 0.080, 0.080, 0.3),
                section(-0.24, 0.0, 0.110, 0.100, 0.3),
                section(0.06, 0.0, 0.100, 0.095, 0.3),
            ]),
            0.0,
            0.0,
            0.0,
        )],
    ));
    for y in [-0.052, 0.052] {
        m.add(solid(
            steel(),
            [aim.part(block(0.44, 0.017, 0.030, 0.004), 0.46, y, 0.0)],
        ));
    }
    m.add(solid_of(
        copper(),
        (0..7)
            .map(|k| aim.part(torus(0.082, 0.017), 0.12 + 0.105 * k as f32, 0.0, 0.0))
            .collect(),
    ));
    m.add(solid_of(
        graphite(),
        (0..7)
            .map(|k| {
                aim.part(
                    block(0.022, 0.012, 0.105, 0.003),
                    0.12 + 0.105 * k as f32,
                    -0.088,
                    0.0,
                )
            })
            .collect(),
    ));
    m.add(solid(
        light(blue.x * 3.2, blue.y * 3.2, blue.z * 3.2),
        [aim.part(rod(0.012, 0.40, 0.0), 0.46, 0.0, 0.0)],
    ));
    m.lamp(aim.place(0.50, 0.17, 0.10), 0.02, blue * 0.030)
        .always();
    m.add(solid(
        graphite(),
        [
            bar(
                level.place(0.13, -0.22, 0.0),
                aim.place(0.05, -0.10, 0.0),
                0.022,
            ),
            bar(
                level.place(-0.15, -0.22, 0.0),
                aim.place(-0.26, -0.10, 0.0),
                0.022,
            ),
        ],
    ));
    // Slugs that wait.
    for k in 0..5 {
        m.add(solid(
            steel().tinted(0.55, 0.50, 0.46),
            [hull(&[
                section(0.0, 0.0, 0.026, 0.026, 1.0),
                section(0.085, 0.0, 0.026, 0.026, 1.0),
                section(0.125, 0.0, 0.004, 0.004, 1.0),
            ])
            .up()
            .at(0.40 + 0.062 * k as f32, 0.020, 0.36 - 0.02 * k as f32)],
        ));
    }
    generator(&mut m, -0.48, 0.26, blue);
    pipes(
        &mut m,
        &[v3(-0.42, 0.035, 0.22), v3(-0.18, 0.035, 0.10)],
        0.014,
        copper(),
    );
    truck(&mut m, -0.10, 0.92, 184.0, steel().rough(0.4));
    clutter(&mut m, 337, 18, 1.04, 1.5);
    m
}

/// Three prongs about a hovering ball of charged gas.
pub fn ion_cannon() -> Model {
    let mut m = on_land();
    position(&mut m, 0.74);
    let blue = v3(0.18, 0.66, 1.0);
    m.add(solid(
        frame(0.08),
        [
            cone(0.32, 0.24, 0.060, 0.006).up().at(0.0, 0.075, 0.0),
            rod(0.13, 0.085, 0.004).up().at(0.0, 0.200, 0.0),
        ],
    ));
    m.add(solid(steel(), [torus(0.135, 0.012).up().at(0.0, 0.165, 0.0)]).row(3, 0.0, 0.040, 0.0));
    let aim = Aim {
        at: v3(0.0, 0.42, 0.0),
        up: 34.0,
        turn: -36.0,
    };
    m.add(solid(
        armour(0.09),
        [
            aim.part(ball(0.165), -0.02, 0.0, 0.0),
            aim.part(cone(0.165, 0.110, 0.050, 0.006), 0.10, 0.0, 0.0),
            aim.part(rod(0.075, 0.06, 0.0), 0.17, 0.0, 0.0).cut(),
        ],
    ));
    m.add(solid(
        amber(),
        [aim.part(torus(0.166, 0.008), -0.02, 0.0, 0.0)],
    ));
    for k in 0..3 {
        let (s, c) = sin_cos((k as f32 + 0.25) * std::f32::consts::TAU / 3.0);
        let at = |x: f32, r: f32| aim.place(x, r * s, r * c);
        m.add(solid(
            steel(),
            [
                bar(at(0.08, 0.115), at(0.26, 0.200), 0.026),
                bar(at(0.26, 0.200), at(0.50, 0.180), 0.021).blend(0.01),
                bar(at(0.50, 0.180), at(0.64, 0.080), 0.014).blend(0.01),
            ],
        ));
        let tip = at(0.645, 0.076);
        m.add(solid(
            light(blue.x * 5.0, blue.y * 5.0, blue.z * 5.0),
            [ball(0.016).at(tip.x, tip.y, tip.z)],
        ));
        m.beam(tip, aim.place(0.42, 0.0, 0.0), (0.006, 0.010), blue);
    }
    m.add(solid(
        light(blue.x * 2.6, blue.y * 2.6, blue.z * 2.8).pattern(Pattern::Core),
        [aim.part(ball(0.072), 0.40, 0.0, 0.0)],
    ));
    m.lamp(aim.place(0.40, 0.0, 0.0), 0.075, blue * 0.075)
        .always();
    generator(&mut m, -0.44, 0.28, blue);
    generator(&mut m, 0.40, 0.38, blue);
    truck(&mut m, 0.30, 0.90, 188.0, frame(0.05));
    clutter(&mut m, 349, 18, 1.04, 1.5);
    m
}

/// The mightiest: a ribbed ball chamber full of green fire and a wide mouth.
pub fn plasma_turret() -> Model {
    let mut m = on_land();
    position(&mut m, 0.84);
    let green = v3(0.26, 1.0, 0.36);
    m.add(solid(
        frame(0.10),
        [
            rod(0.42, 0.055, 0.010).up().at(0.0, 0.070, 0.0),
            cone(0.36, 0.30, 0.055, 0.008).up().at(0.0, 0.180, 0.0),
        ],
    ));
    m.add(
        solid(
            light(green.x * 1.8, green.y * 1.8, green.z * 1.8),
            [block(0.003, 0.012, 0.030, 0.0).at(0.421, 0.080, 0.0)],
        )
        .around(16, 1),
    );
    let aim = Aim {
        at: v3(-0.06, 0.52, 0.0),
        up: 20.0,
        turn: -32.0,
    };
    let level = Aim { up: 0.0, ..aim };
    for z in [-0.29, 0.29] {
        m.add(solid(
            armour(0.10),
            [level.part(
                plate(
                    &[
                        [-0.22, -0.30],
                        [0.20, -0.30],
                        [0.13, 0.05],
                        [0.0, 0.13],
                        [-0.13, 0.05],
                    ],
                    0.045,
                    0.012,
                ),
                0.0,
                0.0,
                z,
            )],
        ));
        m.add(solid(
            amber(),
            [level.part(rod(0.070, 0.050, 0.004).ry(90.0), 0.0, 0.0, z)],
        ));
    }
    // The chamber: fire that shows between eight ribs.
    m.add(solid(
        light(green.x * 2.6, green.y * 2.6, green.z * 2.6).pattern(Pattern::Core),
        [aim.part(ball(0.190), 0.0, 0.0, 0.0)],
    ));
    let mut ribs = Vec::new();
    for k in 0..8 {
        let (s, c) = sin_cos(k as f32 * std::f32::consts::TAU / 8.0);
        for step in 0..6 {
            let at = |step: i32| {
                let (y, x) = sin_cos((step as f32 - 3.0) * 0.36);
                aim.place(y * 0.222, x * 0.222 * s, x * 0.222 * c)
            };
            ribs.push(bar(at(step), at(step + 1), 0.020));
        }
    }
    m.add(solid_of(armour(0.05), ribs));
    m.add(solid(
        armour(0.09),
        [
            aim.part(cone(0.130, 0.170, 0.060, 0.008), -0.24, 0.0, 0.0),
            aim.part(cone(0.165, 0.130, 0.10, 0.008), 0.28, 0.0, 0.0),
            aim.part(cone(0.130, 0.185, 0.120, 0.008), 0.50, 0.0, 0.0),
            aim.part(cone(0.085, 0.155, 0.130, 0.0), 0.515, 0.0, 0.0)
                .cut(),
        ],
    ));
    m.add(solid_of(
        copper(),
        (0..3)
            .map(|k| aim.part(torus(0.150, 0.018), 0.22 + 0.060 * k as f32, 0.0, 0.0))
            .collect(),
    ));
    m.add(solid(
        light(green.x * 4.0, green.y * 4.0, green.z * 4.0).pattern(Pattern::Core),
        [aim.part(rod(0.098, 0.010, 0.0), 0.44, 0.0, 0.0)],
    ));
    m.lamp(aim.place(0.70, 0.0, 0.0), 0.05, green * 0.085)
        .always();
    m.lamp(aim.place(0.0, 0.31, 0.12), 0.05, green * 0.040)
        .always();
    for z in [-0.14, 0.14] {
        pipes(
            &mut m,
            &[
                level.place(-0.44, -0.44, z * 2.2),
                level.place(-0.44, -0.10, z * 2.2),
                aim.place(-0.27, 0.0, z * 0.6),
            ],
            0.022,
            steel(),
        );
    }
    generator(&mut m, -0.56, 0.36, green);
    generator(&mut m, 0.52, 0.44, green);
    truck(&mut m, 0.04, 0.98, 2.0, frame(0.05));
    clutter(&mut m, 361, 18, 1.08, 1.5);
    m
}

/// A half ball of light over what it guards, with its projectors on the edge.
fn shield(large: bool) -> Model {
    let mut m = on_land();
    let r = if large { 0.88 } else { 0.62 };
    let colour = if large {
        v3(0.52, 0.38, 1.0)
    } else {
        v3(0.20, 0.66, 1.0)
    };
    m.add(solid(
        concrete(),
        [
            pipe(r + 0.02, 0.095, 0.022, 0.005).up(),
            rod(r * 0.42, 0.016, 0.004).up(),
        ],
    ));
    let count = if large { 12 } else { 8 };
    m.add(
        solid(
            armour(0.06),
            [plate(
                &[
                    [0.055, 0.0],
                    [-0.050, 0.0],
                    [-0.062, 0.15],
                    [-0.030, 0.17],
                    [0.020, 0.09],
                ],
                0.042,
                0.008,
            )
            .at(r + 0.02, 0.015, 0.0)],
        )
        .around_from(count, 1, 11.0),
    );
    m.add(
        solid(
            light(colour.x * 4.0, colour.y * 4.0, colour.z * 4.0),
            [ball(0.020).at(r - 0.028, 0.188, 0.0)],
        )
        .around_from(count, 1, 11.0),
    );
    m.add(solid(
        light(colour.x * 1.6, colour.y * 1.6, colour.z * 1.6),
        [torus(r - 0.055, 0.005).up().at(0.0, 0.026, 0.0)],
    ));
    m.shells.push(Shell {
        middle: v3(0.0, 0.015, 0.0),
        radius: r,
        colour,
        floor: 0.015,
        strength: if large { 1.0 } else { 0.85 },
    });
    // The heart of it: a coil that feeds the projectors.
    let high = if large { 0.30 } else { 0.20 };
    m.add(solid(
        frame(0.06),
        [
            cone(high * 0.62, high * 0.34, high * 0.24, 0.005)
                .up()
                .at(0.0, high * 0.26, 0.0),
            rod(high * 0.16, high * 0.62, 0.003)
                .up()
                .at(0.0, high * 0.7, 0.0),
        ],
    ));
    m.add(
        solid(
            copper(),
            [torus(high * 0.24, high * 0.055)
                .up()
                .at(0.0, high * 0.60, 0.0)],
        )
        .row(4, 0.0, high * 0.17, 0.0),
    );
    m.add(solid(
        light(colour.x * 4.0, colour.y * 4.0, colour.z * 4.0),
        [ball(high * 0.17).at(0.0, high * 1.42, 0.0)],
    ));
    m.lamp(
        v3(0.0, high * 1.42, 0.0),
        high * 0.18,
        colour * (0.05 + 0.09 * high),
    )
    .always();
    m.add(
        solid(
            graphite(),
            [bar(
                v3(high * 0.5, 0.022, 0.0),
                v3(r - 0.08, 0.022, 0.0),
                0.010,
            )],
        )
        .around_from(count / 2, 1, 11.0),
    );
    // Houses and tanks it protects.
    let homes: &[(f32, f32, f32)] = if large {
        &[
            (-0.44, 0.24, 0.085),
            (0.46, 0.20, 0.080),
            (0.30, -0.42, 0.095),
            (-0.34, -0.40, 0.090),
        ]
    } else {
        &[(-0.30, 0.18, 0.055), (0.32, -0.14, 0.060)]
    };
    for &(x, z, size) in homes {
        m.add(solid(
            windows(0.05),
            [block(size, size * 0.72, size * 0.75, 0.004).at(x, size * 0.72, z)],
        ));
        m.add(solid(
            frame(0.04),
            [block(size + 0.004, 0.005, size * 0.75 + 0.004, 0.001).at(x, size * 1.45, z)],
        ));
        m.lamp(v3(x, size * 0.8, z + size + 0.04), 0.01, WARM * 0.006);
    }
    m.add(solid(armour(0.06), [dome(0.05).at(0.10, 0.016, 0.34 * r)]));
    m.spot(
        v3(-0.10, 0.20, r * 0.60),
        v3(0.1, -1.0, 0.0),
        0.01,
        COLD * 0.02,
    );
    clutter(&mut m, 373, 16, 1.10, 1.5);
    m
}

pub fn small_shield_dome() -> Model {
    shield(false)
}

pub fn large_shield_dome() -> Model {
    shield(true)
}

/// Pieces that ships leave behind. `which` is 1 to 4.
pub fn wreck_of_metal(which: u32) -> Model {
    let mut m = Model::default();
    let burnt = armour(0.14).tinted(0.30, 0.31, 0.33).rough(0.55);
    match which {
        1 => {
            m.add(solid(
                burnt,
                [plate(
                    &[
                        [-0.9, -0.3],
                        [-0.3, -0.55],
                        [0.2, -0.35],
                        [0.95, -0.5],
                        [0.6, 0.1],
                        [0.85, 0.4],
                        [0.1, 0.35],
                        [-0.5, 0.6],
                    ],
                    0.05,
                    0.01,
                )
                .rx(35.0)
                .ry(20.0)],
            ));
            m.add(solid(
                steel(),
                [
                    bar(v3(-0.6, -0.1, 0.2), v3(0.7, 0.2, 0.1), 0.035),
                    bar(v3(-0.2, -0.3, 0.2), v3(0.1, 0.4, 0.15), 0.028),
                ],
            ));
        }
        2 => {
            m.add(solid(
                burnt,
                [
                    pipe(0.5, 0.07, 0.62, 0.01).rz(24.0).ry(30.0),
                    block(0.9, 0.5, 0.9, 0.0).rz(-14.0).at(0.1, 0.55, 0.1).cut(),
                    ball(0.4).at(0.75, 0.1, 0.4).cut(),
                ],
            ));
            m.add(solid(copper(), [torus(0.44, 0.03).rz(24.0).ry(30.0)]));
        }
        3 => {
            m.add(solid(
                steel().tinted(0.4, 0.4, 0.42).rough(0.45),
                [
                    bar(v3(-0.9, -0.3, 0.0), v3(0.8, 0.35, 0.2), 0.055),
                    bar(v3(-0.8, 0.1, 0.0), v3(0.9, 0.05, -0.1), 0.045),
                    bar(v3(-0.5, -0.2, 0.0), v3(-0.45, 0.08, 0.0), 0.035),
                    bar(v3(0.0, 0.05, 0.1), v3(0.1, 0.08, -0.05), 0.035),
                    bar(v3(0.45, 0.22, 0.15), v3(0.35, -0.35, 0.3), 0.04),
                ],
            ));
            m.add(solid(
                burnt,
                [plate(
                    &[[-0.3, -0.2], [0.3, -0.25], [0.2, 0.2], [-0.2, 0.3]],
                    0.03,
                    0.005,
                )
                .rx(60.0)
                .at(0.35, -0.32, 0.3)],
            ));
        }
        _ => {
            m.add(solid(
                burnt,
                [
                    cone(0.55, 0.32, 0.45, 0.02).rz(-30.0).ry(-40.0),
                    cone(0.48, 0.25, 0.5, 0.0).rz(-30.0).ry(-40.0).cut(),
                    block(0.5, 0.3, 0.5, 0.0).rz(25.0).at(-0.3, 0.5, 0.2).cut(),
                ],
            ));
            m.add(solid(
                amber().tinted(0.45, 0.20, 0.05),
                [torus(0.42, 0.035).rz(-30.0).ry(-40.0)],
            ));
        }
    }
    m
}

/// Splinters of crystal cargo.
pub fn wreck_of_crystal(which: u32) -> Model {
    use crate::material::glass;
    use crate::shape::crystal;
    let mut m = Model::default();
    let clear = crate::material::Material {
        pattern: Pattern::Clear,
        glow: v3(0.004, 0.03, 0.10),
        ..glass().tinted(0.12, 0.46, 0.95).rough(0.06)
    };
    let k = which as f32;
    m.add(solid(
        clear,
        [
            crystal(0.34, 0.45, 0.42, 6)
                .rz(20.0 + 50.0 * k)
                .ry(30.0 * k),
            block(0.6, 0.6, 0.6, 0.0)
                .rz(70.0 * k)
                .rx(20.0 * k)
                .at(0.55, 0.45, 0.2)
                .cut(),
        ],
    ));
    m.add(solid(
        clear,
        [crystal(0.13, 0.16, 0.2, 6)
            .rz(-40.0 * k)
            .ry(20.0)
            .at(-0.55, 0.42 - 0.2 * k, 0.1)],
    ));
    m.add(solid(
        clear,
        [crystal(0.09, 0.10, 0.12, 6)
            .rz(35.0 * k)
            .at(0.55, -0.45, 0.1 * k)],
    ));
    m
}

/// Frozen drops of deuterium.
pub fn wreck_of_deuterium(which: u32) -> Model {
    let mut m = Model::default();
    let k = which as f32;
    let frozen = crate::material::Material {
        pattern: Pattern::Clear,
        glow: v3(0.004, 0.09, 0.05),
        ..glass().tinted(0.18, 0.92, 0.62).rough(0.08)
    };
    for (index, (x, y, z, r)) in [
        (0.0, 0.0, 0.0, 0.48),
        (0.52, 0.34, 0.1, 0.20),
        (-0.55, 0.22, -0.1, 0.24),
        (-0.25, -0.58, 0.1, 0.15),
    ]
    .into_iter()
    .enumerate()
    {
        let (s, c) = sin_cos(k * 1.3 + index as f32 * 0.4);
        m.add(solid(
            frozen,
            [crate::shape::rock(
                r,
                r * (0.72 + 0.06 * k),
                r * 0.9,
                r * 0.16,
                k * 5.0 + index as f32,
            )
            .at(x * c - y * s, x * s + y * c, z)],
        ));
    }
    m
}

/// Fire of an engine alone, for ships that turn or brake.
pub fn engine_flame() -> Model {
    let mut m = Model::default();
    m.flame(v3(0.5, 0.0, 0.0), 0.15, 1.4, crate::material::COMBUSTION);
    m.flame(v3(0.5, 0.0, 0.0), 0.08, 0.9, v3(1.0, 0.8, 0.45));
    m
}

/// Sparks where a hull is being welded.
pub fn weld() -> Model {
    let mut m = Model::default();
    m.add(solid(light(9.0, 11.0, 13.0), [ball(0.10)]));
    for k in 0..11 {
        let (s, c) = sin_cos(k as f32 * 2.399_963);
        let long = 0.35 + 0.6 * crate::math::hash(k, 7, 1);
        let way = v3(c, s * 0.8 - 0.25, 0.0);
        m.beam(
            way * 0.08,
            way * long,
            (0.022, 0.004),
            v3(1.0, 0.82, 0.45).mix(HYPERSPACE, 0.1),
        );
    }
    m
}
