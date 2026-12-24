//! Buildings on their ground, as a photographer in a low aircraft sees them.
//! `stage` is 1 to 3 and grows with the level.

use super::kit::{
    chimney, clutter, door, lamp_post, lattice, office, pipes, railing, tank, truck, COLD, WARM,
};
use crate::material::{
    amber, armour, concrete, copper, frame, glass, graphite, hazard, light, steel, stone, windows,
    Material, Pattern, IMPULSE,
};
use crate::math::{v3, V3};
use crate::render::Model;
use crate::shape::{
    ball, bar, block, cone, faceted, hull, pipe, plate, rock, rod, section, solid, solid_of, torus,
};

/// Under a sky and on level ground. The colour of the ground is only what the
/// walls get back from it, so it is one that suits every planet.
pub fn on_land() -> Model {
    let mut land = super::grounds::desert().land;
    if let Some(land) = &mut land {
        land.colour = v3(0.15, 0.13, 0.115);
        land.second = v3(0.29, 0.26, 0.23);
    }
    Model {
        land,
        ..Model::default()
    }
}

/// Ribbed sheet metal, as on halls and silos.
pub fn sheet_metal(r: f32, g: f32, b: f32) -> Material {
    armour(0.1)
        .tinted(r, g, b)
        .metal(0.5)
        .rough(0.45)
        .pattern(Pattern::Ribs(0.022))
}

