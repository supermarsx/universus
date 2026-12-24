//! Contact sheets, to look at many pictures at once.

use image::{Rgba, RgbaImage};

const GAP: u32 = 12;
pub const DARK: [u8; 3] = [11, 16, 24];
pub const LIGHT: [u8; 3] = [238, 241, 245];

fn over(below: [u8; 3], above: Rgba<u8>) -> Rgba<u8> {
    let a = u32::from(above[3]);
    let part = |b: u8, t: u8| ((u32::from(b) * (255 - a) + u32::from(t) * a + 127) / 255) as u8;
    Rgba([
        part(below[0], above[0]),
        part(below[1], above[1]),
        part(below[2], above[2]),
        255,
    ])
}

/// How far two pictures of the same size are apart for somebody who only
/// glances at them on a dark page: 0 is the same picture. Pixels where both
/// show nothing do not count, or small things would all be alike.
pub fn difference(a: &RgbaImage, b: &RgbaImage) -> f32 {
    let (mut sum, mut count) = (0.0, 0.0_f32);
    for (one, other) in a.pixels().zip(b.pixels()) {
        if one[3] < 26 && other[3] < 26 {
            continue;
        }
        let (one, other) = (over(DARK, *one), over(DARK, *other));
        let apart: u32 = (0..3).map(|k| u32::from(one[k].abs_diff(other[k]))).sum();
        sum += apart as f32 / (3.0 * 255.0);
        count += 1.0;
    }
    sum / count.max(1.0)
}

/// Rows of pictures, first all on dark, then all on light if asked for.
pub fn sheet(rows: &[Vec<RgbaImage>], both: bool) -> RgbaImage {
    let height = |row: &Vec<RgbaImage>| row.iter().map(|p| p.height()).max().unwrap_or(0) + GAP;
    let width = |row: &Vec<RgbaImage>| row.iter().map(|p| p.width() + GAP).sum::<u32>() + GAP;
    let wide = rows.iter().map(width).max().unwrap_or(GAP);
    let high = rows.iter().map(height).sum::<u32>() + GAP;
    let halves: &[[u8; 3]] = if both { &[DARK, LIGHT] } else { &[DARK] };
    let mut made = RgbaImage::new(wide * halves.len() as u32, high);
    for (half, ground) in halves.iter().enumerate() {
        let left = wide * half as u32;
        for y in 0..high {
            for x in 0..wide {
                made.put_pixel(left + x, y, Rgba([ground[0], ground[1], ground[2], 255]));
            }
        }
        let mut top = GAP;
        for row in rows {
            let mut from = left + GAP;
            for picture in row {
                for (x, y, pixel) in picture.enumerate_pixels() {
                    made.put_pixel(from + x, top + y, over(*ground, *pixel));
                }
                from += picture.width() + GAP;
            }
            top += height(row);
        }
    }
    made
}
