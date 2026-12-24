//! Small things that many buildings share. They also show how large all is.

use crate::material::{amber, concrete, frame, graphite, light, steel, windows, Material};
use crate::math::{v3, V3};
use crate::render::Model;
use crate::shape::{bar, block, cone, pipe, rod, solid, solid_of, torus, Part};

/// Height of a door, the measure of everything on the ground.
pub const DOOR: f32 = 0.045;

pub const WARM: V3 = v3(1.0, 0.62, 0.28);
pub const COLD: V3 = v3(0.62, 0.82, 1.0);

/// A lit door with a lamp above, in a wall that faces z.
pub fn door(m: &mut Model, x: f32, y: f32, z: f32) {
    m.add(solid(
        graphite(),
        [block(DOOR * 0.36, DOOR * 0.55, 0.006, 0.002).at(x, y + DOOR * 0.55, z)],
    ));
    m.add(solid(
        light(1.0, 0.72, 0.42),
        [block(DOOR * 0.3, 0.004, 0.006, 0.002).at(x, y + DOOR * 1.32, z + 0.006)],
    ));
    m.spot(
        v3(x, y + DOOR * 1.5, z + 0.03),
        v3(0.0, -1.0, 0.25),
        0.008,
        WARM * 0.016,
    );
}

/// A railing along a line at this height.
pub fn railing(m: &mut Model, from: V3, to: V3) {
    let along = to - from;
    let count = (along.len() / 0.045).round().max(1.0);
    let step = along * (1.0 / count);
    let up = v3(0.0, 0.024, 0.0);
    m.add(
        solid(steel().rough(0.5), [bar(from, from + up, 0.0016)]).row(
            count as u32 + 1,
            step.x,
            step.y,
            step.z,
        ),
    );
    m.add(solid(
        amber(),
        [
            bar(from + up, to + up, 0.002),
            bar(from + up * 0.5, to + up * 0.5, 0.0014),
        ],
    ));
}

/// A lamp on a post; it lights the ground at night.
pub fn lamp_post(m: &mut Model, x: f32, z: f32, tall: f32, way: (f32, f32)) {
    let arm = v3(way.0, 0.0, way.1).unit() * 0.05;
    let top = v3(x, tall, z);
    m.add(solid(
        graphite(),
        [bar(v3(x, 0.0, z), top, 0.0035), bar(top, top + arm, 0.003)],
    ));
    m.add(solid(
        light(COLD.x * 3.0, COLD.y * 3.0, COLD.z * 3.0),
        [block(0.012, 0.003, 0.008, 0.002).at(top.x + arm.x, tall - 0.004, top.z + arm.z)],
    ));
    m.spot(
        top + arm - v3(0.0, 0.012, 0.0),
        v3(0.0, -1.0, 0.0),
        0.008,
        COLD * (tall * tall * 1.5),
    );
}

/// A truck with its nose to the right, turned by some degrees.
pub fn truck(m: &mut Model, x: f32, z: f32, degrees: f32, load: Material) {
    let turned = |part: Part, dx: f32, y: f32, dz: f32| {
        let (s, c) = crate::math::sin_cos(degrees * (std::f32::consts::PI / 180.0));
        part.ry(degrees)
            .at(x + dx * c + dz * s, y, z - dx * s + dz * c)
    };
    m.add(solid(
        amber(),
        [turned(block(0.018, 0.018, 0.019, 0.005), 0.052, 0.034, 0.0)],
    ));
    m.add(solid(
        crate::material::glass(),
        [turned(block(0.004, 0.008, 0.016, 0.002), 0.069, 0.040, 0.0)],
    ));
    m.add(solid(
        load,
        [turned(
            block(0.045, 0.021, 0.020, 0.003),
            -0.016,
            0.038,
            0.0,
        )],
    ));
    let wheel = |dx: f32, dz: f32| turned(rod(0.011, 0.005, 0.002).ry(90.0), dx, 0.011, dz);
    m.add(solid_of(
        graphite().rough(0.8),
        [-0.050, -0.025, 0.050]
            .into_iter()
            .flat_map(|dx| [wheel(dx, 0.018), wheel(dx, -0.018)])
            .collect(),
    ));
}

