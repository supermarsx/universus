//! From linear light to the pixels of a file.

use image::{Rgba, RgbaImage};

use crate::math::{exp, mix, pow, step, V3};

/// Colour with the alpha already multiplied in.
pub type Pixel = [f32; 4];

/// A linear picture, later made smaller to every size.
pub struct Linear {
    side: usize,
    pixels: Vec<Pixel>,
    /// Width of the whole picture at the middle of the thing, in the units of
    /// the model; 0 if nobody measured it.
    pub across: f32,
}

impl Linear {
    pub fn new(side: usize, pixels: Vec<Pixel>) -> Linear {
        assert_eq!(pixels.len(), side * side);
        Linear {
            side,
            pixels,
            across: 0.0,
        }
    }

    pub fn side(&self) -> usize {
        self.side
    }

    /// Bright places shine a little on what is beside them.
    pub fn bloom(&mut self, past_outline: bool) {
        let side = self.side;
        let mut bright: Vec<[f32; 3]> = self
            .pixels
            .iter()
            .map(|p| {
                let most = p[0].max(p[1]).max(p[2]);
                let k = (most - 1.6).max(0.0) / most.max(1e-4);
                [p[0] * k, p[1] * k, p[2] * k]
            })
            .collect();
        let radius = (side / 60).max(1);
        // Three box filters are nearly a bell curve.
        for _ in 0..3 {
            bright = blur(&bright, side, radius);
            bright = blur(&bright, side, radius);
        }
        for (p, glow) in self.pixels.iter_mut().zip(bright) {
            let share = if past_outline { 0.7 } else { 0.7 * p[3] };
            // The filter ends somewhere; the light has to be gone before that.
            let most = glow[0].max(glow[1]).max(glow[2]) * share;
            let share = share * step(0.0, 0.10, most);
            let most = most * step(0.0, 0.10, most);
            for (to, from) in p[..3].iter_mut().zip(glow) {
                *to += from * share;
            }
            p[3] = p[3].max(1.0 - exp(-1.5 * most));
        }
    }

    /// The picture at a smaller size, every pixel the mean of its area.
    pub fn at(&self, side: usize, sharpen: f32) -> RgbaImage {
        let ratio = self.side as f32 / side as f32;
        let spans: Vec<Vec<(usize, f32)>> = (0..side)
            .map(|index| {
                let (from, to) = (index as f32 * ratio, (index + 1) as f32 * ratio);
                (from.floor() as usize..(to.ceil() as usize).min(self.side))
                    .map(|at| {
                        let share = to.min(at as f32 + 1.0) - from.max(at as f32);
                        (at, share.max(0.0) / ratio)
                    })
                    .collect()
            })
            .collect();
        // Rows first, then columns, each with the exact share of every pixel.
        let mut between = vec![[0.0_f32; 4]; side * self.side];
        for row in 0..self.side {
            for (column, span) in spans.iter().enumerate() {
                let to = &mut between[row * side + column];
                for (at, share) in span {
                    let tone = toned(self.pixels[row * self.side + at]);
                    for (sum, value) in to.iter_mut().zip(tone) {
                        *sum += value * share;
                    }
                }
            }
        }
        let mut small = vec![[0.0_f32; 4]; side * side];
        for (row, span) in spans.iter().enumerate() {
            for column in 0..side {
                let to = &mut small[row * side + column];
                for (at, share) in span {
                    for (sum, value) in to.iter_mut().zip(between[at * side + column]) {
                        *sum += value * share;
                    }
                }
            }
        }
        let mut picture = RgbaImage::new(side as u32, side as u32);
        for row in 0..side {
            for column in 0..side {
                let pixel = finished(&small, side, column, row, sharpen);
                picture.put_pixel(column as u32, row as u32, Rgba(pixel));
            }
        }
        picture
    }
}

/// Lays a layer over a ground of the same size, as a browser does it.
pub fn laid(ground: &RgbaImage, layer: &RgbaImage) -> RgbaImage {
    let mut both = ground.clone();
    for (to, from) in both.pixels_mut().zip(layer.pixels()) {
        let alpha = f32::from(from[3]) / 255.0;
        for index in 0..3 {
            let mixed = mix(f32::from(to[index]), f32::from(from[index]), alpha);
            to[index] = (mixed + 0.5) as u8;
        }
    }
    both
}

fn finished(small: &[Pixel], side: usize, column: usize, row: usize, sharpen: f32) -> [u8; 4] {
    let here = small[row * side + column];
    let alpha = here[3].clamp(0.0, 1.0);
    if alpha < 0.004 {
        return [0; 4];
    }
    let near = |x: isize, y: isize| {
        let x = (column as isize + x).clamp(0, side as isize - 1) as usize;
        let y = (row as isize + y).clamp(0, side as isize - 1) as usize;
        small[y * side + x]
    };
    let beside = [near(-1, 0), near(1, 0), near(0, -1), near(0, 1)];
    let mut bytes = [0; 4];
    for index in 0..3 {
        let own = here[index] / alpha;
        // Compared as if all were opaque, so that edges get no seam.
        let mean = beside
            .iter()
            .map(|p| if p[3] > 0.02 { p[index] / p[3] } else { own })
            .sum::<f32>()
            * 0.25;
        let value = (own + (own - mean) * sharpen).clamp(0.0, 1.0);
        bytes[index] = (encode(value) * 255.0 + 0.5) as u8;
    }
    bytes[3] = (alpha * 255.0 + 0.5) as u8;
    bytes
}

