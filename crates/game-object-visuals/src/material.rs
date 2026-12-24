//! What surfaces are made of, and the patterns on them.

use crate::math::{fbm, hash, mix, noise, step, v3, V3};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pattern {
    /// Even, with a little wear.
    Plain,
    /// Plates of this size with seams between them.
    Panels(f32),
    /// Plates with rows of small lit windows.
    Windows(f32),
    /// Cells of a solar panel.
    Cells(f32),
    /// Slanted warning stripes.
    Stripes(f32),
    /// Fins close together along x of the part.
    Ribs(f32),
    /// Earth and gravel.
    Ground,
    /// Broken stone.
    Stone,
    /// Light from inside, stronger towards the middle.
    Core,
    /// Light goes through it; the colour is what is left of it on the way.
    Clear,
    /// Metal veins in stone.
    Ore,
    /// Metal that was hot often, most at the back of the part, which is this
    /// long to both sides.
    Burnt(f32),
    /// Metal as it comes out of a mould.
    Poured,
    /// Thin glass: a mirror at a slant, otherwise one looks straight through.
    Pane,
    /// Like `Clear`, with veils and cracks inside, most at the back of the part.
    Flawed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub colour: V3,
    /// Of the second part of the pattern.
    pub second: V3,
    pub metal: f32,
    pub rough: f32,
    pub glow: V3,
    pub pattern: Pattern,
}

const fn material(colour: V3, metal: f32, rough: f32, pattern: Pattern) -> Material {
    Material {
        colour,
        second: colour,
        metal,
        rough,
        glow: v3(0.0, 0.0, 0.0),
        pattern,
    }
}

impl Material {
    pub const fn tinted(mut self, r: f32, g: f32, b: f32) -> Self {
        self.colour = v3(r, g, b);
        self
    }
    pub const fn second(mut self, r: f32, g: f32, b: f32) -> Self {
        self.second = v3(r, g, b);
        self
    }
    pub const fn rough(mut self, rough: f32) -> Self {
        self.rough = rough;
        self
    }
    pub const fn metal(mut self, metal: f32) -> Self {
        self.metal = metal;
        self
    }
    pub const fn pattern(mut self, pattern: Pattern) -> Self {
        self.pattern = pattern;
        self
    }
    pub const fn glowing(mut self, r: f32, g: f32, b: f32) -> Self {
        self.glow = v3(r, g, b);
        self
    }
}

// The common palette: pale ceramic armour, gunmetal, graphite, one warm accent.

/// Pale painted armour plates.
pub const fn armour(size: f32) -> Material {
    material(v3(0.56, 0.60, 0.65), 0.35, 0.42, Pattern::Panels(size))
}
/// Darker structural plates.
pub const fn frame(size: f32) -> Material {
    material(v3(0.20, 0.225, 0.26), 0.55, 0.42, Pattern::Panels(size))
}
pub const fn steel() -> Material {
    material(v3(0.62, 0.65, 0.69), 0.95, 0.28, Pattern::Plain)
}
pub const fn graphite() -> Material {
    material(v3(0.075, 0.085, 0.10), 0.5, 0.45, Pattern::Plain)
}
/// The accent of the whole set.
pub const fn amber() -> Material {
    material(v3(0.86, 0.36, 0.055), 0.15, 0.40, Pattern::Plain)
}
pub const fn copper() -> Material {
    material(v3(0.83, 0.42, 0.24), 0.95, 0.30, Pattern::Plain)
}
pub const fn gold() -> Material {
    material(v3(0.95, 0.66, 0.26), 0.95, 0.27, Pattern::Plain)
}
pub const fn glass() -> Material {
    material(v3(0.02, 0.05, 0.075), 0.0, 0.07, Pattern::Plain)
}
pub const fn concrete() -> Material {
    material(v3(0.36, 0.37, 0.38), 0.0, 0.85, Pattern::Panels(0.22))
}
pub const fn ground() -> Material {
    Material {
        second: v3(0.29, 0.20, 0.145),
        ..material(v3(0.17, 0.125, 0.10), 0.0, 0.95, Pattern::Ground)
    }
}
pub const fn stone() -> Material {
    Material {
        second: v3(0.36, 0.32, 0.29),
        ..material(v3(0.17, 0.155, 0.15), 0.0, 0.9, Pattern::Stone)
    }
}
pub const fn hazard() -> Material {
    Material {
        second: v3(0.05, 0.05, 0.055),
        ..material(v3(0.88, 0.50, 0.06), 0.1, 0.5, Pattern::Stripes(0.07))
    }
}
pub const fn cells() -> Material {
    Material {
        second: v3(0.50, 0.55, 0.62),
        ..material(v3(0.020, 0.055, 0.19), 0.35, 0.16, Pattern::Cells(0.07))
    }
}
pub const fn light(r: f32, g: f32, b: f32) -> Material {
    material(v3(0.02, 0.02, 0.02), 0.0, 0.4, Pattern::Plain).glowing(r, g, b)
}
pub const fn windows(size: f32) -> Material {
    material(v3(0.30, 0.33, 0.37), 0.4, 0.45, Pattern::Windows(size))
}