/// A square lattice mast with cross braces.
pub fn lattice(m: &mut Model, at: V3, wide: f32, narrow: f32, tall: f32, material: Material) {
    let floors = (tall / (wide * 1.5)).round().max(2.0) as usize;
    let corner = |floor: usize, side: usize| {
        let k = floor as f32 / floors as f32;
        let half = (wide + (narrow - wide) * k) * 0.5;
        let (sx, sz) = [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)][side % 4];
        at + v3(sx * half, tall * k, sz * half)
    };
    let thick = wide * 0.035;
    for side in 0..4 {
        let mut parts = vec![bar(corner(0, side), corner(floors, side), thick * 1.5)];
        for floor in 0..floors {
            parts.push(bar(
                corner(floor, side),
                corner(floor + 1, side + 1),
                thick * 0.7,
            ));
            parts.push(bar(
                corner(floor, side + 1),
                corner(floor + 1, side),
                thick * 0.7,
            ));
            parts.push(bar(
                corner(floor + 1, side),
                corner(floor + 1, side + 1),
                thick * 0.8,
            ));
        }
        m.add(solid_of(material, parts));
    }
}

/// A tank that stands upright, with rings and a ladder.
pub fn tank(m: &mut Model, x: f32, z: f32, radius: f32, tall: f32, material: Material) {
    m.add(solid(
        material,
        [
            rod(radius, tall * 0.5, radius * 0.18)
                .up()
                .at(x, tall * 0.5, z),
            cone(radius * 0.9, radius * 0.25, radius * 0.11, 0.004)
                .up()
                .at(x, tall + radius * 0.06, z)
                .blend(0.01),
        ],
    ));
    m.add(
        solid(
            steel(),
            [torus(radius, radius * 0.025).up().at(x, tall * 0.2, z)],
        )
        .row(4, 0.0, tall * 0.2, 0.0),
    );
}

/// Pipes side by side through several places.
pub fn pipes(m: &mut Model, places: &[V3], radius: f32, material: Material) {
    let parts = places
        .windows(2)
        .map(|pair| bar(pair[0], pair[1], radius).blend(radius * 0.3))
        .collect();
    m.add(solid_of(material, parts));
    m.add(solid_of(
        steel(),
        places
            .windows(2)
            .map(|pair| {
                let way = (pair[1] - pair[0]).unit() * (radius * 0.35);
                let middle = (pair[0] + pair[1]) * 0.5;
                bar(middle - way, middle + way, radius * 1.22)
            })
            .collect(),
    ));
}

/// A chimney with a red lamp on top.
pub fn chimney(m: &mut Model, x: f32, z: f32, radius: f32, tall: f32) {
    m.add(solid(
        concrete(),
        [
            cone(radius * 1.25, radius * 0.85, tall * 0.5, 0.003)
                .up()
                .at(x, tall * 0.5, z),
            rod(radius * 0.62, radius, 0.0).up().at(x, tall, z).cut(),
        ],
    ));
    m.add(solid(
        amber(),
        [pipe(radius * 0.98, radius * 0.12, tall * 0.035, 0.002)
            .up()
            .at(x, tall * 0.9, z)],
    ));
    m.add(solid(
        light(4.0, 0.25, 0.12),
        [crate::shape::ball(0.007).at(x + radius * 0.86, tall + 0.006, z)],
    ));
}

/// A house with windows, a roof edge, machines on the roof and a door in front.
pub fn office(m: &mut Model, at: V3, half: V3) {
    m.add(solid(
        windows(0.09),
        [block(half.x, half.y, half.z, 0.006).at(at.x, at.y + half.y, at.z)],
    ));
    m.add(solid(
        frame(0.1),
        [
            block(half.x + 0.008, 0.009, half.z + 0.008, 0.003).at(at.x, at.y + half.y * 2.0, at.z),
            block(half.x * 0.3, 0.022, half.z * 0.35, 0.004).at(
                at.x - half.x * 0.4,
                at.y + half.y * 2.0 + 0.026,
                at.z - half.z * 0.2,
            ),
            rod(half.z * 0.22, 0.014, 0.003).up().at(
                at.x + half.x * 0.45,
                at.y + half.y * 2.0 + 0.018,
                at.z,
            ),
        ],
    ));
    door(m, at.x + half.x * 0.5, at.y, at.z + half.z);
}