/// Pit head with winding wheels, a belt to the works, a furnace and heaps of ore.
pub fn metal_mine(stage: u32) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete(),
        [block(0.98, 0.018, 0.60, 0.006).at(0.0, 0.0, 0.0)],
    ));
    // The tower over the shaft.
    let tall = 0.80 + 0.12 * stage as f32;
    let foot = v3(-0.52, 0.018, -0.12);
    lattice(&mut m, foot, 0.30, 0.17, tall, amber());
    let top = foot + v3(0.0, tall, 0.0);
    m.add(solid(
        frame(0.08),
        [
            block(0.125, 0.012, 0.125, 0.003).at(top.x, top.y, top.z),
            block(0.075, 0.045, 0.090, 0.006).at(top.x - 0.03, top.y + 0.055, top.z),
        ],
    ));
    for z in [-0.045, 0.045] {
        let hub = top + v3(0.055, 0.065, z);
        m.add(solid(
            steel(),
            [
                torus(0.085, 0.009).ry(90.0).at(hub.x, hub.y, hub.z),
                rod(0.016, 0.018, 0.002).ry(90.0).at(hub.x, hub.y, hub.z),
                bar(hub - v3(0.08, 0.0, 0.0), hub + v3(0.08, 0.0, 0.0), 0.004),
                bar(hub - v3(0.0, 0.08, 0.0), hub + v3(0.0, 0.08, 0.0), 0.004),
                bar(
                    hub - v3(0.057, 0.057, 0.0),
                    hub + v3(0.057, 0.057, 0.0),
                    0.004,
                ),
                bar(
                    hub - v3(0.057, -0.057, 0.0),
                    hub + v3(0.057, -0.057, 0.0),
                    0.004,
                ),
            ],
        ));
        // Ropes: down the shaft and to the winding house.
        m.add(solid(
            graphite(),
            [
                bar(hub + v3(0.0, -0.08, 0.0), foot + v3(0.02, 0.0, z), 0.0025),
                bar(
                    hub + v3(0.06, 0.065, 0.0),
                    v3(-0.14, 0.17, -0.34 + z),
                    0.0025,
                ),
            ],
        ));
    }
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.008).at(top.x - 0.03, top.y + 0.115, top.z)],
    ));
    for (dx, dz, wx, wz) in [(0.14, 0.14, 0.5, 0.6), (-0.14, 0.14, -0.5, 0.6)] {
        m.spot(top + v3(dx, -0.03, dz), v3(wx, -1.0, wz), 0.012, COLD * 0.9);
    }
    railing(
        &mut m,
        top + v3(-0.12, 0.012, 0.12),
        top + v3(0.12, 0.012, 0.12),
    );
    // Collar of the shaft with warning stripes.
    m.add(solid(
        hazard(),
        [
            block(0.13, 0.035, 0.13, 0.004).at(foot.x, 0.045, foot.z),
            block(0.10, 0.08, 0.10, 0.0).at(foot.x, 0.06, foot.z).cut(),
        ],
    ));
    // Winding house.
    office(&mut m, v3(-0.17, 0.018, -0.36), v3(0.13, 0.085, 0.10));

    // Works: a hall with a saw-tooth roof.
    let long = 0.27 + 0.03 * stage as f32;
    m.add(solid(
        sheet_metal(0.36, 0.42, 0.46),
        [block(long, 0.15, 0.20, 0.005).at(0.50, 0.168, -0.16)],
    ));
    m.add(
        solid(
            frame(0.12),
            [plate(
                &[[-0.06, 0.0], [0.06, 0.0], [0.045, 0.075], [-0.055, 0.012]],
                0.205,
                0.002,
            )
            .at(0.50 - long + 0.065, 0.32, -0.16)],
        )
        .row(((long * 2.0) / 0.122) as u32, 0.122, 0.0, 0.0),
    );
    m.add(
        solid(
            light(1.1, 0.80, 0.48),
            [block(0.001, 0.026, 0.19, 0.0)
                .rz(12.0)
                .at(0.50 - long + 0.1195, 0.352, -0.16)],
        )
        .row(((long * 2.0) / 0.122) as u32, 0.122, 0.0, 0.0),
    );
    // The open mouth of the furnace.
    let mouth = v3(0.42, 0.018, 0.045);
    m.add(solid(
        concrete(),
        [
            block(0.105, 0.105, 0.055, 0.006).at(mouth.x, 0.12, mouth.z),
            block(0.068, 0.075, 0.10, 0.012)
                .at(mouth.x, 0.10, mouth.z + 0.02)
                .cut(),
        ],
    ));
    m.add(solid(
        light(7.0, 1.9, 0.32).pattern(Pattern::Core),
        [block(0.066, 0.05, 0.006, 0.002).at(mouth.x, 0.080, mouth.z + 0.004)],
    ));
    m.spot(
        mouth + v3(0.0, 0.085, 0.045),
        v3(0.0, -0.45, 1.0),
        0.025,
        v3(1.0, 0.36, 0.08) * 0.16,
    )
    .always();
    door(&mut m, 0.66, 0.018, 0.041);
    m.add(
        solid(
            windows(0.055),
            [block(0.075, 0.018, 0.003, 0.001).at(0.66, 0.205, 0.041)],
        )
        .row(1, 1.0, 0.0, 0.0),
    );
    chimney(&mut m, 0.72, -0.44, 0.045, 0.66 + 0.10 * stage as f32);
    if stage > 1 {
        chimney(&mut m, 0.55, -0.46, 0.038, 0.62);
    }

    // The belt from the shaft up to the works.
    let (low, high) = (v3(-0.40, 0.085, 0.02), v3(0.20, 0.345, -0.05));
    let way = high - low;
    m.add(solid(
        frame(0.07),
        [
            bar(low + v3(0.0, 0.0, 0.028), high + v3(0.0, 0.0, 0.028), 0.006),
            bar(low - v3(0.0, 0.0, 0.028), high - v3(0.0, 0.0, 0.028), 0.006),
            bar(
                low + v3(0.0, -0.045, 0.028),
                high + v3(0.0, -0.045, 0.028),
                0.005,
            ),
            bar(
                low + v3(0.0, -0.045, -0.028),
                high + v3(0.0, -0.045, -0.028),
                0.005,
            ),
        ],
    ));
    let step = way * (1.0 / 13.0);
    m.add(
        solid(
            steel(),
            [
                bar(
                    low + v3(0.0, 0.0, 0.028),
                    low + v3(0.0, -0.045, 0.028) + step,
                    0.003,
                ),
                bar(
                    low + v3(0.0, 0.006, -0.026),
                    low + v3(0.0, 0.006, 0.026),
                    0.007,
                ),
            ],
        )
        .row(13, step.x, step.y, step.z),
    );
    let lift = v3(0.0, 0.022, 0.0);
    m.add(
        solid(
            stone().tinted(0.13, 0.085, 0.07).second(0.40, 0.25, 0.17),
            [rock(0.034, 0.018, 0.022, 0.012, 4.0).at(low.x + lift.x, low.y + lift.y, low.z)],
        )
        .row(20, way.x / 19.5, way.y / 19.5, way.z / 19.5),
    );
    for k in [0.35, 0.75] {
        let p = low + way * k;
        m.add(solid(
            frame(0.1),
            [
                bar(p + v3(0.0, -0.04, 0.03), v3(p.x, 0.0, p.z + 0.07), 0.006),
                bar(p + v3(0.0, -0.04, -0.03), v3(p.x, 0.0, p.z - 0.07), 0.006),
                bar(
                    v3(p.x, p.y * 0.45, p.z + 0.05),
                    v3(p.x, p.y * 0.45, p.z - 0.05),
                    0.004,
                ),
            ],
        ));
    }

    // Heaps of ore and wagons.
    let ore = Material {
        second: v3(0.62, 0.40, 0.28),
        ..stone().tinted(0.21, 0.115, 0.080).pattern(Pattern::Ore)
    };
    for (x, z, size) in [(-0.05, 0.33, 0.15), (0.13, 0.40, 0.10)] {
        m.add(solid(
            ore,
            [rock(size, size * 0.72, size * 0.85, size * 0.22, x * 9.0 + 2.0).at(x, 0.0, z)],
        ));
    }
    truck(&mut m, -0.55, 0.34, 18.0, ore);
    truck(&mut m, 0.42, 0.30, -100.0, sheet_metal(0.5, 0.5, 0.52));
    if stage > 1 {
        tank(&mut m, 0.90, 0.30, 0.075, 0.22, armour(0.09));
        tank(&mut m, 0.90, 0.12, 0.060, 0.17, armour(0.09));
        pipes(
            &mut m,
            &[
                v3(0.90, 0.06, 0.30),
                v3(0.90, 0.06, 0.02),
                v3(0.78, 0.06, 0.02),
            ],
            0.011,
            copper(),
        );
    }
    if stage > 2 {
        lattice(&mut m, v3(-0.84, 0.018, 0.10), 0.20, 0.12, 0.62, amber());
        office(&mut m, v3(-0.82, 0.018, -0.36), v3(0.12, 0.14, 0.12));
    }
    lamp_post(&mut m, -0.30, 0.52, 0.24, (0.2, -1.0));
    lamp_post(&mut m, 0.66, 0.52, 0.24, (-0.2, -1.0));
    clutter(&mut m, 5, 26, 1.0, 2.1);
    m
}

