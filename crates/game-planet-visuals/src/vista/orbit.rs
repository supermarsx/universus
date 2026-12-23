//! The planet from orbit, large in the frame, with its moons and the stars.

use super::fade_to;
use crate::globe::det::Det;
use crate::globe::noise::{exp_fast, fbm, floor_i, hash_cell, hash_unit3, ridged, Lod};
use crate::globe::{
    parallel_rows, portrait, resolve, Globe, GlobeFamily, GlobePhase, GlobeScene, Rolls, View,
};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::{PlanetVisualProfile, ProfileSeedInput, RenderExecutionMode, RenderSize};
use image::RgbaImage;

/// Draws the planet from orbit. The left third stays calm, for text. The
/// image is opaque. `development` lights settlements on the dark side.
pub fn render_orbital_view(
    profile: &PlanetVisualProfile,
    size: RenderSize,
    development: u8,
    execution_mode: RenderExecutionMode,
) -> RgbaImage {
    orbital_view_beside(profile, None, size, development, execution_mode)
}

/// With the archetype of the planet that a moon circles.
pub(crate) fn orbital_view_beside(
    profile: &PlanetVisualProfile,
    parent: Option<&str>,
    size: RenderSize,
    development: u8,
    execution_mode: RenderExecutionMode,
) -> RgbaImage {
    if size.width == 0 || size.height == 0 {
        return RgbaImage::new(size.width, size.height);
    }
    let threads = execution_mode.resolved_worker_threads();
    let (width, height) = (size.width as f32, size.height as f32);
    let family = GlobeFamily::of(profile);
    let mut rolls = Rolls::new(profile.seed, 0x0B17);
    let unit = height.min(width * 0.60);
    let radius = unit
        * if profile.ringed {
            rolls.range(0.40, 0.52)
        } else {
            rolls.range(0.62, 0.92)
        };
    let centre = (
        width * rolls.range(0.68, 0.78),
        height
            * if profile.ringed {
                0.52
            } else {
                rolls.range(0.56, 0.78)
            },
    );
    let from_left = rolls.range(0.0, 1.0) < 0.72;
    let sun = Vec3::new(
        rolls.range(0.55, 0.90) * if from_left { -1.0 } else { 1.0 },
        rolls.range(0.18, 0.55),
        rolls.range(0.10, 0.62),
    )
    .normalize();

    let mut picture = space(size, profile.seed, sun, threads);

    let moon_keys = [
        "captured-moon",
        "exomoon",
        "mercury-like",
        "europa-like-ice-ocean",
    ];
    let mut wanted = Vec::new();
    if family == GlobeFamily::Moon {
        // A moon has its planet behind it.
        let parents = [
            "gas-giant",
            "saturn-like",
            "neptune-like-storm-giant",
            "ice-giant",
            "earth-like",
        ];
        let some = parents[rolls.pick(5)];
        wanted.push((
            parent.unwrap_or(some),
            unit * rolls.range(0.20, 0.34),
            (
                width * rolls.range(0.20, 0.36),
                height * rolls.range(0.26, 0.60),
            ),
        ));
    } else {
        for index in 0..[1, 1, 2, 2, 0][rolls.pick(5)] {
            wanted.push((
                moon_keys[rolls.pick(4)],
                unit * rolls.range(0.028, 0.075) / (1.0 + index as f32 * 0.5),
                (
                    width * (rolls.range(0.14, 0.24) + index as f32 * 0.17),
                    height * rolls.range(0.18, 0.55),
                ),
            ));
        }
    }
    for (key, reach, place) in wanted {
        let seed = profile.seed ^ 0x0B17 ^ rolls.pick(1 << 20) as u64;
        let body = PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(seed).with_archetype_key(format!("catalog.archetype.{key}")),
        );
        let body = PlanetVisualProfile {
            ringed: body.ringed && family == GlobeFamily::Moon,
            ..body
        };
        let side = (reach / crate::globe::disc_share(&body)) as u32;
        let image = portrait(&body, side.max(8), sun, threads);
        let half = side as f32 * 0.5;
        blend(
            &mut picture,
            &image,
            (place.0 - half) as i32,
            (place.1 - half) as i32,
        );
    }

    // Only the part of the frame the planet can touch is worked on.
    let reach = radius * if profile.ringed { 1.92 } else { 1.12 };
    let left = (centre.0 - reach).max(0.0) as u32;
    let right = ((centre.0 + reach) as u32 + 1).min(size.width);
    let top = (centre.1 - reach).max(0.0) as u32;
    let bottom = ((centre.1 + reach) as u32 + 1).min(size.height);
    let scale: u32 = if size.height > 900 { 1 } else { 2 };
    let (w, h) = (right - left, bottom - top);
    let view = View {
        width: (w * scale) as usize,
        height: (h * scale) as usize,
        centre: (
            (centre.0 - left as f32) * scale as f32,
            (centre.1 - top as f32) * scale as f32,
        ),
        radius: radius * scale as f32,
        scale: scale as usize,
    };
    let scene = GlobeScene {
        phase: GlobePhase::Day,
        development,
    };
    let samples = Globe::new(profile, view, scene, threads)
        .lit_from(profile, sun)
        .shade();
    let planet = resolve::resolve(&samples, (w, h), scale, profile.seed as u32, threads);
    drop(samples);
    blend(&mut picture, &planet, left as i32, top as i32);
    picture
}

