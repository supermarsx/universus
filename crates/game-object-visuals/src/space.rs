//! Deep space behind the pages: clouds of gas and stars without a colour of
//! their own. The theme gives the colour; a file holds only brightness.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::math::{exp, fbm, hash, mix, noise, pow, sin_cos, step, v3, V3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// The large cloud with lanes of dust before it.
    Nebula,
    /// A thinner one of another shape, for a second colour.
    Veil,
    Stars,
    /// The third of the stars that is warmer than the rest.
    WarmStars,
}

pub const LAYERS: [(&str, Layer); 4] = [
    ("nebula", Layer::Nebula),
    ("veil", Layer::Veil),
    ("stars", Layer::Stars),
    ("stars-warm", Layer::WarmStars),
];

/// Width and height. The upright one is a picture of its own, for phones.
pub const SIZES: [(u32, u32); 3] = [(1920, 1200), (2880, 1800), (960, 1700)];

/// Brightness from 0 to 1, row by row.
pub struct Sky {
    pub wide: usize,
    pub high: usize,
    pub light: Vec<f32>,
}

impl Sky {
    /// As bytes. A fine grain hides the steps between two of them.
    pub fn bytes(&self, grain: f32) -> Vec<u8> {
        self.light
            .iter()
            .enumerate()
            .map(|(index, light)| {
                let (x, y) = ((index % self.wide) as i32, (index / self.wide) as i32);
                // The sum of two gives an even error at every brightness.
                let off = hash(x, y, 31) + hash(x, y, 32) - 1.0;
                (light * 255.0 + 0.5 + off * grain).clamp(0.0, 255.0) as u8
            })
            .collect()
    }
}

pub fn draw(layer: Layer, (wide, high): (u32, u32), threads: usize) -> Sky {
    let (wide, high) = (wide as usize, high as usize);
    let light = match layer {
        Layer::Nebula | Layer::Veil => {
            let upright = high > wide;
            let next = AtomicUsize::new(0);
            let rows: Mutex<Vec<(usize, Vec<f32>)>> = Mutex::new(Vec::with_capacity(high));
            std::thread::scope(|scope| {
                for _ in 0..threads.max(1) {
                    scope.spawn(|| loop {
                        let row = next.fetch_add(1, Ordering::Relaxed);
                        if row >= high {
                            break;
                        }
                        let drawn = (0..wide)
                            .map(|column| {
                                let place = Place::at((column, row), (wide, high), upright);
                                match layer {
                                    Layer::Nebula => place.nebula(),
                                    _ => place.veil(),
                                }
                            })
                            .collect();
                        rows.lock()
                            .expect("a drawing thread failed")
                            .push((row, drawn));
                    });
                }
            });
            let mut rows = rows.into_inner().expect("a drawing thread failed");
            rows.sort_unstable_by_key(|(row, _)| *row);
            rows.into_iter().flat_map(|(_, row)| row).collect()
        }
        Layer::Stars | Layer::WarmStars => stars(layer == Layer::WarmStars, (wide, high)),
    };
    Sky { wide, high, light }
}

struct Place {
    /// From the middle, 1 is half the shorter side.
    p: V3,
    /// 0 to 1 in the picture.
    x: f32,
    y: f32,
}

impl Place {
    fn at((column, row): (usize, usize), (wide, high): (usize, usize), upright: bool) -> Place {
        let (x, y) = (
            (column as f32 + 0.5) / wide as f32,
            (row as f32 + 0.5) / high as f32,
        );
        let half = wide.min(high) as f32 * 0.5;
        let (dx, dy) = (
            (x - 0.5) * wide as f32 / half,
            (0.5 - y) * high as f32 / half,
        );
        // Another part of the sky for phones.
        let part = if upright { 40.0 } else { 0.0 };
        Place {
            p: v3(dx, dy, part),
            x,
            y,
        }
    }

    /// Panels lie in the middle: little happens there.
    fn calm(&self) -> f32 {
        let (x, y) = ((self.x - 0.47) * 1.9, (self.y - 0.52) * 1.6);
        let r = (x * x + y * y).sqrt();
        mix(0.16, 1.0, step(0.25, 0.95, r)) * mix(0.72, 1.12, step(0.35, 1.0, self.x))
    }

