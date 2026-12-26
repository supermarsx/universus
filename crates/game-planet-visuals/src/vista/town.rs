//! Buildings as real boxes: exact edges and flat walls at any distance.

use super::land::{Shape, Town};
use crate::globe::noise::{exp_fast, floor_i, hash_cell, hash_unit3, Lod};
use crate::globe::parallel_rows;
use crate::math::Vec3;

/// One box standing on the ground. Towers are several boxes inside each other.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Block {
    pub(super) left: f32,
    pub(super) right: f32,
    pub(super) front: f32,
    pub(super) back: f32,
    pub(super) foot: f32,
    pub(super) top: f32,
    pub(super) tone: f32,
    /// A cylinder inside the box, for towers and tanks.
    pub(super) round: bool,
}

/// Where a vertical slice of the world cuts through a block.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cut {
    pub(super) near: f32,
    pub(super) far: f32,
    /// Whether the slice enters through the side wall.
    pub(super) side: bool,
    pub(super) block: Block,
}

pub(super) const PLOT: f32 = 0.105;
const TIERS: usize = 7;
/// Farthest distance at which blocks are drawn one by one.
pub(super) const FARTHEST_BLOCK: f32 = 15.0;

#[derive(Default)]
pub(super) struct Blocks {
    first: (i32, i32),
    columns: usize,
    rows: usize,
    /// `TIERS` entries per plot; unused ones have no height.
    blocks: Vec<Block>,
    tallest: f32,
}

