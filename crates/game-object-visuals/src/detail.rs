//! Small forms on large ones: plates with gaps, hatches, vents, pipes, rivets.
//!
//! They are part of the shape and not only of its colour, so they catch the
//! light and throw shadows. Everything comes from a seed: each ship has its own
//! plates, and the same ones in every picture.

use crate::material::Surface;
use crate::math::{fbm, hash, mix, noise, step, v3, V3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skin {
    /// Armour: large plates, few openings.
    Hull,
    /// Machines side by side: boxes, pipes, fans, hardly a free place.
    Works,
    /// Sheets of a building with ribs, doors and ducts.
    Cladding,
    /// Corrugated iron in sheets that overlap; rust runs down from the screws.
    Sheet,
    /// Concrete with the marks of the boards, holes, cracks and broken places.
    Cast,
    /// Drops of water on something cold.
    Drops,
    /// Broken rock: ledges, cracks and grain.
    Rock,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Relief {
    pub skin: Skin,
    /// Height of a row of plates.
    pub size: f32,
    /// Of the highest form above the lowest.
    pub depth: f32,
    pub seed: i32,
    /// Share of the rooms with light behind their windows; 0 has no windows.
    pub lit: f32,
}

/// What lies at a place of the surface.
#[derive(Debug, Clone, Copy, Default)]
pub struct Form {
    /// Above the lowest place, at most `depth`.
    pub height: f32,
    /// 0 to 1, different for each plate.
    pub tone: f32,
    /// 1 in a gap or a vent, where dirt stays.
    pub hollow: f32,
    /// 1 at a bent edge, where paint comes off.
    pub edge: f32,
    /// 1 for bare metal parts such as pipes and rivets.
    pub bare: f32,
    /// Light of a window.
    pub window: f32,
    pub pane: f32,
}

/// Place in a cell and the size of the cell.
#[derive(Clone, Copy)]
struct Cell {
    x: f32,
    y: f32,
    wide: f32,
    high: f32,
    id: (i32, i32),
}

impl Cell {
    /// To the nearest side.
    fn near(&self) -> f32 {
        (self.x.min(self.wide - self.x)).min(self.y.min(self.high - self.y))
    }
    /// From the middle.
    fn off_middle(&self) -> (f32, f32) {
        (self.x - self.wide * 0.5, self.y - self.high * 0.5)
    }
}

/// Rows of cells of uneven length, many of them divided again.
fn cell(u: f32, v: f32, size: f32, seed: i32, longest: f32) -> Cell {
    // Two rows are often one, or the plates would look like bricks.
    let pair = (v / (size * 2.0)).floor();
    let (size, row, r) = if hash(pair as i32, seed, 13) < 0.55 {
        (size * 2.0, pair, pair as i32 * 2 + 50_000)
    } else {
        let row = (v / size).floor();
        (size, row, row as i32)
    };
    let length = size * (1.0 + (longest - 1.0) * hash(r, seed, 12));
    let along = u / length + hash(r, seed, 11);
    let column = along.floor();
    let c = column as i32;
    let mut made = Cell {
        x: (along - column) * length,
        y: v - row * size,
        wide: length,
        high: size,
        id: (r * 16, c * 16),
    };
    for turn in 0..3 {
        let split = hash(made.id.0, made.id.1, seed + 40 + turn);
        if split < 0.45 {
            break;
        }
        let part = 0.28 + 0.44 * hash(made.id.0, made.id.1, seed + 60 + turn);
        if made.wide > made.high * 1.2 {
            let edge = made.wide * part;
            if made.x < edge {
                made.wide = edge;
                made.id.1 += 1 + turn * 2;
            } else {
                made.x -= edge;
                made.wide -= edge;
                made.id.1 += 2 + turn * 4;
            }
        } else {
            let edge = made.high * part;
            if made.y < edge {
                made.high = edge;
                made.id.0 += 1 + turn * 2;
            } else {
                made.y -= edge;
                made.high -= edge;
                made.id.0 += 2 + turn * 4;
            }
        }
    }
    made
}

/// Distance to a rectangle with round corners about the middle of the cell.
fn frame(cell: &Cell, inset: f32, round: f32) -> f32 {
    let (x, y) = cell.off_middle();
    let (hx, hy) = (cell.wide * 0.5 - inset, cell.high * 0.5 - inset);
    let (qx, qy) = (x.abs() - hx + round, y.abs() - hy + round);
    let (a, b) = (qx.max(0.0), qy.max(0.0));
    (a * a + b * b).sqrt() + qx.max(qy).min(0.0) - round
}

/// Height from 0 to 1 of a surface of leaning faces that meet in straight edges.
fn broken(x: f32, y: f32, seed: i32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let mut highest = f32::MIN;
    for a in -1..=1 {
        for b in -1..=1 {
            let (ci, cj) = (i as i32 + a, j as i32 + b);
            let of = |k: i32| hash(ci, cj, seed + k);
            let dx = x - (ci as f32 + 0.2 + 0.6 * of(400));
            let dy = y - (cj as f32 + 0.2 + 0.6 * of(401));
            let lean = (of(402) - 0.5) * dx + (of(403) - 0.5) * dy;
            let here = 0.55 + 0.45 * of(404) + 0.9 * lean - 0.55 * (dx * dx + dy * dy);
            highest = highest.max(here);
        }
    }
    highest.clamp(0.0, 1.0)
}

/// Distance to the middle of the nearest of many places in a line.
fn nearest(x: f32, apart: f32) -> f32 {
    (x / apart - (x / apart).floor() - 0.5) * apart
}

impl Relief {
    /// The form at a place in the surface. No slope is steeper than 1.5.
    pub fn at(&self, u: f32, v: f32, side: i32) -> Form {
        let seed = self.seed * 131 + side * 1009;
        let longest = match self.skin {
            Skin::Hull => 4.6,
            Skin::Works => 2.4,
            Skin::Cladding => 3.4,
            Skin::Sheet => return self.sheet(u, v, seed),
            Skin::Cast => return self.cast(u, v, seed),
            Skin::Drops => return self.drops(u, v, seed),
            Skin::Rock => return self.rock(u, v, seed),
        };
        let plate = cell(u, v, self.size, seed, longest);
        let of = |k: i32| hash(plate.id.0, plate.id.1, seed + k);
        let near = plate.near();
        let gap = self.size * 0.010;
        let mut form = Form {
            tone: of(100),
            // Some gaps are filled and painted over.
            hollow: step(gap * 1.8, gap * 0.6, near) * (0.35 + 0.65 * of(103)),
            edge: step(gap * 5.0, gap * 1.6, near),
            ..Form::default()
        };
        // Plates lie at a few heights, like armour laid over a frame.
        let level = match self.skin {
            Skin::Hull => 0.42 + 0.16 * (of(101) * 3.0).floor(),
            Skin::Works => 0.20 + 0.26 * (of(101) * 4.0).floor(),
            _ => 0.40 + 0.10 * (of(101) * 3.0).floor(),
        } * self.depth;
        let ramp = |d: f32| (d * 1.3).max(0.0);
        form.height = level.min(ramp(near - gap));
        let small = plate.wide.min(plate.high);
        let choice = of(102);
        let (many, inner) = match self.skin {
            Skin::Hull => (0.62, 0.17),
            Skin::Works => (0.98, 0.10),
            _ => (0.55, 0.15),
        };
        if small < self.size * 0.24 || choice > many {
            self.rivets(&plate, near, level, &mut form);
            return form;
        }
        let inset = small * inner;
        let inside = -frame(&plate, inset, small * 0.05);
        let (x, y) = plate.off_middle();
        // Vents and ports have the size people build; large plates stay whole.
        let kind = (choice / many * 10.0) as i32;
        let wide = plate.wide.max(plate.high) > self.size * 1.5 || small > self.size * 1.05;
        match if wide && matches!(kind, 0 | 1 | 4 | 5) {
            8
        } else {
            kind
        } {
            // A vent: slanted blades in an opening.
            0 | 1 => {
                let blade = small * 0.085;
                let along = if plate.wide > plate.high { x } else { y };
                let t = nearest(along, blade) / blade + 0.5;
                let floor = (level - self.depth * 0.36).max(0.0);
                let blades = floor + (blade * 0.8 * t.min((1.0 - t) * 3.0)).min(level - floor);
                if inside > 0.0 {
                    form.height = blades.max(level - ramp(inside));
                    form.hollow = form.hollow.max(step(0.75, 0.15, t));
                    form.edge = 0.0;
                }
            }
            // A hatch: a lid with a gap about it, a handle and hinges.
            2 | 3 => {
                let ring = (inside - gap * 1.6).abs();
                form.height -= (gap * 2.2 - ring * 1.3).max(0.0).min(form.height);
                form.hollow = form.hollow.max(step(gap * 1.5, gap * 0.4, ring));
                let lid = (inside - gap * 3.4).max(0.0);
                form.height += ramp(lid).min(self.depth * 0.10);
                let bar = small * 0.022;
                let handle = ((x - plate.wide * 0.18).abs() - bar).max(y.abs() - small * 0.15);
                form.height += ramp(-handle).min(bar);
                form.bare = form.bare.max(step(0.0, -bar * 0.3, handle));
            }
            // Pipes side by side.
            4 => {
                let long = plate.wide > plate.high;
                let (across, along) = if long { (y, x) } else { (x, y) };
                let apart = (small - inset * 2.0) / 4.0;
                if inside > 0.0 {
                    let r = apart * 0.36;
                    let d = nearest(across + apart * 2.0, apart);
                    let round = (r * r - d * d).max(0.0).sqrt();
                    let clamp = step(r * 0.9, r * 0.6, nearest(along, small * 0.9).abs());
                    let floor = (level - r * 0.8).max(0.0);
                    let pipe = floor + (round * 0.95).min(inside) * mix(1.0, 1.12, clamp);
                    form.height = pipe.max(level - ramp(inside));
                    form.bare = step(0.0, r * 0.4, round);
                    form.hollow = form.hollow.max(1.0 - step(0.0, r * 0.7, round));
                }
            }
            // A round port with a rim, or a fan behind a grille.
            5 => {
                let r = (x * x + y * y).sqrt();
                let wide = small * 0.33;
                let rim = (r - wide).abs();
                form.height += ramp(small * 0.045 - rim).min(small * 0.035);
                if r < wide {
                    let bars = nearest(x, wide * 0.36).abs() / (wide * 0.36);
                    let down = ramp(wide - r).min(self.depth * 0.30);
                    form.height -= (down * step(0.10, 0.24, bars)).min(form.height);
                    form.hollow = step(0.10, 0.30, bars) * step(0.0, wide * 0.2, wide - r);
                }
            }
            // Boxes of machines, smaller and smaller.
            6 | 7 => {
                let box_ = cell(u + 7.3, v + 3.1, small * 0.34, seed + 5000, 2.2);
                let high = hash(box_.id.0, box_.id.1, seed + 5100);
                let d = box_.near() - gap * 0.5;
                if inside > 0.0 && high > 0.35 {
                    let top = self.depth * 0.42 * (high - 0.2);
                    form.height += ramp(d.min(inside)).min(top);
                    form.tone = mix(form.tone, high, 0.6);
                    form.edge = step(gap * 2.4, gap * 0.8, d) * step(0.0, gap, d);
                    form.hollow = form.hollow.max(step(gap * 0.6, 0.0, d));
                }
            }
            // A second layer of armour.
            _ => {
                form.height += ramp(inside).min(self.depth * 0.14);
                form.edge = form.edge.max(step(gap * 2.4, gap * 0.8, inside.abs()));
                self.rivets(&plate, inside - gap * 2.0, level, &mut form);
            }
        }
        form.height = form.height.clamp(0.0, self.depth);
        form
    }

    /// `size` is the height of a sheet, a wave is a twelfth of it.
    fn sheet(&self, u: f32, v: f32, seed: i32) -> Form {
        let row = (v / self.size).floor();
        let y = v - row * self.size;
        let wide = self.size * 0.80;
        let column = (u / wide + 0.5 * (row - (row * 0.5).floor() * 2.0)).floor();
        let of = |k: i32| hash(row as i32, column as i32, seed + k);
        let wave = nearest(u, self.size / 12.0) / (self.size / 12.0) * 2.0;
        // Every sheet hangs a little askew, some are dented or new.
        let bent = noise(v3(u * 5.0 / self.size, v * 4.0 / self.size, seed as f32)) - 0.5;
        let lap = step(0.0, self.size * 0.02, y);
        let lie = 0.10 * of(1) + 0.14 * lap + 0.18 * bent;
        let screws = {
            let a = nearest(u, self.size / 6.0);
            let b = y - self.size * 0.06;
            step(self.size * 0.012, self.size * 0.007, (a * a + b * b).sqrt())
        };
        Form {
            height: (self.depth * (0.30 + 0.45 * (1.0 - wave * wave) + lie)).clamp(0.0, self.depth),
            tone: of(2) * 0.9,
            hollow: (1.0 - lap) * 0.8,
            edge: step(self.size * 0.035, 0.0, y),
            bare: screws * 0.4,
            ..Form::default()
        }
    }

    /// `size` is the height of what was cast in one day.
    fn cast(&self, u: f32, v: f32, seed: i32) -> Form {
        let form = cell(u, v, self.size, seed, 2.4);
        let of = |k: i32| hash(form.id.0, form.id.1, seed + k);
        let gap = self.size * 0.010;
        let p = v3(u / self.size, v / self.size, seed as f32 * 0.37);
        let grain = fbm(p * 16.0, 3);
        let board = nearest(v, self.size / 7.0).abs() / (self.size / 14.0);
        // Cracks lie where a noise crosses its mean; they come and go.
        let line = (fbm(p * 1.7 + v3(4.0, 1.0, 0.0), 4) - 0.5).abs();
        let crack = step(0.011, 0.003, line) * step(0.48, 0.60, noise(p * 2.3));
        let broken = step(0.66, 0.74, fbm(p * 2.6 + v3(0.0, 8.0, 3.0), 4));
        let hole = {
            let (a, b) = (
                nearest(form.x, self.size * 0.42),
                nearest(form.y, self.size * 0.42),
            );
            step(self.size * 0.020, self.size * 0.012, (a * a + b * b).sqrt())
        };
        let seam = step(gap * 2.6, gap * 0.3, form.near());
        let low = seam * 0.35 + crack * 0.30 + broken * 0.40 + hole * 0.30;
        Form {
            height: self.depth
                * (0.72 + 0.16 * grain + 0.05 * board.min(1.0) - low).clamp(0.0, 1.0),
            tone: 0.25 + 0.5 * of(3),
            hollow: (seam * 0.6 + crack + hole + broken * 0.35 * grain).min(1.0),
            ..Form::default()
        }
    }

    /// `size` is the length of a large ledge.
    fn rock(&self, u: f32, v: f32, seed: i32) -> Form {
        let p = v3(u / self.size, v / self.size, seed as f32 * 0.31);
        let bend = fbm(p * 1.3 + v3(5.0, 0.0, 2.0), 3) - 0.5;
        let q = p + v3(bend, -bend, 0.0);
        // Flat faces with sharp edges, large ones and smaller ones on them.
        let grain = fbm(q * 14.0, 4);
        let high = (0.56 * broken(q.x * 2.2, q.y * 2.2, seed)
            + 0.27 * broken(q.x * 6.1, q.y * 6.1, seed + 7)
            + 0.17 * grain)
            .clamp(0.0, 1.0);
        let line = (noise(q * 2.4 + v3(9.0, 4.0, 1.0)) - 0.5).abs();
        let crack = step(0.030, 0.006, line) * step(0.42, 0.56, noise(q * 1.7));
        Form {
            height: self.depth * (high * high * 1.05 - 0.35 * crack).clamp(0.0, 1.0),
            tone: high,
            hollow: (crack + step(0.62, 0.40, high) * 0.7).min(1.0),
            edge: step(0.80, 0.92, high),
            ..Form::default()
        }
    }

    /// `size` is the room in which one large drop hangs.
    fn drops(&self, u: f32, v: f32, seed: i32) -> Form {
        let mut form = Form::default();
        for (turn, share) in [(0, 1.0), (1, 0.42), (2, 0.20)] {
            let size = self.size * share;
            let (i, j) = ((u / size).floor(), (v / size).floor());
            let of = |k: i32| hash(i as i32, j as i32, seed + k + turn * 50);
            // They gather in some places and have run off in others.
            let wet = step(
                0.40,
                0.66,
                noise(v3(u, v, seed as f32) * (0.32 / self.size)),
            );
            if of(1) > 0.04 + 0.52 * wet {
                continue;
            }
            let r = size * (0.10 + 0.22 * of(2) * of(5));
            let (x, y) = (
                u - (i + 0.5 + (0.5 - r / size) * (of(3) - 0.5)) * size,
                v - (j + 0.5 + (0.5 - r / size) * (of(4) - 0.5)) * size,
            );
            // Heavy ones hang down a little.
            let y = if y > 0.0 { y * 0.82 } else { y * 1.08 };
            let far = (x * x + y * y).sqrt() / r;
            let high = (1.0 - far * far).max(0.0).sqrt() * r * 0.55;
            form.height = form.height.max(high.min(self.depth));
        }
        form
    }

    /// A line of round heads along the sides, and perhaps rows of windows.
    fn rivets(&self, plate: &Cell, near: f32, level: f32, form: &mut Form) {
        let (r, apart) = (self.size * 0.011, self.size * 0.075);
        let from_side = near - self.size * 0.055;
        let along = if (plate.x.min(plate.wide - plate.x)) < (plate.y.min(plate.high - plate.y)) {
            plate.y
        } else {
            plate.x
        };
        let d = nearest(along, apart);
        let far = (d * d + from_side * from_side).sqrt();
        if far < r && level > 0.0 {
            form.height += (r * r - far * far).sqrt() * 0.8;
            form.bare = step(r, r * 0.6, far);
        }
        if self.lit <= 0.0 {
            return;
        }
        let pick = hash(plate.id.0, plate.id.1, self.seed + 300);
        if pick > 0.55 || plate.high < self.size * 0.4 || plate.wide < self.size * 0.6 {
            return;
        }
        let (wide, high) = (self.size * 0.085, self.size * 0.17);
        let (i, j) = ((plate.x / wide).floor(), (plate.y / high).floor());
        let (x, y) = (
            (plate.x / wide - i - 0.5).abs() * wide,
            (plate.y / high - j - 0.5).abs() * high,
        );
        let pane = (wide * 0.27 - x).min(high * 0.17 - y);
        if pane <= 0.0 || near < self.size * 0.10 {
            return;
        }
        form.pane = step(0.0, wide * 0.05, pane);
        form.height -= (pane * 1.3).min(self.size * 0.02).min(form.height);
        let on = hash(plate.id.0 * 31 + i as i32, plate.id.1 * 17 + j as i32, 77);
        // Rooms with light lie side by side.
        let deck = noise(v3(i * 0.35, j * 1.3, plate.id.0 as f32 * 0.7));
        if deck * 0.6 + on * 0.4 < self.lit {
            form.window = form.pane * (0.45 + 0.9 * hash(i as i32, j as i32, plate.id.0));
        }
    }

    /// Paints the surface by its form: dirt in hollows, bare metal at edges,
    /// streaks that run down from openings.
    pub fn paint(&self, form: &Form, p: V3, made: &mut Surface) {
        match self.skin {
            Skin::Hull | Skin::Works | Skin::Cladding => {}
            Skin::Sheet => return self.rust(form, p, made),
            Skin::Cast => return self.weather(form, p, made),
            Skin::Drops => return,
            Skin::Rock => {
                let fine = fbm(p * (17.0 / self.size), 4);
                made.colour = made.colour * (0.50 + 0.55 * form.tone + 0.55 * (fine - 0.4));
                made.colour = made.colour * (1.0 - 0.60 * form.hollow);
                made.rough = (0.72 + 0.35 * (fine - 0.5)).clamp(0.4, 1.0);
                made.bump = V3::default();
                return;
            }
        }
        let cloud = fbm(p * (0.9 / self.size) + v3(3.0, 9.0, 1.0), 4);
        let fine = fbm(p * (9.0 / self.size), 3);
        // Plates come from different years and works.
        made.colour = made.colour * (0.89 + 0.13 * form.tone + 0.34 * (cloud - 0.5));
        made.rough = (made.rough + 0.22 * (form.tone - 0.5) + 0.26 * (fine - 0.5)).clamp(0.14, 1.0);
        if form.tone > 0.955 {
            made.colour = made.colour.mix(v3(0.12, 0.13, 0.145), 0.6);
        }
        let chipped = form.edge * step(0.44, 0.62, fine) + step(0.735, 0.77, fine) * 0.7;
        let bare = form.bare.max(chipped.min(1.0) * 0.85);
        made.colour = made.colour.mix(v3(0.44, 0.435, 0.42), bare);
        made.metal = mix(made.metal, 0.95, bare);
        made.rough = mix(made.rough, 0.34 + 0.2 * fine, bare);
        let streak = fbm(v3(p.x * 2.6, p.y * 0.22, p.z * 2.6) * (6.0 / self.size), 3);
        let dirt = (form.hollow * 0.62 + step(0.54, 0.78, streak) * 0.34 * (0.4 + cloud)).min(0.9);
        made.colour = made.colour.mix(v3(0.030, 0.026, 0.023), dirt);
        made.metal *= 1.0 - dirt * 0.9;
        made.rough = mix(made.rough, 0.92, dirt);
        if form.pane > 0.0 {
            made.colour = made.colour.mix(v3(0.012, 0.016, 0.022), form.pane);
            made.metal *= 1.0 - form.pane;
            made.rough = mix(made.rough, 0.10, form.pane);
            made.glow = made.glow + v3(1.0, 0.74, 0.42) * (form.window * 1.5);
        }
    }
}

/// Streaks that follow the fall of water.
fn runs(p: V3, size: f32) -> f32 {
    fbm(v3(p.x * 15.0, p.y * 1.1, p.z * 15.0) * (1.0 / size), 4)
}

impl Relief {
    fn rust(&self, form: &Form, p: V3, made: &mut Surface) {
        let patch = fbm(p * (1.3 / self.size) + v3(2.0, 7.0, 5.0), 4);
        let fine = fbm(p * (14.0 / self.size), 3);
        let run = runs(p, self.size);
        made.colour = made.colour * (0.74 + 0.42 * form.tone);
        let rust = step(
            0.50,
            0.68,
            patch * 0.55 + run * 0.35 + form.edge * 0.16 + fine * 0.10,
        );
        let young = v3(0.330, 0.128, 0.042);
        let old = v3(0.095, 0.042, 0.022);
        made.colour = made.colour.mix(old.mix(young, fine), rust * 0.92);
        made.metal *= 1.0 - rust;
        made.rough = mix(made.rough + 0.2 * (fine - 0.5), 0.93, rust);
        let dust = step(0.46, 0.75, runs(p + v3(9.0, 0.0, 4.0), self.size * 1.7));
        made.colour = made.colour.mix(v3(0.235, 0.185, 0.140), dust * 0.36);
        made.colour = made.colour * (1.0 - 0.65 * form.hollow);
        made.metal *= 1.0 - dust * 0.5;
    }

    fn weather(&self, form: &Form, p: V3, made: &mut Surface) {
        let cloud = fbm(p * (0.8 / self.size), 4);
        let fine = fbm(p * (22.0 / self.size), 3);
        made.colour = made.colour * (0.66 + 0.30 * form.tone + 0.34 * cloud + 0.20 * fine);
        let run = step(0.50, 0.74, runs(p, self.size * 0.9));
        made.colour = made.colour.mix(v3(0.060, 0.053, 0.046), run * 0.42);
        let stain = step(0.62, 0.80, runs(p + v3(3.0, 1.0, 8.0), self.size * 0.7));
        made.colour = made.colour.mix(v3(0.230, 0.105, 0.045), stain * 0.35);
        made.colour = made.colour.mix(v3(0.040, 0.035, 0.031), form.hollow * 0.8);
        made.rough = (0.78 + 0.24 * fine).clamp(0.6, 1.0);
        made.metal = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steep steps would let a ray jump into the surface.
    #[test]
    fn forms_have_no_walls() {
        for skin in [
            Skin::Hull,
            Skin::Works,
            Skin::Cladding,
            Skin::Sheet,
            Skin::Cast,
            Skin::Drops,
            Skin::Rock,
        ] {
            let relief = Relief {
                skin,
                size: 0.2,
                depth: 0.02,
                seed: 3,
                lit: 0.5,
            };
            let mut steep = 0;
            for index in 0..60_000 {
                let (u, v) = (hash(index, 1, 1) * 4.0, hash(index, 2, 1) * 4.0);
                let e = 0.0002;
                let here = relief.at(u, v, 1).height;
                let there = relief.at(u + e, v, 1).height;
                assert!(
                    (0.0..=relief.depth * 1.3).contains(&here),
                    "{skin:?} {here}"
                );
                if (here - there).abs() / e > 3.0 {
                    steep += 1;
                }
            }
            // Only along thin lines, such as the rims of rivets.
            assert!(steep < 900, "{skin:?}: {steep}");
        }
    }
}