/// Bright light runs softly into white, colours stay colours.
fn toned(p: Pixel) -> Pixel {
    let a = p[3];
    if a <= 0.0 {
        return [0.0; 4];
    }
    let most = p[0].max(p[1]).max(p[2]) / a;
    let pale = step(1.5, 6.0, most) * 0.45;
    let film = |x: f32| {
        let x = mix(x, most * a, pale) / a * 0.92;
        ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0) * a
    };
    [film(p[0]), film(p[1]), film(p[2]), a]
}

/// Linear light to the values of a picture file.
fn encode(x: f32) -> f32 {
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * pow(x, 1.0 / 2.4) - 0.055
    }
}

/// A box filter along rows; the result is turned, so calling it twice does both.
fn blur(from: &[[f32; 3]], side: usize, radius: usize) -> Vec<[f32; 3]> {
    let mut to = vec![[0.0; 3]; from.len()];
    let share = 1.0 / (2 * radius + 1) as f32;
    for row in 0..side {
        let line = &from[row * side..(row + 1) * side];
        for column in 0..side {
            let mut sum = [0.0; 3];
            for value in &line[column.saturating_sub(radius)..(column + radius + 1).min(side)] {
                for (s, v) in sum.iter_mut().zip(value) {
                    *s += v;
                }
            }
            to[column * side + row] = sum.map(|v| v * share);
        }
    }
    to
}

/// The sum over the rays of one pixel.
#[derive(Debug, Clone, Copy, Default)]
pub struct Look {
    pub samples: f32,
    pub cover: f32,
    pub normal: V3,
    pub near: f32,
    pub mirror: f32,
    pub open: f32,
    pub glow: V3,
}

/// Facts about the surfaces in a picture, beside its colours.
pub struct Maps {
    side: usize,
    pixels: Vec<Look>,
}

impl Maps {
    pub fn new(side: usize, pixels: Vec<Look>) -> Maps {
        assert_eq!(pixels.len(), side * side);
        Maps { side, pixels }
    }

    /// Two opaque pictures of values, not of light, so without any gamma.
    /// Shape: red and green are the normal to the right and up (128 is 0),
    /// blue is nearness. Matter: red is glow, green is how much of a mirror it
    /// is, blue is how open it lies to the sky.
    pub fn at(&self, side: usize) -> [RgbaImage; 2] {
        assert!(
            self.side.is_multiple_of(side),
            "a map gets smaller by whole steps"
        );
        let step = self.side / side;
        let mut small: Vec<Option<[[f32; 3]; 2]>> = (0..side * side)
            .map(|index| {
                let (column, row) = (index % side, index / side);
                let mut sum = Look::default();
                for y in 0..step {
                    for x in 0..step {
                        let one = &self.pixels[(row * step + y) * self.side + column * step + x];
                        sum.samples += one.samples;
                        sum.cover += one.cover;
                        sum.normal = sum.normal + one.normal;
                        sum.near += one.near;
                        sum.mirror += one.mirror;
                        sum.open += one.open;
                        sum.glow = sum.glow + one.glow;
                    }
                }
                let glow = sum.glow * (1.0 / sum.samples);
                let glow = 1.0 - exp(-glow.x.max(glow.y).max(glow.z));
                if sum.cover <= 0.0 {
                    return (glow > 0.004).then_some([[0.5, 0.5, 0.5], [glow, 0.0, 1.0]]);
                }
                let n = sum.normal.unit();
                let share = 1.0 / sum.cover;
                Some([
                    [0.5 + 0.5 * n.x, 0.5 + 0.5 * n.y, sum.near * share],
                    [glow, sum.mirror * share, sum.open * share],
                ])
            })
            .collect();
        // Past the outline the values go on, so that a shader that reads
        // between two pixels finds no seam.
        for _ in 0..4 {
            let before = small.clone();
            for (index, to) in small.iter_mut().enumerate() {
                if to.is_some() {
                    continue;
                }
                let (column, row) = (index % side, index / side);
                let beside = [
                    (column > 0).then(|| index - 1),
                    (column + 1 < side).then(|| index + 1),
                    (row > 0).then(|| index - side),
                    (row + 1 < side).then(|| index + side),
                ];
                *to = beside
                    .into_iter()
                    .flatten()
                    .find_map(|other| before[other])
                    .map(|[shape, matter]| [shape, [0.0, matter[1], matter[2]]]);
            }
        }
        [0, 1].map(|which| {
            RgbaImage::from_fn(side as u32, side as u32, |x, y| {
                let empty = [[0.5, 0.5, 0.5], [0.0, 0.0, 1.0]];
                let values = small[y as usize * side + x as usize].unwrap_or(empty)[which];
                let [r, g, b] = values.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                Rgba([r, g, b, 255])
            })
        })
    }
}