/// What people leave lying about at the edge of a yard: drums, crates, pallets,
/// cones and offcuts. Between two distances, as shares of the size of the yard.
pub fn clutter(m: &mut Model, seed: i32, count: i32, from: f32, to: f32) {
    use crate::math::{hash, sin_cos};
    let first = m.solids.len();
    for index in 0..count {
        let (s, c) = sin_cos(hash(index, seed, 1) * std::f32::consts::TAU);
        let near = hash(index, seed, 2);
        let far = from + (to - from) * near * near;
        let (x, z) = (c * far, s * far * 0.62);
        let turn = hash(index, seed, 3) * 180.0;
        let tone = 0.6 + 0.8 * hash(index, seed, 4);
        let y = 0.012;
        match index % 6 {
            0 | 3 => {
                // Two or three drums side by side.
                let (r, g, b) = [(0.10, 0.22, 0.34), (0.42, 0.12, 0.05), (0.33, 0.33, 0.32)]
                    [(index as usize / 3 + seed as usize) % 3];
                for (dx, dz) in [(0.0, 0.0), (0.021, 0.006), (0.008, 0.022)] {
                    m.add(solid(
                        graphite().tinted(r * tone, g * tone, b * tone).rough(0.5),
                        [
                            rod(0.0095, 0.014, 0.0015)
                                .up()
                                .at(x + dx, y + 0.014, z + dz),
                            rod(0.0080, 0.004, 0.0)
                                .up()
                                .at(x + dx, y + 0.029, z + dz)
                                .cut(),
                        ],
                    ));
                }
            }
            1 => {
                m.add(solid(
                    amber()
                        .tinted(0.32 * tone, 0.21 * tone, 0.11 * tone)
                        .metal(0.0)
                        .rough(0.85),
                    [
                        block(0.022, 0.015, 0.016, 0.001)
                            .ry(turn)
                            .at(x, y + 0.015, z),
                        block(0.013, 0.010, 0.012, 0.001).ry(turn + 24.0).at(
                            x + 0.004,
                            y + 0.040,
                            z,
                        ),
                    ],
                ));
            }
            2 => {
                m.add(
                    solid(
                        amber().tinted(0.30, 0.21, 0.13).metal(0.0).rough(0.9),
                        [block(0.024, 0.0016, 0.018, 0.0)
                            .ry(turn)
                            .at(x, y + 0.002, z)],
                    )
                    .row(4, 0.0005, 0.0055, 0.0003),
                );
                m.add(solid(
                    concrete(),
                    [block(0.019, 0.007, 0.014, 0.002)
                        .ry(turn + 3.0)
                        .at(x, y + 0.028, z)],
                ));
            }
            4 => {
                m.add(solid(
                    amber(),
                    [
                        cone(0.0070, 0.0015, 0.011, 0.0).up().at(x, y + 0.011, z),
                        block(0.0085, 0.0010, 0.0085, 0.0005)
                            .ry(turn)
                            .at(x, y + 0.001, z),
                    ],
                ));
            }
            _ => {
                // Pipes that wait to be laid.
                m.add(
                    solid(
                        steel().rough(0.5),
                        [rod(0.0055, 0.050, 0.0).ry(turn).at(x, y + 0.0055, z)],
                    )
                    .row(3, 0.0, 0.0105, 0.0),
                );
            }
        }
    }
    m.loose.push(first..m.solids.len());
}

/// Loose stones, so that the ground is not swept clean.
pub fn stones(m: &mut Model, seed: i32, count: i32, from: f32, to: f32) {
    use crate::math::{hash, sin_cos};
    for index in 0..count {
        let (s, c) = sin_cos(hash(index, seed, 1) * std::f32::consts::TAU);
        let far = from + (to - from) * hash(index, seed, 2).sqrt();
        let size = 0.012 + 0.055 * hash(index, seed, 3) * hash(index, seed, 4);
        m.add(solid(
            crate::material::stone(),
            [crate::shape::rock(
                size * 1.2,
                size * 0.8,
                size,
                size * 0.45,
                (seed * 100 + index) as f32 * 1.37,
            )
            .at(c * far, size * 0.25, s * far)],
        ));
    }
}