fn blend(picture: &mut RgbaImage, source: &RgbaImage, left: i32, top: i32) {
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    for (x, y, pixel) in source.enumerate_pixels() {
        let (x, y) = (x as i32 + left, y as i32 + top);
        if pixel[3] == 0 || x < 0 || y < 0 || x >= width || y >= height {
            continue;
        }
        let alpha = u32::from(pixel[3]);
        let target = picture.get_pixel_mut(x as u32, y as u32);
        for channel in 0..3 {
            let mixed =
                u32::from(pixel[channel]) * alpha + u32::from(target[channel]) * (255 - alpha);
            target[channel] = ((mixed + 127) / 255) as u8;
        }
    }
}

/// Stars of many sizes over faint gas and dust.
fn space(size: RenderSize, seed: u64, sun: Vec3, threads: usize) -> RgbaImage {
    let mut rolls = Rolls::new(seed, 0x57A2);
    let s = seed as u32 ^ (seed >> 32) as u32;
    let gases = [
        (Vec3::new(0.10, 0.22, 0.46), Vec3::new(0.32, 0.16, 0.42)),
        (Vec3::new(0.06, 0.28, 0.34), Vec3::new(0.14, 0.18, 0.44)),
        (Vec3::new(0.38, 0.17, 0.12), Vec3::new(0.16, 0.14, 0.34)),
        (Vec3::new(0.16, 0.18, 0.30), Vec3::new(0.30, 0.22, 0.18)),
        (Vec3::new(0.08, 0.24, 0.24), Vec3::new(0.34, 0.24, 0.12)),
        (Vec3::new(0.40, 0.10, 0.16), Vec3::new(0.12, 0.20, 0.40)),
        (Vec3::new(0.10, 0.30, 0.16), Vec3::new(0.08, 0.20, 0.34)),
        (Vec3::new(0.36, 0.26, 0.12), Vec3::new(0.34, 0.12, 0.10)),
        (Vec3::new(0.22, 0.24, 0.28), Vec3::new(0.12, 0.16, 0.26)),
    ];
    // The star behind the viewer: from a red dwarf to a hot blue one.
    let stars = [
        Vec3::new(1.0, 0.52, 0.30),
        Vec3::new(1.0, 0.70, 0.44),
        Vec3::new(1.0, 0.86, 0.66),
        Vec3::new(1.0, 0.96, 0.90),
        Vec3::new(0.72, 0.84, 1.0),
    ];
    let star = stars[rolls.pick(stars.len())];
    let (cool, warm) = gases[rolls.pick(gases.len())];
    // Gas close to the star takes on some of its colour.
    let lit = |gas: Vec3| {
        let plain = (gas.x + gas.y + gas.z) / 3.0;
        gas.lerp(star * plain * 1.3, 0.28)
    };
    let (cool, warm) = (lit(cool), lit(warm));
    // From nearly empty space to a bright cloud, thin or broad, at any angle.
    let strength = 0.06 + 0.28 * rolls.range(0.0, 1.0).sq();
    let (tilt_s, tilt_c) = rolls.range(-1.35, 1.35).sin_cos_det();
    let middle = rolls.range(-0.35, 0.40);
    let thin = rolls.range(2.5, 13.0);
    let lanes = rolls.range(0.3, 1.0);
    let crowd = rolls.range(0.7, 1.4);
    let (width, height) = (size.width as usize, size.height as usize);
    // One unit is the height of the picture.
    let pixel = 1.0 / height as f32;
    let lod = Lod {
        max_frequency: 0.4 / pixel,
    };
    let mut samples = vec![[0.0_f32; 4]; width * height];
    parallel_rows(&mut samples, width, threads, |row, line| {
        for (column, slot) in line.iter_mut().enumerate() {
            let x = (column as f32 + 0.5 - width as f32 * 0.5) * pixel;
            let y = (height as f32 * 0.5 - row as f32 - 0.5) * pixel;
            let p = Vec3::new(x * 0.55, y * 0.55, 3.7);
            let across = y * tilt_c + x * tilt_s - middle;
            let bend = fbm(p, 1.4, 3, 0.5, s ^ 0x01, lod) * 0.22;
            let band = exp_fast(-(across + bend) * (across + bend) * thin);
            let swirl = Vec3::new(
                fbm(p, 2.1, 3, 0.5, s ^ 0x02, lod),
                fbm(p, 2.1, 3, 0.5, s ^ 0x03, lod),
                0.0,
            );
            let gas = clamp01(0.42 + fbm(p + swirl * 0.16, 2.2, 8, 0.55, s ^ 0x04, lod));
            let dust = ridged(p + swirl * 0.10, 2.8, 7, 0.55, s ^ 0x05, lod);
            let tint = cool.lerp(warm, clamp01(0.5 + swirl.x * 1.5));
            let veil = band * gas * gas * (1.0 - clamp01(dust * 1.3 - 0.45) * lanes);
            let mut light = Vec3::new(0.0012, 0.0017, 0.0032) + tint * (veil * strength);

            for (layer, cells) in [16.0_f32, 42.0, 105.0].into_iter().enumerate() {
                let (qx, qy) = (x * cells, y * cells);
                let (cx, cy) = (floor_i(qx), floor_i(qy));
                let h = hash_cell(cx, cy, layer as i32, s ^ 0x10);
                let r = hash_unit3(h);
                let t = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
                if t.x > ([0.16, 0.22, 0.20][layer] + band * 0.24) * crowd {
                    continue;
                }
                let off = Vec3::new(
                    qx - cx as f32 - 0.15 - r.x * 0.7,
                    qy - cy as f32 - 0.15 - r.y * 0.7,
                    0.0,
                )
                .length()
                    / cells;
                // Bright stars bloom a little; none is smaller than a pixel.
                let power = [0.9, 0.28, 0.09][layer] * (0.12 + t.y.sq().sq().sq());
                let core = (pixel * 0.62).max(0.00075 * [1.0, 0.7, 0.6][layer]);
                let spot = exp_fast(-(off / core).sq());
                let bloom = 0.012 / (1.0 + (off / (core * 1.8)).sq()) * smoothstep(0.03, 0.0, off);
                let hue = Vec3::new(0.70, 0.82, 1.0).lerp(Vec3::new(1.0, 0.78, 0.56), t.z.sq());
                light += hue * (power * (spot + bloom * f32::from(u8::from(layer == 0))));
            }
            // A breath of light from the side of the sun.
            let near = Vec3::new(x - sun.x * 1.6, y - sun.y * 1.3, 0.0).length();
            light += star * (0.020 * fade_to(near, 1.5));
            *slot = [light.x, light.y, light.z, 1.0];
        }
    });
    resolve::resolve(&samples, (size.width, size.height), 1, s, threads)
}