/// A ring of magnets about a bright plasma, with cooling towers.
pub fn fusion_reactor(stage: u32) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete(),
        [
            rod(0.62, 0.020, 0.005).up().at(0.10, 0.0, 0.10),
            block(0.95, 0.018, 0.45, 0.006).at(0.0, 0.0, -0.10),
        ],
    ));
    let middle = v3(0.12, 0.27, 0.10);
    // Foundation with steps and the vessel in it.
    m.add(solid(
        concrete().tinted(0.42, 0.43, 0.44),
        [
            cone(0.50, 0.44, 0.055, 0.008)
                .up()
                .at(middle.x, 0.070, middle.z),
            rod(0.27, 0.10, 0.0).up().at(middle.x, 0.13, middle.z).cut(),
        ],
    ));
    m.add(solid(
        armour(0.10).tinted(0.66, 0.69, 0.72),
        [
            torus(0.31, 0.112).up().at(middle.x, middle.y, middle.z),
            // The long window through which one sees the fire.
            pipe(0.50, 0.12, 0.020, 0.004)
                .up()
                .at(middle.x, middle.y + 0.018, middle.z)
                .cut(),
        ],
    ));
    m.add(solid(
        light(IMPULSE.x * 4.5, IMPULSE.y * 4.5, IMPULSE.z * 4.5).pattern(Pattern::Core),
        [torus(0.315, 0.085).up().at(middle.x, middle.y, middle.z)],
    ));
    // Magnets about the ring.
    m.add(
        solid_of(
            frame(0.05),
            vec![
                torus(0.128, 0.026).ry(90.0).at(0.31, 0.0, 0.0),
                block(0.020, 0.030, 0.034, 0.004).at(0.455, 0.0, 0.0),
                block(0.030, 0.10, 0.026, 0.004).at(0.42, -0.16, 0.0),
            ],
        )
        .around(10, 1),
    );
    let count = m.solids.len();
    shift(&mut m, count - 1, middle);
    m.add(
        solid(
            copper(),
            [torus(0.128, 0.012).ry(90.0).at(0.31, 0.0, 0.031)],
        )
        .around(10, 1),
    );
    let count = m.solids.len();
    shift(&mut m, count - 1, middle);
    // The heart: a column with cooling fins.
    m.add(solid(
        steel().rough(0.34),
        [hull(&[
            section(0.08, 0.0, 0.115, 0.115, 1.0),
            section(0.26, 0.0, 0.085, 0.085, 1.0),
            section(0.42, 0.0, 0.110, 0.110, 1.0),
            section(0.50, 0.0, 0.070, 0.070, 1.0),
        ])
        .up()
        .at(middle.x, 0.0, middle.z)],
    ));
    m.add(solid(
        light(IMPULSE.x * 6.0, IMPULSE.y * 6.0, IMPULSE.z * 6.0),
        [pipe(0.116, 0.016, 0.010, 0.002)
            .up()
            .at(middle.x, 0.42, middle.z)],
    ));
    m.lamp(v3(middle.x, 0.62, middle.z), 0.04, IMPULSE * 0.11)
        .always();
    m.add(solid(
        light(3.0, 4.5, 6.0),
        [ball(0.030).at(middle.x, 0.525, middle.z)],
    ));
    // Light that falls out of the window on the ground.
    for (dx, dz) in [(-0.52, 0.25), (0.05, 0.60), (0.56, 0.22)] {
        m.lamp(middle + v3(dx, 0.0, dz), 0.01, IMPULSE * 0.035)
            .always();
    }

    // Cooling towers.
    let towers: &[(f32, f32, f32)] = match stage {
        1 => &[(-0.62, -0.18, 0.86)],
        2 => &[(-0.62, -0.18, 1.0), (-0.24, -0.46, 0.86)],
        _ => &[
            (-0.62, -0.18, 1.0),
            (-0.24, -0.46, 0.94),
            (0.72, -0.50, 0.94),
        ],
    };
    for &(x, z, size) in towers {
        let shape = |inside: f32| {
            let r = |r: f32| (r - inside) * size;
            hull(&[
                section(0.03 * size, 0.0, r(0.255), r(0.255), 1.0),
                section(0.30 * size, 0.0, r(0.190), r(0.190), 1.0),
                section(0.50 * size, 0.0, r(0.165), r(0.165), 1.0),
                section(0.72 * size + inside, 0.0, r(0.185), r(0.185), 1.0),
            ])
            .up()
            .at(x, 0.0, z)
        };
        m.add(solid(
            concrete().tinted(0.52, 0.51, 0.49),
            [shape(0.0), shape(0.012).cut()],
        ));
        m.add(solid(
            amber(),
            [pipe(0.187 * size, 0.012, 0.012, 0.002)
                .up()
                .at(x, 0.70 * size, z)],
        ));
        m.add(solid(
            graphite(),
            [pipe(0.258 * size, 0.02, 0.020, 0.002).up().at(x, 0.035, z)],
        ));
        m.lamp(v3(x, 0.25 * size, z), 0.03, WARM * 0.10);
    }
    // Pipes from the ring to the towers.
    for z in [0.02, 0.065] {
        pipes(
            &mut m,
            &[
                v3(-0.26, 0.10, z),
                v3(-0.44, 0.10, z),
                v3(-0.44, 0.10, z - 0.08),
                v3(-0.56, 0.10, z - 0.12),
            ],
            0.017,
            if z > 0.03 { copper() } else { steel() },
        );
    }
    office(&mut m, v3(0.70, 0.018, -0.18), v3(0.15, 0.10, 0.10));
    door(&mut m, 0.12, 0.018, 0.588);
    tank(&mut m, -0.62, 0.30, 0.070, 0.20, armour(0.08));
    if stage > 1 {
        tank(&mut m, -0.44, 0.36, 0.070, 0.20, armour(0.08));
    }
    railing(&mut m, v3(-0.30, 0.125, 0.30), v3(-0.10, 0.125, 0.51));
    truck(&mut m, 0.55, 0.60, 12.0, armour(0.1));
    lamp_post(&mut m, -0.50, 0.55, 0.24, (0.6, -1.0));
    lamp_post(&mut m, 0.80, 0.42, 0.24, (-0.6, -1.0));
    clutter(&mut m, 8, 26, 1.0, 2.1);
    m
}