    /// Moves a place along slow whirls, so that threads and folds appear.
    fn stirred(p: V3, seed: f32, strength: f32) -> V3 {
        let q = p + v3(seed, seed * 0.7, 0.0);
        let first = v3(
            fbm(q * 0.9 + v3(1.7, 9.2, 0.0), 4) - 0.5,
            fbm(q * 0.9 + v3(8.3, 2.8, 5.0), 4) - 0.5,
            0.0,
        ) * strength;
        let r = q * 1.7 + first * 2.2;
        let second = v3(
            fbm(r + v3(3.1, 4.7, 2.0), 5) - 0.5,
            fbm(r + v3(6.6, 0.4, 7.0), 5) - 0.5,
            0.0,
        ) * (strength * 0.55);
        q + first + second
    }

    /// Thin bright threads where two bodies of gas meet.
    fn threads(p: V3, octaves: u32) -> f32 {
        let (mut sum, mut weight, mut all) = (0.0, 0.5, 0.0);
        let mut q = p;
        for _ in 0..octaves {
            let ridge = 1.0 - (noise(q) * 2.0 - 1.0).abs();
            sum += weight * ridge * ridge * ridge;
            all += weight;
            weight *= 0.56;
            q = v3(1.63 * q.x + 1.21 * q.y, 1.63 * q.y - 1.21 * q.x, q.z + 11.3);
        }
        sum / all
    }

    fn nebula(&self) -> f32 {
        let q = Self::stirred(self.p, 3.4, 1.15);
        let body = fbm(q * 0.62, 7);
        let mass = step(0.40, 0.78, body);
        let thread = Self::threads(q * 1.35, 7);
        // Dust stands before the light and has sharper edges than the gas.
        let dust = Self::stirred(self.p, 11.0, 0.95);
        let lane = step(0.50, 0.63, fbm(dust * 0.95, 8));
        let fine = step(0.47, 0.70, fbm(dust * 3.1, 6));
        let shade = 1.0 - 0.80 * lane - 0.30 * fine * (1.0 - lane);
        // Knots and wisps down to a few pixels.
        let wisp = Self::threads(q * 4.6 + v3(thread, 2.0, 7.0), 7);
        let gas = mass * (0.16 + 1.05 * thread * thread + 0.30 * step(0.62, 0.86, body));
        let gas = gas * (0.52 + 1.15 * wisp);
        let far = 0.05 * fbm(q * 0.4 + v3(2.0, 2.0, 0.0), 3);
        // The theme makes it fainter. A file that uses all its steps still has
        // enough of them afterwards.
        let light = (gas * shade.max(0.05) * 2.1 + far) * self.calm();
        1.0 - exp(-light * 1.25)
    }

    fn veil(&self) -> f32 {
        // Drawn out along a slant, like the edge of an old shell of gas.
        let (s, c) = sin_cos(0.62);
        let p = v3(
            self.p.x * c + self.p.y * s,
            (self.p.y * c - self.p.x * s) * 1.7,
            self.p.z + 17.0,
        );
        let q = Self::stirred(p, 21.0, 0.85);
        let sheet = step(0.44, 0.74, fbm(q * 0.55, 6));
        let folds = Self::threads(q * 0.95 + v3(5.0, 1.0, 3.0), 8);
        let folds = folds * folds * 2.1;
        // Bright knots run softly into white instead of being cut off.
        1.0 - exp(-sheet * (0.12 + 1.05 * folds) * self.calm())
    }
}