/// Fuel burns orange, ions blue, folded space violet.
pub const COMBUSTION: V3 = v3(1.0, 0.42, 0.10);
pub const IMPULSE: V3 = v3(0.22, 0.62, 1.0);
pub const HYPERSPACE: V3 = v3(0.62, 0.30, 1.0);

/// A surface at one place, ready for the light.
#[derive(Debug, Clone, Copy)]
pub struct Surface {
    pub colour: V3,
    pub metal: f32,
    pub rough: f32,
    pub glow: V3,
    /// To add to the direction the surface faces, in the frame of the part.
    pub bump: V3,
}

struct Panel {
    /// 0 on a seam, 1 away from it.
    clear: f32,
    /// Points from the seam inwards.
    lean: (f32, f32),
    tone: f32,
}

/// Rows of plates of uneven length, some of them divided again.
fn panel(u: f32, v: f32, size: f32, side: i32, fine: f32) -> Panel {
    let row = (v / size).floor();
    let shift = hash(row as i32, side, 11);
    let length = size * (1.8 + 3.2 * hash(row as i32, side, 12));
    let along = u / length + shift;
    let column = along.floor();
    let mut cell = [(along - column) * length, length, v - row * size, size];
    let mut tone = hash(row as i32, column as i32, side + 20);
    let split = hash(row as i32, column as i32, side + 40);
    if split > 0.55 {
        let part = 0.3 + 0.4 * hash(row as i32, column as i32, side + 60);
        let axis = if split > 0.8 { 2 } else { 0 };
        let edge = cell[axis + 1] * part;
        if cell[axis] < edge {
            cell[axis + 1] = edge;
        } else {
            cell[axis] -= edge;
            cell[axis + 1] -= edge;
            tone = hash(row as i32, column as i32, side + 80);
        }
    }
    let wide = (size * 0.017).max(fine * 0.55);
    let du = cell[0].min(cell[1] - cell[0]);
    let dv = cell[2].min(cell[3] - cell[2]);
    let near = du.min(dv);
    let clear = step(wide * 0.5, wide * 1.3, near);
    let edge = (1.0 - step(wide * 1.1, wide * 2.3, near)) * clear;
    let sign = |at: f32, all: f32| if at * 2.0 < all { -1.0 } else { 1.0 };
    let lean = if du < dv {
        (sign(cell[0], cell[1]) * edge, 0.0)
    } else {
        (0.0, sign(cell[2], cell[3]) * edge)
    };
    Panel { clear, lean, tone }
}