impl Blocks {
    pub(super) fn new(shape: &Shape, half_view: f32, threads: usize) -> Self {
        let Some(town) = shape.town else {
            return Self::default();
        };
        let reach = town.radius;
        let far = (town.z + reach).min(FARTHEST_BLOCK);
        let wide = half_view * far * 1.05 + 0.5;
        let from = (
            floor_i((town.x - reach).max(-wide) / PLOT),
            floor_i((town.z - reach).max(0.04) / PLOT),
        );
        let to = (
            floor_i((town.x + reach).min(wide) / PLOT),
            floor_i(far / PLOT),
        );
        let columns = (to.0 - from.0 + 1).max(0) as usize;
        let rows = (to.1 - from.1 + 1).max(0) as usize;
        let mut blocks = vec![Block::default(); columns * rows * TIERS];
        if !blocks.is_empty() {
            parallel_rows(&mut blocks, columns * TIERS, threads, |row, line| {
                for (column, plot) in line.chunks_exact_mut(TIERS).enumerate() {
                    fill_plot(
                        shape,
                        &town,
                        from.0 + column as i32,
                        from.1 + row as i32,
                        plot,
                    );
                    if town.is_endless() {
                        erode(plot, &town, shape.seed);
                    }
                }
            });
        }
        let tallest = blocks
            .iter()
            .fold(-99.0, |top: f32, block| top.max(block.top));
        Self {
            first: from,
            columns,
            rows,
            blocks,
            tallest,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    fn plot(&self, cx: i32, cz: i32) -> &[Block] {
        let (x, z) = (cx - self.first.0, cz - self.first.1);
        if x < 0 || z < 0 || x as usize >= self.columns || z as usize >= self.rows {
            return &[];
        }
        let start = (z as usize * self.columns + x as usize) * TIERS;
        &self.blocks[start..start + TIERS]
    }

    /// Everything the slice `x = across * z` meets, from near to far.
    pub(super) fn slice(&self, across: f32) -> Vec<Cut> {
        let mut cuts = Vec::new();
        for row in 0..self.rows as i32 {
            let cz = self.first.1 + row;
            let (z0, z1) = (cz as f32 * PLOT, (cz + 1) as f32 * PLOT);
            let (a, b) = (across * z0, across * z1);
            let (from, to) = (floor_i(a.min(b) / PLOT), floor_i(a.max(b) / PLOT));
            for cx in from..=to {
                for block in self.plot(cx, cz) {
                    if block.top <= block.foot {
                        continue;
                    }
                    let (mut near, mut far, mut side) = (block.front, block.back, false);
                    if across.abs() > 1e-6 {
                        let (p, q) = (block.left / across, block.right / across);
                        let (enter, leave) = (p.min(q), p.max(q));
                        if enter > near {
                            near = enter;
                            side = true;
                        }
                        far = far.min(leave);
                    } else if block.left > 0.0 || block.right < 0.0 {
                        continue;
                    }
                    if block.round {
                        side = false;
                        (near, far) = block.chord((0.0, 0.0), (across, 1.0));
                    }
                    if near < far && near > 0.02 {
                        cuts.push(Cut {
                            near,
                            far,
                            side,
                            block: *block,
                        });
                    }
                }
            }
        }
        cuts.sort_by(|a, b| a.near.total_cmp(&b.near));
        cuts
    }

    /// Whether a block stands between a point and the sun.
    pub(super) fn shades(&self, from: Vec3, sun: Vec3) -> bool {
        if self.is_empty() {
            return false;
        }
        let mut distance = 0.0;
        for _ in 0..40 {
            let p = from + sun * distance;
            if p.y > self.tallest {
                return false;
            }
            let (cx, cz) = (floor_i(p.x / PLOT), floor_i(p.z / PLOT));
            for block in self.plot(cx, cz) {
                if block.top > p.y && block.meets(from, sun) {
                    return true;
                }
            }
            // On to the next plot along the light.
            let next = |at: f32, cell: i32, d: f32| {
                if d > 1e-6 {
                    ((cell + 1) as f32 * PLOT - at) / d
                } else if d < -1e-6 {
                    (cell as f32 * PLOT - at) / d
                } else {
                    f32::INFINITY
                }
            };
            distance += next(p.x, cx, sun.x).min(next(p.z, cz, sun.z)).max(0.0) + 1e-4;
        }
        false
    }

    /// Height of the tallest block over a place, if one stands there.
    pub(super) fn top(&self, x: f32, z: f32) -> f32 {
        self.plot(floor_i(x / PLOT), floor_i(z / PLOT))
            .iter()
            .filter(|b| x > b.left && x < b.right && z > b.front && z < b.back)
            .fold(-99.0, |top: f32, block| top.max(block.top))
    }
}

impl Block {
    fn axis(&self) -> (f32, f32, f32) {
        (
            (self.left + self.right) * 0.5,
            (self.front + self.back) * 0.5,
            (self.right - self.left) * 0.5,
        )
    }

    /// Where a line in plan enters and leaves the cylinder.
    pub(super) fn chord(&self, from: (f32, f32), d: (f32, f32)) -> (f32, f32) {
        let (x, z, r) = self.axis();
        let (ox, oz) = (from.0 - x, from.1 - z);
        let a = (d.0 * d.0 + d.1 * d.1).max(1e-9);
        let b = ox * d.0 + oz * d.1;
        let left = b * b - a * (ox * ox + oz * oz - r * r);
        if left <= 0.0 {
            return (f32::INFINITY, f32::NEG_INFINITY);
        }
        let root = left.sqrt();
        ((-b - root) / a, (-b + root) / a)
    }

    pub(super) fn outward(&self, x: f32, z: f32) -> Vec3 {
        let (cx, cz, _) = self.axis();
        Vec3::new(x - cx, 0.0, (z - cz).min(-1e-5)).normalize()
    }

    pub(super) fn meets(&self, from: Vec3, d: Vec3) -> bool {
        let (mut near, mut far) = (1e-4_f32, f32::INFINITY);
        for (at, step, low, high) in [
            (from.x, d.x, self.left, self.right),
            (from.y, d.y, self.foot, self.top),
            (from.z, d.z, self.front, self.back),
        ] {
            if step.abs() < 1e-7 {
                if at < low || at > high {
                    return false;
                }
                continue;
            }
            let (a, b) = ((low - at) / step, (high - at) / step);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        if self.round {
            let (a, b) = self.chord((from.x, from.z), (d.x, d.z));
            near = near.max(a);
            far = far.min(b);
        }
        near < far
    }
}

// Uninhabited districts still have their podiums, but upper floors
// have fallen away. A few freestanding ribs survive above the broken roof.
fn erode(plot: &mut [Block], town: &Town, seed: u32) {
    let b = plot[0];
    if b.top <= b.foot {
        return;
    }
    let x = (b.left + b.right) * 0.5;
    let z = (b.front + b.back) * 0.5;
    if town.lived_in(x, z) > 0.0 {
        return;
    }
    let age = hash_unit3(hash_cell(floor_i(x / PLOT), 97, floor_i(z / PLOT), seed));
    for part in plot.iter_mut() {
        if part.top <= part.foot {
            continue;
        }
        let fraction = if part.right - part.left < 0.004 {
            0.0
        } else {
            0.18 + 0.82 * age.x
        };
        part.top = part.foot + (part.top - part.foot) * fraction;
    }
    let tower = plot[1];
    if age.y < 0.52 && tower.top - tower.foot > 0.04 && !tower.round {
        for (i, rib) in plot[5..].iter_mut().enumerate() {
            let left = if i == 0 {
                tower.left
            } else {
                tower.right - 0.005
            };
            *rib = Block {
                left,
                right: left + 0.005,
                back: tower.front + 0.006,
                top: tower.top + 0.012 + 0.04 * if i == 0 { age.y } else { age.z },
                ..tower
            };
        }
    }
}

fn fill_plot(shape: &Shape, town: &Town, cx: i32, cz: i32, plot: &mut [Block]) {
    let (x, z) = ((cx as f32 + 0.5) * PLOT, (cz as f32 + 0.5) * PLOT);
    let (dx, dz) = (x - town.x, z - town.z);
    let d = (dx * dx + dz * dz).sqrt() / town.radius;
    if d > 0.97 || z < 0.45 {
        return;
    }
    let s = shape.seed ^ 0x60;
    let h = hash_cell(cx, 21, cz, s);
    let r = hash_unit3(h);
    let t = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
    let endless = town.radius > 50.0;
    // The centre is dense and tall, the edge scattered and low. An endless
    // city has many centres.
    let core = if endless {
        let p = shape.point(x, z);
        let hill = 0.5 + crate::globe::noise::noise(p * 0.45, s ^ 0x5) * 0.9;
        0.12 + 0.88 * hill.clamp(0.0, 1.0) * hill.clamp(0.0, 1.0)
    } else {
        exp_fast(-d * d * 3.0)
    };
    if town.domes {
        // Between the domes stand low modules and a few masts.
        if r.x <= town.filled * (0.35 + 0.65 * exp_fast(-d * d * 2.0)) * 0.75 {
            return;
        }
        let foot = shape.at(x, z, Lod { max_frequency: 6.0 }).h;
        if foot < shape.water.unwrap_or(-9.0) + 0.003 {
            return;
        }
        for (index, slot) in plot[..3].iter_mut().enumerate() {
            let q = hash_unit3(hash_cell(cx, 60 + index as i32, cz, s));
            let q2 = hash_unit3(hash_cell(cx, 70 + index as i32, cz, s));
            if q.x > town.filled * 0.85 {
                continue;
            }
            let long = q.y > 0.5;
            let (w, e) = if long { (0.42, 0.10) } else { (0.11, 0.34) };
            let mast = q.z > 0.97;
            let (w, e) = if mast { (0.03, 0.03) } else { (w, e) };
            let (ax, az) = ((1.0 - w) * q2.x, (1.0 - e) * q2.y);
            let tall = if mast {
                0.05 + town.tallest * 0.20
            } else {
                0.006 + 0.010 * q2.z
            };
            *slot = Block {
                left: (cx as f32 + ax) * PLOT,
                right: (cx as f32 + ax + w) * PLOT,
                front: (cz as f32 + az) * PLOT,
                back: (cz as f32 + az + e) * PLOT,
                foot: foot - 0.02,
                top: foot + tall,
                tone: 0.35 + 0.05 * q.x,
                round: q2.z > 0.8 && !mast && w == e,
            };
        }
        return;
    }
    // Every few plots a street stays open.
    if is_street(cx, cz) {
        return;
    }
    let foot = shape.at(x, z, Lod { max_frequency: 6.0 }).h;
    if foot < shape.water.unwrap_or(-9.0) + 0.003 {
        return;
    }
    let base = foot - 0.02;
    let block = |x0: f32, x1: f32, z0: f32, z1: f32, tall: f32, tone: f32| Block {
        left: (cx as f32 + x0) * PLOT,
        right: (cx as f32 + x1) * PLOT,
        front: (cz as f32 + z0) * PLOT,
        back: (cz as f32 + z1) * PLOT,
        foot: base,
        top: foot + tall,
        tone,
        round: false,
    };
    let grand = t.z * t.z;
    if r.x < town.filled * (0.30 + 0.70 * core) * 0.62 {
        // A tower on a podium. Its outline follows one of a few plans.
        let tall = town.tallest * (0.14 + 0.86 * core) * (0.22 + 0.78 * grand);
        let (wide, deep) = (0.22 + 0.16 * r.y, 0.22 + 0.16 * t.y);
        let podium = (0.012 + 0.018 * r.z).min(tall * 0.5);
        let q = hash_unit3(hash_cell(cx, 80, cz, s));
        plot[0] = block(0.06, 0.94, 0.06, 0.94, podium, t.x);
        let around =
            |w: f32, e: f32, tall: f32| block(0.5 - w, 0.5 + w, 0.5 - e, 0.5 + e, tall, t.x);
        let drum = |w: f32, tall: f32| Block {
            round: true,
            ..around(w, w, tall)
        };
        let mast = |at: f32, tall: f32| block(at - 0.013, at + 0.013, 0.487, 0.513, tall, 0.05);
        if tall < 0.05 {
            plot[1] = if q.x < 0.3 {
                drum(wide, tall)
            } else {
                around(wide, deep, tall)
            };
            plot[2] = around(wide * 0.45, deep * 0.45, tall * 1.18);
        } else if q.x < 0.26 {
            // Set back in steps.
            let mut reach = 0.50 + 0.25 * r.z;
            let mut size = 1.0;
            for slot in &mut plot[1..4] {
                *slot = around(wide * size, deep * size, tall * reach);
                size *= 0.64 + 0.16 * t.y;
                reach += (1.0 - reach) * 0.62;
            }
            plot[4] = mast(0.5, tall * 1.16);
        } else if q.x < 0.48 {
            // A drum with a slim core that rises above it.
            plot[1] = drum(wide * 0.95, tall * 0.82);
            plot[2] = drum(wide * 0.66, tall * 0.93);
            plot[3] = drum(wide * 0.30, tall);
            plot[4] = mast(0.5, tall * 1.25);
        } else if q.x < 0.68 {
            // Two slabs of unequal height joined by a glazed link.
            let gap = 0.05 + 0.04 * q.y;
            plot[1] = block(0.5 - wide, 0.5 - gap, 0.5 - deep, 0.5 + deep, tall, t.x);
            plot[2] = block(
                0.5 + gap,
                0.5 + wide,
                0.5 - deep * 0.8,
                0.5 + deep * 0.8,
                tall * (0.62 + 0.24 * q.z),
                t.x,
            );
            plot[3] = block(0.5 - gap, 0.5 + gap, 0.42, 0.58, tall * 0.55, t.x);
            plot[4] = mast(0.5 - wide * 0.6, tall * 1.10);
        } else if q.x < 0.86 {
            // A slab between two taller fins.
            let fin = wide + 0.022;
            plot[1] = around(wide, deep * 0.75, tall * 0.90);
            plot[2] = block(0.5 - fin, 0.5 - wide, 0.5 - deep, 0.5 + deep, tall, t.x);
            let low = tall * (0.70 + 0.30 * q.y);
            plot[3] = block(0.5 + wide, 0.5 + fin, 0.5 - deep, 0.5 + deep, low, t.x);
        } else {
            // Boxes shifted against each other.
            let push = 0.10 * (q.y - 0.5);
            plot[1] = around(wide, deep, tall * 0.42);
            plot[2] = block(
                0.5 - wide * 0.8 + push,
                0.5 + wide * 0.8 + push,
                0.5 - deep * 0.8,
                0.5 + deep * 0.8,
                tall * 0.74,
                t.x,
            );
            plot[3] = block(
                0.5 - wide * 0.5 - push,
                0.5 + wide * 0.5 - push,
                0.5 - deep * 0.6,
                0.5 + deep * 0.6,
                tall,
                t.x,
            );
        }
        return;
    }
    // Otherwise a block of lower houses.
    for (index, slot) in plot[..4].iter_mut().enumerate() {
        let q = hash_unit3(hash_cell(cx, 40 + index as i32, cz, s));
        let q2 = hash_unit3(hash_cell(cx, 50 + index as i32, cz, s));
        if q.x > town.filled * (0.45 + 0.55 * core) {
            continue;
        }
        let (ox, oz) = ((index & 1) as f32 * 0.5, (index >> 1) as f32 * 0.5);
        let (w, e) = (0.28 + 0.14 * q.y, 0.28 + 0.14 * q.z);
        let (ax, az) = (ox + 0.04 + (0.42 - w) * q2.x, oz + 0.04 + (0.42 - e) * q2.y);
        let tall = 0.007 + town.tallest * 0.16 * (0.15 + 0.85 * core) * q2.z;
        *slot = block(ax, ax + w, az, az + e, tall, q2.x);
    }
}

fn is_street(cx: i32, cz: i32) -> bool {
    cx.rem_euclid(5) == 0 || cz.rem_euclid(6) == 0
}

pub(super) fn on_street(place: Vec3) -> bool {
    is_street(floor_i(place.x / PLOT), floor_i(place.z / PLOT))
}

/// Lamp light on the ground: pools along the open streets, little elsewhere.
pub(super) fn street_light(place: Vec3) -> f32 {
    let (x, z) = (place.x / PLOT, place.z / PLOT);
    let (cx, cz) = (floor_i(x), floor_i(z));
    if !is_street(cx, cz) {
        return 0.04;
    }
    let pool = |at: f32| {
        let off = at - floor_i(at) as f32 - 0.5;
        (1.0 - 4.0 * off * off).max(0.0)
    };
    // Lamps stand twice per plot; the light falls off to both kerbs.
    let along = |across: f32, length: f32| pool(across) * (0.72 + 0.28 * pool(length * 2.0));
    let mut light = 0.0_f32;
    if cx.rem_euclid(5) == 0 {
        light = light.max(along(x, z));
    }
    if cz.rem_euclid(6) == 0 {
        light = light.max(along(z, x));
    }
    0.04 + 0.42 * light * light
}