/// Many faint stars and few bright ones, denser where the gas is, and a far
/// galaxy near the upper right.
fn stars(warm: bool, (wide, high): (usize, usize)) -> Vec<f32> {
    let mut light = vec![0.0_f32; wide * high];
    let scale = wide.min(high) as f32 / 1200.0;
    let upright = high > wide;
    let count = (wide as f32 * high as f32 / (scale * scale) / 620.0) as i32;
    let mut put = |x: f32, y: f32, radius: f32, power: f32| {
        let reach = (radius * 4.0).ceil().max(2.0) as i32;
        let (cx, cy) = (x.floor() as i32, y.floor() as i32);
        for j in cy - reach..=cy + reach {
            for i in cx - reach..=cx + reach {
                if i < 0 || j < 0 || i >= wide as i32 || j >= high as i32 {
                    continue;
                }
                let (dx, dy) = (i as f32 + 0.5 - x, j as f32 + 0.5 - y);
                let q = (dx * dx + dy * dy) / (radius * radius);
                // A lens gives a sharp core with a wide faint ring of light.
                let shine = power * (exp(-q * 0.9) + 0.018 / (1.0 + q * 0.7));
                let shine = if q > 12.0 { 0.0 } else { shine };
                let at = &mut light[j as usize * wide + i as usize];
                *at = 1.0 - (1.0 - *at) * (1.0 - shine.min(1.0));
            }
        }
    };
    for index in 0..count {
        let of = |k: i32| hash(index, k, if upright { 88 } else { 77 });
        if (of(1) < 1.0 / 3.0) != warm {
            continue;
        }
        let (x, y) = (of(2) * wide as f32, of(3) * high as f32);
        let place = Place::at((x as usize, y as usize), (wide, high), upright);
        let crowd = fbm(Place::stirred(place.p, 3.4, 0.6) * 0.8, 4);
        if of(4) > 0.30 + 1.1 * step(0.35, 0.70, crowd) * (0.4 + 0.6 * place.calm()) {
            continue;
        }
        // Each step in brightness has a few times fewer stars.
        let rank = pow(1.0 - of(5), 0.42);
        let bright = (0.055 / (rank * rank + 0.012)).min(1.0);
        let bright = bright * mix(0.55, 1.0, step(0.3, 0.9, place.calm()));
        let radius = scale * (0.52 + 0.95 * step(0.25, 1.0, bright));
        put(x, y, radius.max(0.62), 0.24 + 0.74 * bright);
    }
    if warm {
        galaxy(&mut light, (wide, high), scale);
    }
    light
}

/// Seen from the side at a slant, so faint that one finds it only by chance.
fn galaxy(light: &mut [f32], (wide, high): (usize, usize), scale: f32) {
    let (x, y) = (0.862 * wide as f32, 0.152 * high as f32);
    let long = 34.0 * scale;
    let (s, c) = sin_cos(0.48);
    let reach = (long * 2.4) as i32;
    for j in -reach..=reach {
        for i in -reach..=reach {
            let (px, py) = (x as i32 + i, y as i32 + j);
            if px < 0 || py < 0 || px >= wide as i32 || py >= high as i32 {
                continue;
            }
            let (a, b) = (
                (i as f32 * c + j as f32 * s) / long,
                (j as f32 * c - i as f32 * s) / (long * 0.30),
            );
            let r = (a * a + b * b).sqrt();
            let grain = 0.72 + 0.56 * fbm(v3(a * 5.0, b * 3.0, 3.0), 4);
            let lane = 1.0 - 0.55 * exp(-(b + 0.34) * (b + 0.34) * 60.0) * exp(-a * a * 1.4);
            let shine = (0.23 * exp(-r * 2.3) * grain + 0.34 * exp(-r * r * 26.0)) * lane;
            let at = &mut light[py as usize * wide + px as usize];
            *at = 1.0 - (1.0 - *at) * (1.0 - shine.min(1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Panels with text lie in the middle.
    #[test]
    fn the_middle_is_calmer_than_the_edges() {
        for layer in [Layer::Nebula, Layer::Veil] {
            let sky = draw(layer, (160, 100), 2);
            let mean = |inside: bool| {
                let (mut sum, mut count) = (0.0, 0.0);
                for (index, light) in sky.light.iter().enumerate() {
                    let (x, y) = (index % 160, index / 160);
                    if ((48..112).contains(&x) && (30..70).contains(&y)) == inside {
                        sum += light;
                        count += 1.0;
                    }
                }
                sum / count
            };
            assert!(mean(true) < 0.6 * mean(false), "{layer:?}");
        }
    }

    #[test]
    fn a_star_is_warm_or_not_and_never_both() {
        let [cold, warm] = [Layer::Stars, Layer::WarmStars].map(|layer| draw(layer, (320, 200), 1));
        let lit = |sky: &Sky| sky.light.iter().filter(|light| **light > 0.3).count();
        assert!(lit(&cold) > lit(&warm) && lit(&warm) > 0);
        let both = cold
            .light
            .iter()
            .zip(&warm.light)
            .filter(|(a, b)| **a > 0.3 && **b > 0.3)
            .count();
        assert!(both * 20 < lit(&warm), "{both}");
    }
}