impl Material {
    /// `p` and `n` are place and direction in the frame of the part, `fine` the
    /// width of a pixel there.
    pub fn at(&self, p: V3, n: V3, fine: f32) -> Surface {
        let mut made = Surface {
            colour: self.colour,
            metal: self.metal,
            rough: self.rough,
            glow: self.glow,
            bump: V3::default(),
        };
        // The two directions that lie in the surface.
        let a = n.abs();
        let (u, v, side) = if a.y >= a.x && a.y >= a.z {
            (p.x, p.z, if n.y > 0.0 { 1 } else { 2 })
        } else if a.z >= a.x {
            (p.x, p.y, if n.z > 0.0 { 3 } else { 4 })
        } else {
            (p.z, p.y, if n.x > 0.0 { 5 } else { 6 })
        };
        let in_surface = |du: f32, dv: f32| match side {
            1 | 2 => v3(du, 0.0, dv),
            3 | 4 => v3(du, dv, 0.0),
            _ => v3(0.0, dv, du),
        };
        let wear = fbm(p * 7.0 + v3(3.1, 7.7, 1.9), 3);
        match self.pattern {
            Pattern::Plain => {
                made.rough = (self.rough * (0.85 + 0.3 * wear)).clamp(0.04, 1.0);
            }
            Pattern::Panels(size) | Pattern::Windows(size) => {
                let plate = panel(u, v, size, side, fine);
                let tone = 0.92 + 0.12 * plate.tone + 0.16 * (wear - 0.5);
                // A seam thinner than a pixel is only a shade darker.
                let seam = mix(0.28, 0.58, step(0.004, 0.03, fine / size));
                made.colour = made.colour * tone * mix(seam, 1.0, plate.clear);
                made.rough =
                    (self.rough + 0.16 * (plate.tone - 0.5) + 0.14 * (wear - 0.5)).clamp(0.12, 1.0);
                made.metal *= mix(0.4, 1.0, plate.clear);
                made.bump = in_surface(plate.lean.0, plate.lean.1) * 0.30;
                // A few plates are of bare dark metal.
                if plate.tone > 0.93 {
                    made.colour = made.colour * 0.55;
                    made.metal = 0.8;
                }
                if matches!(self.pattern, Pattern::Windows(_)) && side > 2 {
                    let (wide, high) = (size * 0.24, size * 0.30);
                    let (i, j) = ((u / wide).floor(), (v / high).floor());
                    let (x, y) = (u / wide - i, v / high - j);
                    let lit = hash(i as i32, j as i32, 90 + side);
                    // Lit rooms lie side by side.
                    let floor = noise(v3(i * 0.31, j * 0.9, side as f32 * 7.0));
                    let inside = step(0.10, 0.24, x)
                        * step(0.90, 0.76, x)
                        * step(0.26, 0.38, y)
                        * step(0.82, 0.70, y);
                    if hash(j as i32, side, 91) > 0.25 && inside > 0.0 {
                        let on = if floor + 0.35 * lit > 0.62 { 1.0 } else { 0.0 };
                        made.colour = made.colour.mix(v3(0.015, 0.02, 0.03), inside);
                        made.rough = mix(made.rough, 0.15, inside);
                        let warm =
                            v3(1.0, 0.72, 0.36).mix(v3(0.65, 0.85, 1.0), step(0.7, 0.75, lit));
                        made.glow = made.glow + warm * (inside * on * (0.7 + 0.8 * lit));
                    }
                }
            }
            Pattern::Cells(size) => {
                let (x, y) = (u / size - (u / size).floor(), v / size - (v / size).floor());
                let line = (fine / size * 0.7).max(0.035);
                let near = x.min(1.0 - x).min(y.min(1.0 - y));
                let clear = step(line * 0.4, line * 1.4, near);
                let cell = hash((u / size).floor() as i32, (v / size).floor() as i32, side);
                made.colour = self.second.mix(self.colour * (0.75 + 0.7 * cell), clear);
                made.rough = mix(0.4, self.rough + 0.08 * cell, clear);
            }
            Pattern::Stripes(size) => {
                let t = (u + v) / size;
                let t = (t - t.floor() - 0.5).abs() * 4.0 - 1.0;
                let soft = (fine / size * 3.0).max(0.05);
                made.colour = self.colour.mix(self.second, step(-soft, soft, t));
                made.colour = made.colour * (0.8 + 0.35 * wear);
            }
            Pattern::Ribs(size) => {
                let t = p.x / size - (p.x / size).floor();
                let t = (t - 0.5) * 2.0;
                let visible = step(size * 0.9, size * 0.3, fine);
                made.colour =
                    self.colour * mix(0.72, 1.0 - 0.65 * step(0.45, 1.0, t.abs()), visible);
                made.bump = v3(t * 0.9 * visible, 0.0, 0.0);
            }
            Pattern::Ground => {
                let coarse = fbm(p * 1.9, 5);
                // Bent, or the lattice of the noise would show as rows of spots.
                let bend = v3(fbm(p * 11.0, 3), 0.0, fbm(p * 11.0 + v3(5.0, 1.0, 7.0), 3));
                let small = fbm((p + bend * 0.16) * 47.0 + v3(9.0, 2.0, 4.0), 5);
                let dust = step(0.30, 0.70, coarse * 0.75 + small * 0.25);
                made.colour = self.colour.mix(self.second, dust) * (0.80 + 0.40 * small);
                // Pebbles of all sizes, dark on their lee side.
                let pebble = noise(p * 95.0 + v3(3.0, 0.0, 8.0));
                let shown = step(0.012, 0.004, fine);
                made.colour = made.colour * (1.0 - 0.35 * shown * step(0.68, 0.84, pebble));
                made.bump = self.unevenness(p + bend * 0.16, 47.0, 0.26)
                    + self.unevenness(p, 160.0, 0.30 * shown)
                    + self.unevenness(p, 5.0, 0.08);
            }
            Pattern::Stone => {
                let small = fbm(p * 9.0, 4);
                made.colour = self.colour.mix(self.second, step(0.3, 0.7, small));
                made.bump = self.unevenness(p, 9.0, 0.8);
            }
            Pattern::Ore => {
                let small = fbm(p * 5.0, 4);
                let vein = step(0.55, 0.64, fbm(p * 11.0 + v3(4.0, 1.0, 8.0), 4));
                made.colour = (self.colour * (0.6 + 0.8 * small)).mix(self.second, vein);
                made.metal = mix(0.0, 0.85, vein);
                made.rough = mix(0.92, 0.42 + 0.2 * small, vein);
                made.bump = self.unevenness(p, 7.0, mix(0.9, 0.35, vein));
            }
            Pattern::Burnt(long) => {
                let streak = fbm(v3(p.x * 4.0 / long, p.y * 90.0, p.z * 90.0), 3);
                let t = 0.5 - 0.5 * p.x / long + 0.34 * (streak - 0.5) + 0.12 * (wear - 0.5);
                // The film on hot steel shows each thickness in its own colour.
                let straw = v3(0.52, 0.36, 0.17);
                let violet = v3(0.27, 0.13, 0.25);
                let blue = v3(0.10, 0.17, 0.36);
                let ash = v3(0.115, 0.105, 0.10);
                made.colour = self
                    .colour
                    .mix(straw, step(0.18, 0.42, t) * 0.75)
                    .mix(violet, step(0.42, 0.60, t) * 0.85)
                    .mix(blue, step(0.58, 0.74, t) * 0.85)
                    .mix(ash, step(0.76, 1.0, t) * 0.9);
                made.metal = self.metal * (1.0 - 0.5 * step(0.8, 1.05, t));
                made.rough = (self.rough + 0.22 * (streak - 0.5) + 0.25 * step(0.75, 1.0, t))
                    .clamp(0.12, 0.95);
            }
            Pattern::Poured => {
                let skin = fbm(p * 34.0, 4);
                let flow = fbm(v3(p.x * 2.4, p.y * 9.0, p.z * 5.0) + v3(4.0, 2.0, 7.0), 4);
                let pit = step(0.70, 0.78, noise(p * 62.0)) * step(0.45, 0.6, wear);
                let scale = step(0.50, 0.66, flow * 0.7 + wear * 0.3);
                made.colour = self
                    .colour
                    .mix(v3(0.235, 0.215, 0.205), scale * 0.62)
                    .mix(v3(0.33, 0.20, 0.115), step(0.60, 0.80, flow) * 0.22);
                made.colour = made.colour * (0.86 + 0.28 * skin) * (1.0 - 0.6 * pit);
                made.rough = (self.rough + 0.20 * (skin - 0.5) + 0.26 * scale).clamp(0.14, 0.9);
                made.metal = self.metal * (1.0 - 0.35 * scale) * (1.0 - 0.5 * pit);
                made.bump = self.unevenness(p, 30.0, 0.20) + self.unevenness(p, 8.0, 0.10);
            }
            Pattern::Clear | Pattern::Pane | Pattern::Flawed => {}
            Pattern::Core => {
                let swirl = fbm(p * 5.0 + v3(1.0, 2.0, 3.0), 4);
                made.glow = self.glow * (0.45 + 1.1 * swirl);
            }
        }
        made
    }

