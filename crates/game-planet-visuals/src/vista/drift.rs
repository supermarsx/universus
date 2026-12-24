//! A strip of thin cloud that a page lets drift over a landscape. One for all
//! planets: it is white, and the page gives it the colour of the sky it meets.

use crate::globe::det::Det;
use crate::globe::noise::{fbm, Lod};
use crate::math::{smoothstep, Vec3};
use crate::RenderSize;
use image::{Rgba, RgbaImage};
use std::f32::consts::TAU;

/// The right edge continues at the left one. Transparent at the upper and the
/// lower edge, so that it can lie anywhere in the sky.
pub fn render_cloud_strip(size: RenderSize, seed: u32) -> RgbaImage {
    let lod = Lod {
        max_frequency: size.height as f32 * 0.5,
    };
    RgbaImage::from_fn(size.width, size.height, |x, y| {
        let (sine, cosine) = ((x as f32 + 0.5) / size.width as f32 * TAU).sin_cos_det();
        let down = (y as f32 + 0.5) / size.height as f32;
        // Around a cylinder; flat, because cloud seen from below is.
        let p = Vec3::new(cosine * 1.6, down * 2.4, sine * 1.6);
        let bend = fbm(p, 1.3, 3, 0.5, seed ^ 0x11, lod);
        let q = p + Vec3::new(bend * 0.35, bend * 0.12, bend * 0.35);
        let heaps = fbm(q, 1.7, 7, 0.55, seed, lod);
        let gaps = fbm(p, 0.8, 2, 0.5, seed ^ 0x2F, lod);
        let edge = smoothstep(0.0, 0.30, down) * (1.0 - smoothstep(0.62, 1.0, down));
        let cover = smoothstep(0.05, 0.75, heaps + gaps * 0.7) * edge;
        // Darker below, where the light does not reach.
        let light = 1.0 - 0.20 * smoothstep(0.2, 0.9, down) * cover;
        let grey = (light * 255.0 + 0.5) as u8;
        Rgba([grey, grey, grey, (cover * 200.0 + 0.5) as u8])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_has_no_seam_and_ends_softly() {
        let strip = render_cloud_strip(
            RenderSize {
                width: 512,
                height: 96,
            },
            1,
        );
        let alpha = |x: u32, y: u32| i32::from(strip.get_pixel(x, y)[3]);
        let step =
            |from: u32, to: u32| (0..96).map(|y| (alpha(from, y) - alpha(to, y)).abs()).max();
        let usual = (1..512).filter_map(|x| step(x - 1, x)).max().unwrap();
        assert!(step(511, 0).unwrap() <= usual);
        assert!((0..512).all(|x| alpha(x, 0) < 6 && alpha(x, 95) < 6));
        let covered = strip.pixels().filter(|pixel| pixel[3] > 40).count();
        let share = covered as f64 / f64::from(512 * 96);
        assert!((0.10..0.60).contains(&share), "{share:.2} covered");
    }
}
