//! From supersampled colour to the final pixels.

use super::det::Det;
use super::noise::hash_cell;
use super::{parallel_rows, Sample};
use image::RgbaImage;

/// Averages `scale` x `scale` samples per pixel, restores a little crispness,
/// and dithers to eight bits so that dark gradients do not band.
pub(crate) fn resolve(
    samples: &[Sample],
    (width, height): (u32, u32),
    scale: u32,
    seed: u32,
    threads: usize,
) -> RgbaImage {
    let (side, rows, scale) = (width as usize, height as usize, scale as usize);
    let wide = side * scale;
    let mut pixels = vec![[0.0_f32; 4]; side * rows];
    let share = 1.0 / (scale * scale) as f32;
    parallel_rows(&mut pixels, side, threads, |row, line| {
        for (column, pixel) in line.iter_mut().enumerate() {
            for y in 0..scale {
                let start = (row * scale + y) * wide + column * scale;
                for sample in &samples[start..start + scale] {
                    for channel in 0..4 {
                        pixel[channel] += sample[channel] * share;
                    }
                }
            }
        }
    });

    // Small icons lose more contrast to averaging, so they get more back.
    let amount = match width {
        0..=96 => 0.42,
        97..=192 => 0.34,
        193..=384 => 0.26,
        _ => 0.20,
    };
    let mut bytes = vec![0_u8; side * rows * 4];
    parallel_rows(&mut bytes, side * 4, threads, |row, line| {
        for column in 0..side {
            let i = row * side + column;
            let centre = pixels[i];
            let alpha = centre[3];
            if alpha < 1.0 / 512.0 {
                continue;
            }
            let mut colour = [encode(centre[0]), encode(centre[1]), encode(centre[2])];
            let inside = row > 0 && column > 0 && row + 1 < rows && column + 1 < side;
            if inside {
                let around = [i - 1, i + 1, i - side, i + side];
                if alpha > 0.999 && around.iter().all(|&j| pixels[j][3] > 0.999) {
                    for (channel, value) in colour.iter_mut().enumerate() {
                        let blur = around
                            .iter()
                            .map(|&j| encode(pixels[j][channel]))
                            .sum::<f32>()
                            * 0.25;
                        // Limited, so that sharpening never draws an outline.
                        *value += ((*value - blur) * amount).clamp(-0.05, 0.05);
                    }
                }
            }
            if alpha < 0.999 {
                for (channel, value) in colour.iter_mut().enumerate() {
                    *value = encode((centre[channel] / alpha).min(1.0));
                }
            }
            for channel in 0..3 {
                let h = hash_cell(column as i32, row as i32, channel as i32, seed);
                let noise = (h & 0xFFFF) as f32 / 65535.0 - (h >> 16) as f32 / 65535.0;
                line[column * 4 + channel] =
                    (colour[channel] * 255.0 + 0.5 + noise * 0.5).clamp(0.0, 255.0) as u8;
            }
            line[column * 4 + 3] = (alpha * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
    });
    RgbaImage::from_raw(width, height, bytes).expect("four bytes for each pixel")
}

pub(crate) fn encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear.max(0.0) * 12.92
    } else {
        1.055 * linear.pow_det(1.0 / 2.4) - 0.055
    }
}