    /// Painted or built things show their age, glass, light and earth do not.
    pub fn worn(&self) -> bool {
        self.rough > 0.2
            && !self.clear()
            && self.glow.dot(self.glow) == 0.0
            && !matches!(
                self.pattern,
                Pattern::Ground
                    | Pattern::Stone
                    | Pattern::Ore
                    | Pattern::Core
                    | Pattern::Cells(_)
                    | Pattern::Pane
                    | Pattern::Burnt(_)
                    | Pattern::Poured
            )
    }

    /// Whether light goes through it and is bent.
    pub fn clear(&self) -> bool {
        matches!(self.pattern, Pattern::Clear | Pattern::Flawed)
    }

    /// How often light meets a veil or crack on the way of one unit inside.
    /// Never more than [`Material::THICKEST`]. Clean crystal has none.
    pub fn veil(&self, p: V3) -> f32 {
        if self.pattern != Pattern::Flawed {
            return 0.0;
        }
        // Milky at the root, where it grew fast.
        let root = step(0.10, -0.42, p.x);
        let cloud = step(0.52, 0.80, fbm(p * 7.0 + v3(2.0, 6.0, 1.0), 4));
        // Healed cracks: thin bent sheets that catch the light.
        let bend = fbm(p * 3.1 + v3(7.0, 0.0, 3.0), 3);
        let sheet = (noise(p * v3(3.4, 5.2, 4.4) + v3(bend, 4.0, bend)) - 0.5).abs();
        let crack = step(0.018, 0.003, sheet) * step(0.42, 0.55, noise(p * 5.0));
        (root * (1.5 + 9.0 * cloud) + 0.25 + 3.0 * cloud + 20.0 * crack).min(Self::THICKEST)
    }

    pub const THICKEST: f32 = 24.0;

    fn unevenness(&self, p: V3, scale: f32, strength: f32) -> V3 {
        let e = 0.35;
        let at = |d: V3| fbm(p * scale + d, 3);
        let here = at(V3::default());
        v3(
            here - at(v3(e, 0.0, 0.0)),
            here - at(v3(0.0, e, 0.0)),
            here - at(v3(0.0, 0.0, e)),
        ) * (strength / e)
    }
}
