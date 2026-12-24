//! Solid shapes as distance fields, and how a model is put together from them.
//!
//! Axes of every model: x forward (the nose of a ship), y up, z to its right,
//! towards the viewer of a side view. Round things have x as their axis.

use crate::detail::{Form, Relief, Skin};
use crate::material::Material;
use crate::math::{fbm, sin_cos, step, v3, M3, V3};

/// A cross-section of a hull: a box with rounded corners.
#[derive(Debug, Clone, Copy)]
pub struct Section {
    pub x: f32,
    /// Height of its middle.
    pub y: f32,
    pub half_height: f32,
    pub half_width: f32,
    /// 0 is a box, 1 as round as can be.
    pub round: f32,
}

pub const fn section(x: f32, y: f32, half_height: f32, half_width: f32, round: f32) -> Section {
    Section {
        x,
        y,
        half_height,
        half_width,
        round,
    }
}

#[derive(Debug, Clone)]
pub enum Shape {
    Box {
        half: V3,
        round: f32,
    },
    /// Radius at the back and at the front, half length, rounding of the rims.
    Cone {
        back: f32,
        front: f32,
        half: f32,
        round: f32,
    },
    Ellipsoid {
        half: V3,
    },
    Capsule {
        radius: f32,
        half: f32,
    },
    Torus {
        radius: f32,
        thick: f32,
    },
    /// A piece of pipe: outer radius, wall, half length.
    Pipe {
        radius: f32,
        wall: f32,
        half: f32,
        round: f32,
    },
    /// An outline in x and y, made thick along z.
    Plate {
        outline: Vec<[f32; 2]>,
        half: f32,
        round: f32,
    },
    /// A hull through cross-sections.
    Hull {
        sections: Vec<Section>,
        smooth: bool,
    },
    /// Uneven stone.
    Rock {
        half: V3,
        rough: f32,
        seed: f32,
    },
    /// The part above a plane through its middle with this rounding.
    Dome {
        radius: f32,
    },
    /// A pointed crystal along x with `sides` faces.
    Crystal {
        radius: f32,
        half: f32,
        tip: f32,
        sides: u32,
    },
    Slices {
        apart: f32,
        thick: f32,
    },
    /// Everything below each of these planes: direction and distance.
    Faces {
        planes: Vec<(V3, f32)>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Join {
    Add,
    /// Takes away, with this rounding of the new edge.
    Cut,
    /// Keeps only what both have.
    Keep,
}

#[derive(Debug, Clone)]
pub struct Part {
    pub shape: Shape,
    at: V3,
    turn: M3,
    back: M3,
    pub join: Join,
    pub blend: f32,
    radius: f32,
}

fn part(shape: Shape) -> Part {
    let radius = shape.reach();
    Part {
        shape,
        at: V3::default(),
        turn: M3::ONE,
        back: M3::ONE,
        join: Join::Add,
        blend: 0.0,
        radius,
    }
}

pub fn block(x: f32, y: f32, z: f32, round: f32) -> Part {
    part(Shape::Box {
        half: v3(x, y, z),
        round,
    })
}
pub fn rod(radius: f32, half: f32, round: f32) -> Part {
    cone(radius, radius, half, round)
}
pub fn cone(back: f32, front: f32, half: f32, round: f32) -> Part {
    part(Shape::Cone {
        back,
        front,
        half,
        round,
    })
}
pub fn ball(radius: f32) -> Part {
    egg(radius, radius, radius)
}
pub fn egg(x: f32, y: f32, z: f32) -> Part {
    part(Shape::Ellipsoid { half: v3(x, y, z) })
}
pub fn capsule(radius: f32, half: f32) -> Part {
    part(Shape::Capsule { radius, half })
}
pub fn torus(radius: f32, thick: f32) -> Part {
    part(Shape::Torus { radius, thick })
}
pub fn pipe(radius: f32, wall: f32, half: f32, round: f32) -> Part {
    part(Shape::Pipe {
        radius,
        wall,
        half,
        round,
    })
}
pub fn plate(outline: &[[f32; 2]], half: f32, round: f32) -> Part {
    part(Shape::Plate {
        outline: outline.to_vec(),
        half,
        round,
    })
}
pub fn hull(sections: &[Section]) -> Part {
    part(Shape::Hull {
        sections: sections.to_vec(),
        smooth: true,
    })
}
/// With straight lines between the sections.
pub fn faceted(sections: &[Section]) -> Part {
    part(Shape::Hull {
        sections: sections.to_vec(),
        smooth: false,
    })
}
pub fn rock(x: f32, y: f32, z: f32, rough: f32, seed: f32) -> Part {
    part(Shape::Rock {
        half: v3(x, y, z),
        rough,
        seed,
    })
}
/// Slices square to x at this distance from each other, only to keep or cut with.
pub fn slices(apart: f32, thick: f32) -> Part {
    part(Shape::Slices { apart, thick })
}
/// A round bar from one place to another.
pub fn bar(from: V3, to: V3, radius: f32) -> Part {
    let mut made = capsule(radius, (to - from).len() * 0.5);
    let x = (to - from).unit();
    let helper = if x.y.abs() < 0.9 {
        v3(0.0, 1.0, 0.0)
    } else {
        v3(0.0, 0.0, 1.0)
    };
    let z = x.cross(helper).unit();
    made.back = M3(x, z.cross(x), z);
    made.turn = made.back.turned();
    made.at = (from + to) * 0.5;
    made
}
/// Opens downwards; the flat side is at height 0.
pub fn dome(radius: f32) -> Part {
    part(Shape::Dome { radius })
}
pub fn crystal(radius: f32, half: f32, tip: f32, sides: u32) -> Part {
    part(Shape::Crystal {
        radius,
        half,
        tip,
        sides,
    })
}

/// A body with flat sides: the direction and distance of each. They have to
/// close it on every side.
pub fn faces(planes: Vec<(V3, f32)>) -> Part {
    part(Shape::Faces { planes })
}

impl Part {
    pub fn at(mut self, x: f32, y: f32, z: f32) -> Self {
        self.at = v3(x, y, z);
        self
    }
    /// Turns about the axes of the model, in the order of the calls.
    fn about(mut self, axis: usize, degrees: f32) -> Self {
        self.turn = M3::about(axis, degrees).then(&self.turn);
        self.back = self.turn.turned();
        self
    }
    pub fn rx(self, degrees: f32) -> Self {
        self.about(0, degrees)
    }
    pub fn ry(self, degrees: f32) -> Self {
        self.about(1, degrees)
    }
    pub fn rz(self, degrees: f32) -> Self {
        self.about(2, degrees)
    }
    /// Stands a round thing up: its axis goes from x to y.
    pub fn up(self) -> Self {
        self.rz(90.0)
    }
    /// Lays an outline down: its y becomes z, its thickness is up.
    pub fn flat(self) -> Self {
        self.rx(90.0)
    }
    pub fn cut(mut self) -> Self {
        self.join = Join::Cut;
        self
    }
    pub fn keep(mut self) -> Self {
        self.join = Join::Keep;
        self
    }
    /// Width of the soft transition to what came before.
    pub fn blend(mut self, width: f32) -> Self {
        self.blend = width;
        self
    }

    fn middle(&self) -> V3 {
        self.turn.apply(self.shape.middle()) + self.at
    }

    #[inline]
    pub fn local(&self, p: V3) -> V3 {
        self.back.apply(p - self.at)
    }

    #[inline]
    pub fn distance(&self, p: V3) -> f32 {
        self.shape.distance(self.local(p))
    }
}

#[inline(always)]
fn len2(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

#[inline]
fn round_box2(x: f32, y: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let (qx, qy) = (x.abs() - hx + r, y.abs() - hy + r);
    len2(qx.max(0.0), qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

impl Shape {
    /// The middle, for shapes that need not lie about their origin.
    fn middle(&self) -> V3 {
        let Shape::Plate { outline, .. } = self else {
            return V3::default();
        };
        let ends = |axis: usize| {
            let along = || outline.iter().map(|p| p[axis]);
            along().fold(f32::MAX, f32::min) + along().fold(f32::MIN, f32::max)
        };
        v3(ends(0) * 0.5, ends(1) * 0.5, 0.0)
    }

    /// Radius of a ball about the middle that holds the shape.
    fn reach(&self) -> f32 {
        match self {
            Shape::Box { half, .. } => half.len(),
            Shape::Cone {
                back, front, half, ..
            } => len2(back.max(*front), *half),
            Shape::Ellipsoid { half } => half.x.max(half.y).max(half.z),
            Shape::Capsule { radius, half } => radius + half,
            Shape::Torus { radius, thick } => radius + thick,
            Shape::Pipe { radius, half, .. } => len2(*radius, *half),
            Shape::Plate { outline, half, .. } => {
                let middle = self.middle();
                let far = outline
                    .iter()
                    .map(|p| len2(p[0] - middle.x, p[1] - middle.y))
                    .fold(0.0, f32::max);
                len2(far, *half)
            }
            Shape::Hull { sections, .. } => sections
                .iter()
                .map(|s| v3(s.x, s.y.abs() + s.half_height * 1.15, s.half_width * 1.15).len())
                .fold(0.0, f32::max),
            Shape::Rock { half, rough, .. } => half.x.max(half.y).max(half.z) + rough,
            Shape::Dome { radius } => *radius,
            Shape::Crystal {
                radius, half, tip, ..
            } => len2(*radius * 1.3, half + tip),
            Shape::Slices { .. } => 0.0,
            Shape::Faces { planes } => corners(planes)
                .iter()
                .map(|corner| corner.len())
                .fold(0.0, f32::max),
        }
    }

    pub fn distance(&self, p: V3) -> f32 {
        match self {
            Shape::Box { half, round } => {
                let q = p.abs() - *half + v3(*round, *round, *round);
                q.max0().len() + q.x.max(q.y).max(q.z).min(0.0) - round
            }
            Shape::Cone {
                back,
                front,
                half,
                round,
            } => {
                let r = len2(p.y, p.z);
                let (r0, r1, h) = (back - round, front - round, half - round);
                // Distance to a trapezium in the plane of the axis.
                let side = v3(2.0 * h, r1 - r0, 0.0);
                let cap = v3(
                    (p.x.abs() - h).abs(),
                    r - if p.x < 0.0 { r0 } else { r1 }.min(r).max(0.0),
                    0.0,
                );
                let from = v3(p.x + h, r - r0, 0.0);
                let t = (from.dot(side) / side.dot(side).max(1e-9)).clamp(0.0, 1.0);
                let edge = from - side * t;
                let far = cap.dot(cap).min(edge.dot(edge)).sqrt();
                let slope = r - (r0 + (r1 - r0) * ((p.x + h) / (2.0 * h)));
                let inside = p.x.abs() < h && slope < 0.0;
                if inside {
                    -far - round
                } else {
                    far - round
                }
            }
            Shape::Ellipsoid { half } => {
                let k0 = v3(p.x / half.x, p.y / half.y, p.z / half.z).len();
                let k1 = v3(
                    p.x / (half.x * half.x),
                    p.y / (half.y * half.y),
                    p.z / (half.z * half.z),
                )
                .len();
                if k1 < 1e-9 {
                    return -half.x.min(half.y).min(half.z);
                }
                k0 * (k0 - 1.0) / k1
            }
            Shape::Capsule { radius, half } => {
                v3(p.x - p.x.clamp(-half, *half), p.y, p.z).len() - radius
            }
            Shape::Torus { radius, thick } => len2(len2(p.y, p.z) - radius, p.x) - thick,
            Shape::Pipe {
                radius,
                wall,
                half,
                round,
            } => round_box2(
                len2(p.y, p.z) - (radius - wall * 0.5),
                p.x,
                wall * 0.5,
                *half,
                *round,
            ),
            Shape::Plate {
                outline,
                half,
                round,
            } => {
                let d = polygon(outline, p.x, p.y) + round;
                let e = p.z.abs() - half + round;
                len2(d.max(0.0), e.max(0.0)) + d.max(e).min(0.0) - round
            }
            Shape::Hull { sections, smooth } => hull_distance(sections, *smooth, p),
            Shape::Rock { half, rough, seed } => {
                let d = Shape::Ellipsoid { half: *half }.distance(p);
                if d > rough * 2.0 {
                    return d - rough;
                }
                let k = 1.7 / half.x.max(half.y).max(half.z);
                let bumps = fbm(p * k + v3(*seed, seed * 1.7, seed * 0.6), 5);
                (d + (bumps - 0.5) * 2.0 * rough) * 0.6
            }
            Shape::Dome { radius } => {
                let r = len2(p.x, p.z);
                if p.y < 0.0 {
                    len2((r - radius).max(0.0), p.y)
                } else {
                    (p.len() - radius).max(-p.y)
                }
            }
            Shape::Crystal {
                radius,
                half,
                tip,
                sides,
            } => {
                let mut across = f32::MIN;
                for side in 0..*sides {
                    let (s, c) =
                        sin_cos(side as f32 * std::f32::consts::TAU / *sides as f32 + 0.35);
                    across = across.max(p.y * c + p.z * s);
                }
                let body = (across - radius).max(p.x.abs() - half - tip);
                let slant = len2(*radius, *tip);
                let point = (across * tip + (p.x.abs() - half - tip) * radius) / slant;
                body.max(point)
            }
            Shape::Slices { apart, thick } => {
                let nearest = (p.x / apart).round() * apart;
                (p.x - nearest).abs() - thick * 0.5
            }
            Shape::Faces { planes } => planes
                .iter()
                .map(|(n, far)| n.dot(p) - far)
                .fold(f32::MIN, f32::max),
        }
    }
}

/// Where three planes meet without another one cutting the place off.
fn corners(planes: &[(V3, f32)]) -> Vec<V3> {
    let mut all = Vec::new();
    for (i, (a, x)) in planes.iter().enumerate() {
        for (j, (b, y)) in planes.iter().enumerate().skip(i + 1) {
            for (c, z) in &planes[j + 1..] {
                let volume = a.dot(b.cross(*c));
                if volume.abs() < 1e-4 {
                    continue;
                }
                let at = (b.cross(*c) * *x + c.cross(*a) * *y + a.cross(*b) * *z) * (1.0 / volume);
                if planes.iter().all(|(n, far)| n.dot(at) <= far + 1e-4) {
                    all.push(at);
                }
            }
        }
    }
    all
}

fn polygon(outline: &[[f32; 2]], x: f32, y: f32) -> f32 {
    let mut nearest = f32::MAX;
    let mut inside = false;
    let mut last = outline[outline.len() - 1];
    for &point in outline {
        let (ex, ey) = (last[0] - point[0], last[1] - point[1]);
        let (wx, wy) = (x - point[0], y - point[1]);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey).max(1e-12)).clamp(0.0, 1.0);
        let (bx, by) = (wx - ex * t, wy - ey * t);
        nearest = nearest.min(bx * bx + by * by);
        if (point[1] > y) != (last[1] > y) && x < ex * (y - point[1]) / ey + point[0] {
            inside = !inside;
        }
        last = point;
    }
    let far = nearest.sqrt();
    if inside {
        -far
    } else {
        far
    }
}

fn hull_distance(sections: &[Section], smooth: bool, p: V3) -> f32 {
    let (first, last) = (sections[0], sections[sections.len() - 1]);
    let x = p.x.clamp(first.x, last.x);
    let index = sections[1..sections.len() - 1]
        .iter()
        .take_while(|s| s.x <= x)
        .count();
    let (a, b) = (sections[index], sections[index + 1]);
    let width = b.x - a.x;
    let t = (x - a.x) / width;
    let value = |get: fn(&Section) -> f32| {
        let (va, vb) = (get(&a), get(&b));
        if !smooth {
            return va + (vb - va) * t;
        }
        // A curve that never swings past the values of its ends.
        let slope = |at: usize| {
            if at == 0 || at + 1 == sections.len() {
                let (l, r) = if at == 0 { (0, 1) } else { (at - 1, at) };
                return (get(&sections[r]) - get(&sections[l])) / (sections[r].x - sections[l].x);
            }
            let left = (get(&sections[at]) - get(&sections[at - 1]))
                / (sections[at].x - sections[at - 1].x);
            let right = (get(&sections[at + 1]) - get(&sections[at]))
                / (sections[at + 1].x - sections[at].x);
            if left * right <= 0.0 {
                0.0
            } else {
                2.0 * left * right / (left + right)
            }
        };
        let (ma, mb) = (slope(index) * width, slope(index + 1) * width);
        let (t2, t3) = (t * t, t * t * t);
        va * (2.0 * t3 - 3.0 * t2 + 1.0)
            + ma * (t3 - 2.0 * t2 + t)
            + vb * (3.0 * t2 - 2.0 * t3)
            + mb * (t3 - t2)
    };
    let hh = value(|s| s.half_height).max(1e-4);
    let hw = value(|s| s.half_width).max(1e-4);
    let y = value(|s| s.y);
    let r = value(|s| s.round).clamp(0.0, 1.0) * hh.min(hw);
    let across = round_box2(p.y - y, p.z, hh, hw, r);
    let beyond = (p.x - last.x).max(first.x - p.x);
    let d = if beyond > 0.0 {
        len2(across.max(0.0), beyond)
    } else {
        across.max(beyond)
    };
    d * 0.8
}

/// One material: parts joined in order, perhaps repeated.
#[derive(Debug, Clone)]
pub struct Solid {
    pub parts: Vec<Part>,
    pub material: Material,
    both_sides: bool,
    around: Option<(u32, usize, f32)>,
    row: Option<(u32, V3)>,
    /// All of it moved, copies included.
    shift: V3,
    middle: V3,
    radius: f32,
    /// Small forms on its surface.
    pub relief: Option<Relief>,
}

pub fn solid<const N: usize>(material: Material, parts: [Part; N]) -> Solid {
    solid_of(material, parts.to_vec())
}

pub fn solid_of(material: Material, parts: Vec<Part>) -> Solid {
    let mut made = Solid {
        parts,
        material,
        both_sides: false,
        around: None,
        row: None,
        shift: V3::default(),
        middle: V3::default(),
        radius: 0.0,
        relief: None,
    };
    // The ball about all added parts; the others only take away.
    let added = || made.parts.iter().filter(|part| part.join == Join::Add);
    let mut low = v3(f32::MAX, f32::MAX, f32::MAX);
    let mut high = -low;
    for part in added() {
        let (at, r) = (part.middle(), part.radius + part.blend);
        low = v3(
            low.x.min(at.x - r),
            low.y.min(at.y - r),
            low.z.min(at.z - r),
        );
        high = v3(
            high.x.max(at.x + r),
            high.y.max(at.y + r),
            high.z.max(at.z + r),
        );
    }
    let middle = (low + high) * 0.5;
    let radius = added()
        .map(|part| (part.middle() - middle).len() + part.radius + part.blend)
        .fold(0.0, f32::max);
    made.middle = middle;
    made.radius = radius;
    made
}

impl Solid {
    /// Also on the other side of the plane z = 0. Build it on the side z > 0.
    pub fn both(mut self) -> Self {
        self.both_sides = true;
        self
    }
    /// `count` times about an axis (0 x, 1 y, 2 z) through the origin.
    pub fn around(self, count: u32, axis: usize) -> Self {
        self.around_from(count, axis, 0.0)
    }
    /// The same, with the first one turned by some degrees.
    pub fn around_from(mut self, count: u32, axis: usize, degrees: f32) -> Self {
        self.around = Some((count, axis, degrees));
        self
    }
    /// `count` times, each moved on by the step.
    pub fn row(mut self, count: u32, x: f32, y: f32, z: f32) -> Self {
        self.row = Some((count, v3(x, y, z)));
        self
    }

    /// Turns all parts together about an axis through the origin. For solids
    /// without copies: the axes of copies would not turn.
    pub fn swung(self, axis: usize, degrees: f32) -> Self {
        assert!(!self.both_sides && self.around.is_none() && self.row.is_none());
        let turn = M3::about(axis, degrees);
        let parts = self
            .parts
            .into_iter()
            .map(|part| {
                let mut part = part.about(axis, degrees);
                part.at = turn.apply(part.at);
                part
            })
            .collect();
        let made = solid_of(self.material, parts).moved(turn.apply(self.shift));
        match self.relief {
            Some(r) => made.dressed(r.skin, r.size, r.depth, r.seed, r.lit),
            None => made,
        }
    }

    /// Covers it with small forms that stand up to `depth` out of its surface.
    pub fn dressed(mut self, skin: Skin, size: f32, depth: f32, seed: i32, lit: f32) -> Self {
        self.radius += depth;
        self.relief = Some(Relief {
            skin,
            size,
            depth,
            seed,
            lit,
        });
        self
    }

    /// Moves it with all its copies: the axes for copies move too.
    pub fn moved(mut self, by: V3) -> Self {
        self.shift = self.shift + by;
        self
    }

    /// Where `p` is in the first copy.
    #[inline]
    fn fold(&self, p: V3) -> V3 {
        let mut p = p - self.shift;
        if self.both_sides {
            p.z = p.z.abs();
        }
        if let Some((count, step)) = self.row {
            let t = ((p - self.middle).dot(step) / step.dot(step)).round();
            p = p - step * t.clamp(0.0, count as f32 - 1.0);
        }
        if let Some((count, axis, first)) = self.around {
            let base = match axis {
                0 => crate::math::angle_of(self.middle.z, self.middle.y),
                1 => crate::math::angle_of(self.middle.x, self.middle.z),
                _ => crate::math::angle_of(self.middle.y, self.middle.x),
            } + first * (std::f32::consts::PI / 180.0);
            let here = match axis {
                0 => crate::math::angle_of(p.z, p.y),
                1 => crate::math::angle_of(p.x, p.z),
                _ => crate::math::angle_of(p.y, p.x),
            };
            let part = std::f32::consts::TAU / count as f32;
            let turn = ((here - base) / part).round() * part + (base - self.angle_of_middle(axis));
            let (s, c) = sin_cos(-turn);
            p = match axis {
                0 => v3(p.x, p.y * c - p.z * s, p.y * s + p.z * c),
                1 => v3(p.z * s + p.x * c, p.y, p.z * c - p.x * s),
                _ => v3(p.x * c - p.y * s, p.x * s + p.y * c, p.z),
            };
        }
        p
    }

    fn angle_of_middle(&self, axis: usize) -> f32 {
        match axis {
            0 => crate::math::angle_of(self.middle.z, self.middle.y),
            1 => crate::math::angle_of(self.middle.x, self.middle.z),
            _ => crate::math::angle_of(self.middle.y, self.middle.x),
        }
    }

    /// Never more than the real distance. Exact when it is below `needed`.
    #[inline]
    pub fn distance(&self, p: V3, needed: f32) -> f32 {
        if self.around.is_none() && self.row.is_none() {
            let q = p - self.shift;
            let q = if self.both_sides {
                v3(q.x, q.y, q.z.abs())
            } else {
                q
            };
            let far = (q - self.middle).len() - self.radius;
            if far > needed {
                return far;
            }
        }
        let q = self.fold(p);
        let far = (q - self.middle).len() - self.radius;
        if far > needed {
            return far;
        }
        let d = self.joined(q);
        let Some(relief) = &self.relief else {
            return d;
        };
        // The small forms matter only close to them.
        if d > relief.depth * 1.2 {
            return d - relief.depth;
        }
        (d - self.form_near(q, relief).height) * 0.6
    }

    /// The small form at a place on the surface.
    pub fn form(&self, p: V3) -> Option<Form> {
        let relief = self.relief.as_ref()?;
        Some(self.form_near(self.fold(p), relief))
    }

    fn form_near(&self, q: V3, relief: &Relief) -> Form {
        const E: f32 = 0.0015;
        let d = |x: f32, y: f32, z: f32| self.joined(q + v3(x, y, z) * E);
        let (a, b, c, f) = (
            d(1.0, -1.0, -1.0),
            d(-1.0, -1.0, 1.0),
            d(-1.0, 1.0, -1.0),
            d(1.0, 1.0, 1.0),
        );
        let n = v3(a - b - c + f, -a - b + c + f, -a + b - c + f).unit();
        let part = &self.parts[0];
        let (p, n) = (part.local(q), part.back.apply(n));
        let a = n.abs();
        let (u, v, side, most, next) = if a.y >= a.x && a.y >= a.z {
            (p.x, p.z, if n.y > 0.0 { 1 } else { 2 }, a.y, a.x.max(a.z))
        } else if a.z >= a.x {
            (p.x, p.y, if n.z > 0.0 { 3 } else { 4 }, a.z, a.x.max(a.y))
        } else {
            (p.z, p.y, if n.x > 0.0 { 5 } else { 6 }, a.x, a.y.max(a.z))
        };
        let mut form = relief.at(u, v, side);
        // Two patterns meet where no axis is clearly the nearest.
        form.height *= step(0.0, 0.07, most - next);
        form
    }

    fn joined(&self, q: V3) -> f32 {
        let mut d = f32::MAX;
        for part in &self.parts {
            let e = part.distance(q);
            let k = part.blend;
            d = match part.join {
                Join::Add if d == f32::MAX => e,
                Join::Add => soft_min(d, e, k),
                Join::Cut => -soft_min(-d, e, k),
                Join::Keep => -soft_min(-d, -e, k),
            };
        }
        d
    }

    /// Place on the first part, for patterns that follow the part.
    pub fn local(&self, p: V3) -> V3 {
        self.parts[0].local(self.fold(p))
    }

    /// Turns a direction as [`Solid::local`] turns a place.
    pub fn local_direction(&self, p: V3, direction: V3) -> V3 {
        let small = 1e-3;
        ((self.local(p + direction * small) - self.local(p - direction * small)) * (0.5 / small))
            .unit()
    }

    pub fn ball(&self) -> (V3, f32) {
        let mut reach = self.radius;
        let mut middle = self.middle;
        if let Some((count, step)) = self.row {
            let half = step * ((count - 1) as f32 * 0.5);
            middle = middle + half;
            reach += half.len();
        }
        if self.around.is_some() || self.both_sides {
            return (self.shift, middle.len() + reach);
        }
        (middle + self.shift, reach)
    }
}

#[inline(always)]
fn soft_min(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material;

    /// A step along a ray must never jump through a surface.
    #[test]
    fn distances_are_never_too_long() {
        let shapes = [
            block(0.5, 0.2, 0.3, 0.05),
            cone(0.5, 0.2, 0.6, 0.03),
            cone(0.1, 0.4, 0.3, 0.0),
            egg(0.6, 0.3, 0.4),
            capsule(0.2, 0.5),
            torus(0.5, 0.1),
            pipe(0.5, 0.1, 0.3, 0.02),
            plate(
                &[[-0.5, -0.3], [0.6, 0.0], [-0.5, 0.3], [-0.2, 0.0]],
                0.1,
                0.02,
            ),
            hull(&[
                section(-0.7, 0.0, 0.2, 0.3, 0.5),
                section(0.0, 0.05, 0.3, 0.25, 0.6),
                section(0.8, 0.0, 0.05, 0.05, 1.0),
            ]),
            dome(0.5),
            crystal(0.2, 0.3, 0.3, 6),
        ];
        for (index, part) in shapes.into_iter().enumerate() {
            let mut worst: f32 = 0.0;
            for i in 0..4000 {
                let point = |k: i32| {
                    v3(
                        crate::math::hash(i, k, 1) * 3.0 - 1.5,
                        crate::math::hash(i, k, 2) * 3.0 - 1.5,
                        crate::math::hash(i, k, 3) * 3.0 - 1.5,
                    )
                };
                let a = point(0);
                let b = a + (point(1) - a) * 0.02;
                let change = (part.distance(a) - part.distance(b)).abs() / (a - b).len();
                worst = worst.max(change);
            }
            assert!(worst < 1.35, "shape {index}: {worst}");
        }
    }

    #[test]
    fn copies_stand_where_they_are_expected() {
        let one = |s: Solid, p: V3| s.distance(p, f32::MAX);
        let post = || solid(material::steel(), [ball(0.1).at(0.0, 0.0, 1.0)]);
        assert!(one(post().both(), v3(0.0, 0.0, -1.0)) < 0.0);
        assert!(one(post().row(3, 0.5, 0.0, 0.0), v3(1.0, 0.0, 1.0)) < 0.0);
        assert!(one(post().row(3, 0.5, 0.0, 0.0), v3(1.5, 0.0, 1.0)) > 0.0);
        for (count, at) in [(4, v3(1.0, 0.0, 0.0)), (2, v3(0.0, 0.0, -1.0))] {
            assert!(one(post().around(count, 1), at) < 0.0, "{at:?}");
        }
        assert!(one(post().around(4, 0), v3(0.0, 1.0, 0.0)) < 0.0);
        let turned = post().around_from(2, 1, 90.0);
        assert!(one(turned.clone(), v3(1.0, 0.0, 0.0)) < 0.0);
        assert!(one(turned, v3(0.0, 0.0, 1.0)) > 0.0);
        // An outline that lies beside the origin is turned about it, too.
        let beside = plate(
            &[[0.8, -0.1], [1.2, -0.1], [1.2, 0.1], [0.8, 0.1]],
            0.05,
            0.0,
        );
        let ring = solid(material::steel(), [beside]).around(4, 1);
        for at in [v3(1.0, 0.0, 0.0), v3(-1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0)] {
            assert!(one(ring.clone(), at) < 0.0, "{at:?}");
        }
    }
}
