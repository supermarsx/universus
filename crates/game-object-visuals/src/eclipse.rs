//! The sign of the game: a planet that a dark body partly covers.

use crate::math::{angle_of, exp, fbm, mix, sin_cos, step, v3, V3};
use crate::picture::{Linear, Pixel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// Seas, land and clouds.
    Living,
    /// Flat bands of colour.
    Graphic,
    /// Dry land in low warm light.
    Desert,
    /// A banded giant of ice.
    Giant,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eclipse {
    pub face: Face,
    /// Middle and radius of the planet; the picture goes from -1 to 1.
    pub planet: (f32, f32, f32),
    /// The same of the dark body in front.
    pub cover: (f32, f32, f32),
    pub light: V3,
    /// Of the air of the planet.
    pub air: V3,
    /// Of the rim and the corona.
    pub rim: V3,
    /// Where on the rim it is brightest, in degrees.
    pub brightest: f32,
    /// Thickness of the rim.
    pub thin: f32,
    pub corona: f32,
}

pub const PROPOSALS: [(&str, Eclipse); 4] = [
    (
        "a-living",
        Eclipse {
            face: Face::Living,
            planet: (-0.10, -0.10, 0.76),
            cover: (0.26, 0.24, 0.58),
            light: v3(-0.55, 0.42, 0.72),
            air: v3(0.30, 0.62, 1.0),
            rim: v3(1.0, 0.62, 0.24),
            brightest: 62.0,
            thin: 0.012,
            corona: 0.55,
        },
    ),
    (
        "b-graphic",
        Eclipse {
            face: Face::Graphic,
            planet: (-0.11, -0.11, 0.80),
            cover: (0.27, 0.27, 0.56),
            light: v3(-0.5, 0.5, 0.7),
            air: v3(0.2, 0.5, 0.9),
            rim: v3(0.95, 0.33, 0.035),
            brightest: 45.0,
            thin: 0.028,
            corona: 0.0,
        },
    ),
    (
        "c-warm",
        Eclipse {
            face: Face::Desert,
            planet: (0.11, -0.08, 0.74),
            cover: (-0.22, 0.17, 0.57),
            light: v3(0.62, 0.30, 0.72),
            air: v3(1.0, 0.52, 0.22),
            rim: v3(1.0, 0.44, 0.10),
            brightest: 142.0,
            thin: 0.013,
            corona: 0.9,
        },
    ),
    (
        "d-cold",
        Eclipse {
            face: Face::Giant,
            planet: (0.07, 0.11, 0.76),
            cover: (-0.20, -0.27, 0.55),
            light: v3(0.35, 0.62, 0.70),
            air: v3(0.40, 0.86, 1.0),
            rim: v3(0.25, 0.72, 1.0),
            brightest: 232.0,
            thin: 0.012,
            corona: 0.6,
        },
    ),
];

impl Eclipse {
    /// Drawn for its size: small ones have less detail and a stronger rim.
    pub fn draw(&self, side: usize) -> Linear {
        let mut sign = *self;
        let pixel = 2.0 / side as f32;
        // The gap and the line of the graphic one are several times as wide.
        let least = if self.face == Face::Graphic {
            0.24
        } else {
            0.62
        };
        sign.thin = sign.thin.max(pixel * least);
        if side <= 48 {
            // Larger in the square, and a clearer bite.
            let grow = 1.10;
            for disc in [&mut sign.planet, &mut sign.cover] {
                *disc = (disc.0 * grow, disc.1 * grow, disc.2 * grow);
            }
            sign.corona *= 0.35;
        }
        let samples = if side <= 64 { 10 } else { 4 };
        let share = 1.0 / (samples * samples) as f32;
        let mut pixels = Vec::with_capacity(side * side);
        for row in 0..side {
            for column in 0..side {
                let mut sum = [0.0; 4];
                for j in 0..samples {
                    for i in 0..samples {
                        let x = (column as f32 + (i as f32 + 0.5) / samples as f32) * pixel - 1.0;
                        let y = 1.0 - (row as f32 + (j as f32 + 0.5) / samples as f32) * pixel;
                        for (to, from) in sum.iter_mut().zip(sign.at(x, y, pixel)) {
                            *to += from * share;
                        }
                    }
                }
                pixels.push(sum);
            }
        }
        Linear::new(side, pixels)
    }

    fn at(&self, x: f32, y: f32, pixel: f32) -> Pixel {
        let (px, py, pr) = self.planet;
        let (cx, cy, cr) = self.cover;
        let (dx, dy) = (x - px, y - py);
        let far = (dx * dx + dy * dy).sqrt();
        let (ex, ey) = (x - cx, y - cy);
        let gap = (ex * ex + ey * ey).sqrt();
        let light = self.light.unit();
        let graphic = self.face == Face::Graphic;

        let (mut colour, mut alpha) = (V3::default(), 0.0);
        if far < pr {
            let n = v3(
                dx / pr,
                dy / pr,
                (1.0 - far * far / (pr * pr)).max(0.0).sqrt(),
            );
            colour = self.ground(n, light, pixel);
            alpha = 1.0;
            if !graphic {
                // Half shadow of the dark body.
                let near = ((gap - cr) / (cr * 0.45)).clamp(0.0, 1.0);
                colour = colour * mix(0.35, 1.0, near.sqrt());
            }
        } else if !graphic {
            let lit = (dx * light.x + dy * light.y) / far;
            let air = exp(-(far - pr) / 0.022) * step(-0.75, 0.6, lit);
            colour = self.air * (air * 0.55);
            alpha = (air * 0.9).min(1.0);
        }

        // The dark body, its rim and the light past it.
        let turn = angle_of(ey, ex) - self.brightest * (std::f32::consts::PI / 180.0);
        let (_, toward) = sin_cos(turn);
        let strong = if graphic {
            1.0
        } else {
            0.10 + 1.5 * step(-0.35, 1.0, toward) * step(-0.35, 1.0, toward)
        };
        if gap < cr {
            let n = v3(
                ex / cr,
                ey / cr,
                (1.0 - gap * gap / (cr * cr)).max(0.0).sqrt(),
            );
            colour = v3(0.0065, 0.0075, 0.012);
            if !graphic && pixel < 0.02 {
                let rough = fbm(n * 4.5 + v3(2.0, 9.0, 4.0), 5);
                colour = colour * (0.45 + 1.3 * rough);
                // A breath of light from the planet beside it.
                let to = v3(px - cx, py - cy, 0.45).unit();
                colour = colour + self.air * (0.020 * n.dot(to).max(0.0) * rough);
            }
            alpha = 1.0;
        } else if self.corona > 0.0 {
            let out = (gap - cr) / cr;
            let (s, c) = sin_cos(angle_of(ey, ex));
            let rays = 0.55 + 0.9 * fbm(v3(c * 3.2, s * 3.2, out * 0.5), 4);
            let glow = (exp(-out * 9.0 / rays) * step(1.0, 0.72, x.abs().max(y.abs())))
                * strong
                * self.corona
                * 0.42;
            colour = colour + self.rim * glow;
            alpha = f32::max(alpha, 1.0 - exp(-1.5 * glow));
        }
        let edge = (gap - cr) / self.thin;
        if graphic {
            // An even line, set off from the planet by a dark gap.
            let line = step(1.6, 1.4, (edge - 2.6).abs() * 1.6);
            let dark = step(4.6, 4.3, edge) * step(-0.2, 0.0, edge);
            if far < pr + self.thin * 1.5 {
                colour = colour * (1.0 - dark);
                alpha *= 1.0 - dark;
            } else {
                colour = colour.mix(self.rim * 1.1, line);
                alpha = f32::max(alpha * (1.0 - dark), line);
            }
            if gap < cr {
                alpha = 1.0;
            }
        } else {
            let line = exp(-edge * edge * if edge < 0.0 { 2.6 } else { 0.9 }) * strong;
            colour = colour
                + self
                    .rim
                    .mix(v3(1.0, 0.97, 0.92), 0.75 * step(0.9, 1.6, line))
                    * (line * 1.1);
            alpha = f32::max(alpha, 1.0 - exp(-2.2 * line));
        }
        [colour.x, colour.y, colour.z, alpha.min(1.0)]
    }

    fn ground(&self, n: V3, light: V3, pixel: f32) -> V3 {
        let day = n.dot(light);
        let lit = step(-0.10, 0.95, day) * 0.82;
        let edge = 1.0 - n.z;
        let detail = if pixel > 0.03 { 2 } else { 6 };
        let half = (light + v3(0.0, 0.0, 1.0)).unit();
        let shine = |k: f32| {
            let s = n.dot(half).max(0.0);
            crate::math::pow(s, k)
        };
        let body = match self.face {
            Face::Living => {
                let height = fbm(n * 1.75 + v3(5.3, 1.1, 2.4), detail);
                let land = step(0.505, 0.535, height);
                let dry = fbm(n * 3.4 + v3(1.0, 8.0, 3.0), detail);
                let green = v3(0.10, 0.20, 0.075).mix(v3(0.44, 0.31, 0.16), step(0.40, 0.62, dry));
                let sea =
                    v3(0.010, 0.055, 0.16).mix(v3(0.02, 0.20, 0.30), step(0.42, 0.51, height));
                let warp = fbm(n * 2.2 + v3(9.0, 4.0, 1.0), 3);
                let cloud = fbm(
                    v3(n.x * 2.4 + warp * 1.4, n.y * 5.0 + warp, n.z * 2.4),
                    detail,
                );
                let cloud = step(0.52, 0.72, cloud) * if pixel > 0.03 { 0.5 } else { 0.95 };
                (sea.mix(green, land) + v3(1.0, 0.95, 0.85) * (shine(70.0) * 0.6 * (1.0 - land)))
                    .mix(v3(0.86, 0.89, 0.93), cloud)
            }
            Face::Graphic => {
                // Three clean steps of light.
                let tone = |at: f32| step(at - 0.012, at + 0.012, day);
                return v3(0.030, 0.105, 0.24)
                    .mix(v3(0.045, 0.27, 0.52), tone(0.25))
                    .mix(v3(0.12, 0.55, 0.82), tone(0.62))
                    .mix(v3(0.62, 0.92, 1.0), tone(0.90));
            }
            Face::Desert => {
                let warp = fbm(n * 2.0 + v3(2.0, 6.0, 1.0), 4);
                let layers = fbm(
                    v3(n.x * 1.6 + warp, n.y * 5.5 + warp * 2.0, n.z * 1.6),
                    detail,
                );
                let base =
                    v3(0.33, 0.10, 0.045).mix(v3(0.86, 0.46, 0.20), step(0.32, 0.66, layers));
                let dark = fbm(n * 3.0 + v3(7.0, 2.0, 5.0), detail);
                base * mix(0.45, 1.0, step(0.34, 0.52, dark))
            }
            Face::Giant => {
                let warp = fbm(n * 3.0 + v3(1.0, 1.0, 6.0), detail);
                let tilt = n.y * 0.93 + n.x * 0.36;
                let band = fbm(v3(1.0, tilt * 6.5 + warp * 0.9, 3.0), 4);
                v3(0.035, 0.16, 0.42)
                    .mix(v3(0.16, 0.62, 0.80), step(0.30, 0.56, band))
                    .mix(v3(0.80, 0.95, 1.0), step(0.58, 0.76, band) * 0.8)
            }
        };
        let rim = edge * edge * (0.4 + 0.6 * edge);
        body * (lit + 0.012) + self.air * (rim * lit * 1.25)
    }
}