/// Moves a solid that was made about the origin.
fn shift(m: &mut Model, index: usize, by: V3) {
    let solid = m.solids.remove(index);
    m.solids.insert(index, solid.moved(by));
}

/// An open slip with a hull on it, two gantry cranes and halls.
pub fn shipyard(stage: u32) -> Model {
    let mut m = on_land();
    m.add(solid(
        concrete(),
        [
            block(1.05, 0.020, 0.62, 0.006),
            block(0.80, 0.030, 0.20, 0.004).at(0.05, 0.025, 0.14).cut(),
        ],
    ));
    m.add(
        solid(
            hazard(),
            [block(0.82, 0.002, 0.014, 0.001).at(0.05, 0.021, 0.36)],
        )
        .row(2, 0.0, 0.0, -0.44),
    );
    // The hull: plated at the stern, bare frames towards the bow.
    let line = [
        section(-0.62, 0.0, 0.095, 0.125, 0.45),
        section(-0.20, 0.0, 0.125, 0.150, 0.45),
        section(0.30, 0.0, 0.100, 0.120, 0.55),
        section(0.74, -0.02, 0.030, 0.035, 0.80),
    ];
    let inner = line.map(|s| {
        section(
            s.x,
            s.y,
            s.half_height - 0.010,
            s.half_width - 0.010,
            s.round,
        )
    });
    let body = |sections: &[crate::shape::Section]| faceted(sections).at(0.05, 0.195, 0.14);
    m.add(solid(
        armour(0.075),
        [
            body(&line),
            body(&inner).cut(),
            plate(
                &[[0.12, -0.5], [2.0, -0.5], [2.0, 0.6], [0.02, 0.6]],
                1.0,
                0.0,
            )
            .cut(),
        ],
    ));
    m.add(solid(
        frame(0.06),
        [
            faceted(&line.map(|s| {
                section(
                    s.x,
                    s.y,
                    s.half_height - 0.004,
                    s.half_width - 0.004,
                    s.round,
                )
            }))
            .at(0.05, 0.195, 0.14),
            body(&line.map(|s| {
                section(
                    s.x,
                    s.y,
                    s.half_height - 0.018,
                    s.half_width - 0.018,
                    s.round,
                )
            }))
            .cut(),
            // Only every so often a rib.
            solid_ribs(),
        ],
    ));
    m.add(solid(
        steel(),
        [
            bar(v3(-0.4, 0.085, 0.14), v3(0.72, 0.150, 0.14), 0.010),
            bar(v3(0.0, 0.315, 0.14), v3(0.74, 0.200, 0.14), 0.006),
            bar(v3(0.0, 0.200, 0.285), v3(0.74, 0.180, 0.172), 0.005),
            bar(v3(0.0, 0.200, -0.005), v3(0.74, 0.180, 0.108), 0.005),
        ],
    ));
    // Blocks under the keel.
    m.add(
        solid(
            graphite(),
            [block(0.018, 0.045, 0.07, 0.003).at(-0.45, 0.035, 0.14)],
        )
        .row(7, 0.16, 0.0, 0.0),
    );
    // Engine bells that already hang in place.
    m.add(solid(
        steel().tinted(0.4, 0.38, 0.37),
        [
            cone(0.055, 0.035, 0.05, 0.004).at(-0.60, 0.195, 0.085),
            cone(0.055, 0.035, 0.05, 0.004).at(-0.60, 0.195, 0.195),
        ],
    ));

    let cranes: &[f32] = if stage > 1 { &[-0.34, 0.42] } else { &[0.36] };
    for (index, &x) in cranes.iter().enumerate() {
        gantry(&mut m, x, 0.14, if index == 0 { 0.62 } else { 0.56 });
    }
    // Where they weld.
    let spark = v3(0.17, 0.30, 0.25);
    m.add(solid(
        light(9.0, 11.0, 13.0),
        [ball(0.006).at(spark.x, spark.y, spark.z)],
    ));
    m.lamp(
        spark + v3(0.01, 0.015, 0.02),
        0.008,
        v3(0.65, 0.82, 1.0) * 0.045,
    )
    .always();

    // Halls at the back.
    for (x, wide, high) in [(-0.62, 0.34, 0.20), (0.06, 0.30, 0.24), (0.70, 0.28, 0.17)] {
        let z = -0.42;
        m.add(solid(
            sheet_metal(0.44, 0.48, 0.52),
            [
                block(wide, high * 0.5, 0.17, 0.004).at(x, high * 0.5 + 0.02, z),
                rod(0.17, wide, 0.004)
                    .at(x, high + 0.02 - 0.09, z)
                    .blend(0.01),
            ],
        ));
        // A lit gate.
        m.add(solid(
            light(1.5, 1.05, 0.62),
            [block(wide * 0.42, high * 0.30, 0.003, 0.0).at(x, high * 0.30 + 0.02, z + 0.170)],
        ));
        m.add(
            solid(
                frame(0.1),
                [block(0.006, high * 0.32, 0.008, 0.001).at(
                    x - wide * 0.42,
                    high * 0.32 + 0.02,
                    z + 0.172,
                )],
            )
            .row(5, wide * 0.21, 0.0, 0.0),
        );
        m.spot(
            v3(x, high * 0.7, z + 0.24),
            v3(0.0, -1.0, 0.7),
            0.012,
            WARM * 0.05,
        );
    }
    // Control tower.
    let tall = 0.46 + 0.10 * stage as f32;
    let foot = v3(-0.90, 0.02, 0.02);
    m.add(solid(
        concrete(),
        [cone(0.055, 0.040, tall * 0.5, 0.004)
            .up()
            .at(foot.x, tall * 0.5, foot.z)],
    ));
    m.add(solid(
        glass(),
        [cone(0.075, 0.105, 0.030, 0.004)
            .up()
            .at(foot.x, tall + 0.03, foot.z)],
    ));
    m.add(solid(
        armour(0.06),
        [
            cone(0.105, 0.06, 0.012, 0.004)
                .up()
                .at(foot.x, tall + 0.075, foot.z),
            rod(0.078, 0.008, 0.002)
                .up()
                .at(foot.x, tall - 0.005, foot.z),
        ],
    ));
    m.add(solid(
        light(1.2, 0.9, 0.55),
        [pipe(0.070, 0.02, 0.018, 0.0)
            .up()
            .at(foot.x, tall + 0.03, foot.z)],
    ));
    m.add(solid(
        steel(),
        [bar(
            v3(foot.x, tall + 0.08, foot.z),
            v3(foot.x, tall + 0.22, foot.z),
            0.004,
        )],
    ));
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [ball(0.007).at(foot.x, tall + 0.226, foot.z)],
    ));

    // Steel plates, boxes and trucks on the quay.
    m.add(
        solid(
            steel().rough(0.4),
            [block(0.075, 0.004, 0.045, 0.001).at(-0.62, 0.025, 0.50)],
        )
        .row(5, 0.003, 0.0095, 0.002),
    );
    let colours = [
        (0.62, 0.23, 0.07),
        (0.10, 0.26, 0.36),
        (0.44, 0.45, 0.46),
        (0.62, 0.23, 0.07),
    ];
    for (index, (r, g, b)) in colours.into_iter().enumerate() {
        let index = index as f32;
        m.add(solid(
            sheet_metal(r, g, b),
            [block(0.052, 0.022, 0.022, 0.002).at(
                0.86,
                0.043 + 0.045 * (index % 2.0).floor(),
                0.42 + 0.055 * (index * 0.5).floor(),
            )],
        ));
    }
    truck(&mut m, -0.20, 0.50, 5.0, sheet_metal(0.55, 0.56, 0.58));
    truck(&mut m, 0.55, 0.52, 184.0, steel().rough(0.5));
    if stage > 2 {
        office(&mut m, v3(-0.92, 0.02, -0.30), v3(0.09, 0.20, 0.12));
        tank(&mut m, 0.94, -0.08, 0.070, 0.26, armour(0.08));
        tank(&mut m, 0.94, 0.10, 0.070, 0.26, armour(0.08));
    }
    lamp_post(&mut m, -0.42, 0.57, 0.26, (0.1, -1.0));
    lamp_post(&mut m, 0.28, 0.57, 0.26, (0.1, -1.0));
    clutter(&mut m, 13, 26, 1.05, 2.2);
    m
}

/// Slices that leave ribs of a hull.
fn solid_ribs() -> crate::shape::Part {
    crate::shape::slices(0.045, 0.008).at(0.05, 0.0, 0.0).keep()
}

/// A crane that stands with four legs over the slip.
pub fn gantry(m: &mut Model, x: f32, z: f32, tall: f32) {
    let wide = 0.30;
    for side in [-1.0, 1.0] {
        let foot = z + side * wide;
        m.add(solid(
            amber(),
            [
                bar(
                    v3(x - 0.09, 0.04, foot),
                    v3(x - 0.03, tall, foot - side * 0.02),
                    0.013,
                ),
                bar(
                    v3(x + 0.09, 0.04, foot),
                    v3(x + 0.03, tall, foot - side * 0.02),
                    0.013,
                ),
                bar(v3(x - 0.065, 0.20, foot), v3(x + 0.065, 0.20, foot), 0.008),
                bar(v3(x - 0.065, 0.20, foot), v3(x + 0.045, 0.40, foot), 0.005),
            ],
        ));
        m.add(solid(
            graphite(),
            [
                block(0.030, 0.016, 0.018, 0.004).at(x - 0.09, 0.034, foot),
                block(0.030, 0.016, 0.018, 0.004).at(x + 0.09, 0.034, foot),
            ],
        ));
    }
    let beam = |dx: f32| {
        [
            bar(
                v3(x + dx, tall, z - 0.40),
                v3(x + dx, tall, z + 0.36),
                0.011,
            ),
            bar(
                v3(x + dx, tall + 0.05, z - 0.36),
                v3(x + dx, tall + 0.05, z + 0.32),
                0.008,
            ),
        ]
    };
    let mut parts = beam(-0.034).to_vec();
    parts.extend(beam(0.034));
    m.add(solid_of(amber(), parts));
    m.add(
        solid(
            amber(),
            [
                bar(
                    v3(x - 0.034, tall, z - 0.36),
                    v3(x - 0.034, tall + 0.05, z - 0.31),
                    0.005,
                ),
                bar(
                    v3(x + 0.034, tall, z - 0.36),
                    v3(x + 0.034, tall + 0.05, z - 0.31),
                    0.005,
                ),
            ],
        )
        .row(14, 0.0, 0.0, 0.049),
    );
    // Cabin on the beam, rope and hook with a load.
    m.add(solid(
        armour(0.05),
        [block(0.050, 0.026, 0.038, 0.005).at(x, tall - 0.034, z + 0.10)],
    ));
    m.add(solid(
        glass(),
        [block(0.040, 0.014, 0.005, 0.001).at(x, tall - 0.034, z + 0.136)],
    ));
    let hook = v3(x, tall * 0.62, z + 0.02);
    m.add(solid(
        graphite(),
        [
            bar(
                v3(x - 0.012, tall, hook.z),
                hook + v3(-0.004, 0.0, 0.0),
                0.0022,
            ),
            bar(
                v3(x + 0.012, tall, hook.z),
                hook + v3(0.004, 0.0, 0.0),
                0.0022,
            ),
            bar(hook, hook + v3(-0.055, -0.045, 0.0), 0.0018),
            bar(hook, hook + v3(0.055, -0.045, 0.0), 0.0018),
        ],
    ));
    m.add(solid(
        armour(0.05),
        [block(0.065, 0.007, 0.05, 0.002).at(hook.x, hook.y - 0.050, hook.z)],
    ));
    for dz in [-0.16, 0.22] {
        m.add(solid(
            light(4.0, 4.6, 5.2),
            [block(0.014, 0.004, 0.010, 0.001).at(x, tall - 0.014, z + dz)],
        ));
        m.spot(
            v3(x, tall - 0.026, z + dz),
            v3(0.0, -1.0, 0.0),
            0.010,
            COLD * 0.34,
        );
    }
}
