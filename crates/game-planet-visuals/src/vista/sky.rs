//! The sky over a landscape: scattered light, clouds, stars, moons and rings.

use crate::globe::atmosphere::{exp3, mul3, AtmosphereModel};
use crate::globe::det::Det;
use crate::globe::noise::{exp_fast, fbm, hash_cell, hash_unit3, noise, ridged, Lod};
use crate::globe::rings::Rings;
use crate::globe::{parallel_rows, SUN};
use crate::math::{clamp01, smoothstep, Vec3};
use image::RgbaImage;
use std::f32::consts::{PI, TAU};

/// Irradiance of the sun, matched to the light the globe is drawn with.
const SUNLIGHT: f32 = SUN * PI;
/// Kilometres.
const RADIUS: f32 = 6000.0;
const TOP: f32 = 70.0;

/// Scattering per kilometre at the ground.
#[derive(Debug, Clone, Copy)]
pub(super) struct Air {
    gas: Vec3,
    haze: Vec3,
    haze_loss: Vec3,
    gas_height: f32,
    haze_height: f32,
    forward: f32,
}

impl Air {
    pub(super) fn of(model: &AtmosphereModel, haze: f32) -> Self {
        // The globe's shell is thicker than life. Its vertical depth is what
        // carries over, spread here over realistic heights.
        let (gas_height, haze_height) = (8.0, 1.9);
        let vertical = |v: Vec3, height: f32| v * (height * 1.9);
        Self {
            gas: vertical(model.rayleigh, model.scale_height) * (1.0 / gas_height),
            haze: vertical(model.mie, model.haze_height) * (0.62 * haze / haze_height),
            haze_loss: vertical(model.mie_absorption, model.haze_height)
                * (0.62 * haze / haze_height),
            gas_height,
            haze_height,
            forward: 0.74,
        }
    }

    /// Mixes the colours of the air with grey of the same strength.
    pub(super) fn with_hue(mut self, hue: f32) -> Self {
        for tint in [&mut self.gas, &mut self.haze, &mut self.haze_loss] {
            let mean = (tint.x + tint.y + tint.z) / 3.0;
            *tint = Vec3::splat(mean).lerp(*tint, hue);
        }
        self
    }

    /// The view from the cloud tops of a giant: thin, clear air overhead and
    /// coloured haze only near the decks.
    pub(super) fn above_the_clouds(mut self, tint: Vec3) -> Self {
        self.haze = self.haze * 0.30;
        self.haze_loss = self.haze_loss * 0.30;
        let tinted = mul3(mul3(tint, tint), Vec3::new(0.0034, 0.0038, 0.0044));
        self.gas = self.gas * 0.6 + Vec3::new(0.0012, 0.0026, 0.0050).lerp(tinted, 0.62);
        self
    }

    pub(super) fn is_visible(&self) -> bool {
        self.gas.z + self.haze.x > 1e-6
    }

    /// Share of light that survives `distance` km at about `height` km.
    pub(super) fn clear(&self, distance: f32, height: f32) -> Vec3 {
        let gas = exp_fast(-height.max(0.0) / self.gas_height) * distance;
        let haze = exp_fast(-height.max(0.0) / self.haze_height) * distance;
        exp3(self.loss(gas, haze) * -1.0)
    }

    fn loss(&self, gas: f32, haze: f32) -> Vec3 {
        self.gas * gas + (self.haze + self.haze_loss) * haze
    }

    fn depth(&self, height: f32, mu: f32) -> (f32, f32) {
        let r = RADIUS + height;
        let b = r * mu;
        let top = RADIUS + TOP;
        let exit = -b + (b * b + top * top - r * r).max(0.0).sqrt();
        let (mut gas, mut haze, mut near) = (0.0, 0.0, 0.0);
        const STEPS: usize = 32;
        for step in 0..STEPS {
            let t = (step + 1) as f32 / STEPS as f32;
            let far = exit * t * t;
            let mid = (near + far) * 0.5;
            let h = ((r * r + mid * mid + 2.0 * mid * b).sqrt() - RADIUS).max(-6.0);
            gas += exp_fast((-h / self.gas_height).min(5.0)) * (far - near);
            haze += exp_fast((-h / self.haze_height).min(5.0)) * (far - near);
            near = far;
        }
        (gas, haze)
    }
}

const TURNS: usize = 72;
const LIFTS: usize = 96;

/// Clouds of one sky.
#[derive(Debug, Clone, Copy)]
pub(super) struct Weather {
    /// Share of the sky under heaped cloud, `0..1`.
    pub(super) cover: f32,
    /// Strength of the thin high streaks.
    pub(super) veil: f32,
    /// Height of the cloud base in km.
    pub(super) base: f32,
    pub(super) thickness: f32,
    pub(super) colour: Vec3,
}

/// A planet or moon in the sky.
pub(super) struct Body {
    pub(super) picture: RgbaImage,
    pub(super) centre: Vec3,
    /// Tangent of the angle covered by half the picture.
    pub(super) reach: f32,
}

pub(super) struct RingArch {
    pub(super) rings: Rings,
    pub(super) axis: Vec3,
    pub(super) light: f32,
}

pub(super) struct Sky {
    pub(super) air: Air,
    pub(super) sun: Vec3,
    /// 1 by day; the moonlit night uses a fraction.
    pub(super) strength: f32,
    pub(super) weather: Weather,
    pub(super) bodies: Vec<Body>,
    pub(super) arch: Option<RingArch>,
    pub(super) seed: u32,
    /// Direct sunlight at the ground.
    pub(super) sunlight: Vec3,
    /// Light from the whole upper sky on level ground.
    pub(super) ambient: Vec3,
    /// Colour of the sun, or of moonlight as the eye sees it.
    tint: Vec3,
    table: Vec<Vec3>,
    stars: f32,
    pub(super) night: bool,
}

impl Sky {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        air: Air,
        sun: Vec3,
        strength: f32,
        weather: Weather,
        bodies: Vec<Body>,
        arch: Option<RingArch>,
        seed: u32,
        threads: usize,
    ) -> Self {
        let mut sky = Self {
            air,
            sun,
            strength,
            weather,
            bodies,
            arch,
            seed,
            sunlight: Vec3::splat(SUN * strength),
            tint: if strength < 0.5 {
                Vec3::new(0.74, 0.90, 1.25)
            } else {
                Vec3::splat(1.0)
            },
            ambient: Vec3::ZERO,
            table: vec![Vec3::ZERO; TURNS * LIFTS],
            stars: 1.0,
            night: strength < 0.5,
        };
        if air.is_visible() {
            let (gas, haze) = air.depth(0.0, sun.y);
            sky.sunlight = exp3(air.loss(gas, haze) * -1.0) * (SUN * strength);
            let mut table = std::mem::take(&mut sky.table);
            parallel_rows(&mut table, TURNS, threads, |lift, line| {
                let elevation = lift_to_elevation(lift as f32 / (LIFTS - 1) as f32);
                let (sine, cosine) = elevation.sin_cos_det();
                for (turn, slot) in line.iter_mut().enumerate() {
                    let angle = turn as f32 / (TURNS - 1) as f32 * PI;
                    let c = angle.cos_det();
                    *slot = sky.scatter(cosine * c, sine);
                }
            });
            sky.table = table;
        }
        sky.sunlight = mul3(sky.sunlight, sky.tint);
        let mut total = Vec3::ZERO;
        let mut weights = 0.0;
        for lift in 1..8 {
            for turn in 0..8 {
                let (se, ce) = (lift as f32 / 8.0 * PI * 0.5).sin_cos_det();
                let (st, ct) = (turn as f32 / 8.0 * TAU).sin_cos_det();
                let weight = se * ce;
                total += sky.glow(Vec3::new(ce * ct, se, ce * st)) * weight;
                weights += weight;
            }
        }
        sky.ambient = total * (1.0 / weights);
        let cover = weather.cover;
        // Cloud greys the light from above.
        let grey = sky.sunlight * (0.16 * cover);
        sky.ambient = sky.ambient * (1.0 - cover * 0.35) + grey;
        let bright = sky.glow(Vec3::new(0.3, 0.8, 0.5).normalize());
        let bright = bright.x.max(bright.y).max(bright.z);
        sky.stars = if sky.night {
            1.0 - clamp01(bright * 4.0)
        } else {
            smoothstep(0.030, 0.003, bright) * 0.65
        };
        sky
    }

    /// Light scattered along one direction. `x` points towards the sun's
    /// bearing, `y` up.
    fn scatter(&self, x: f32, y: f32) -> Vec3 {
        let air = &self.air;
        let (sun_y, sun_x) = (self.sun.y, (1.0 - self.sun.y * self.sun.y).max(0.0).sqrt());
        let cos = x * sun_x + y * sun_y;
        let gas_phase = 3.0 / (16.0 * PI) * (1.0 + cos * cos);
        let haze_phase = henyey(cos, air.forward) * 0.82 + 0.18 / (4.0 * PI);
        let top = RADIUS + TOP;
        let b = RADIUS * y;
        let exit = -b + (b * b + top * top - RADIUS * RADIUS).max(0.0).sqrt();
        let (mut gas_sum, mut haze_sum, mut near) = (0.0, 0.0, 0.0);
        let mut light = Vec3::ZERO;
        const STEPS: usize = 28;
        for step in 0..STEPS {
            let t = (step + 1) as f32 / STEPS as f32;
            let far = exit * t * t;
            let mid = (near + far) * 0.5;
            let r = (RADIUS * RADIUS + mid * mid + 2.0 * mid * b).sqrt();
            let h = (r - RADIUS).max(0.0);
            let gas = exp_fast(-h / air.gas_height) * (far - near);
            let haze = exp_fast(-h / air.haze_height) * (far - near);
            gas_sum += gas;
            haze_sum += haze;
            let mu = (mid * cos + RADIUS * sun_y) / r;
            let (sun_gas, sun_haze) = air.depth(h, mu);
            let view = air.loss(gas_sum - gas * 0.5, haze_sum - haze * 0.5);
            let sun = air.loss(sun_gas, sun_haze);
            let once = exp3((view + sun) * -1.0);
            // Light that bounced about arrives from everywhere and loses less.
            let again = exp3((view * 0.55 + sun * 0.20) * -1.0) * 0.55;
            let source = air.gas * (gas * gas_phase) + air.haze * (haze * haze_phase);
            let even = (air.gas * gas + air.haze * haze) * (1.0 / (4.0 * PI));
            light += mul3(source, once) + mul3(even, again);
            near = far;
        }
        mul3(light, self.tint) * (SUNLIGHT * self.strength)
    }

    /// Scattered light alone, without sun, clouds or stars.
    pub(super) fn glow(&self, d: Vec3) -> Vec3 {
        if !self.air.is_visible() {
            return Vec3::ZERO;
        }
        let flat = (d.x * d.x + d.z * d.z).sqrt().max(1e-5);
        let sun_flat = (self.sun.x * self.sun.x + self.sun.z * self.sun.z)
            .sqrt()
            .max(1e-5);
        let cos = (d.x * self.sun.x + d.z * self.sun.z) / (flat * sun_flat);
        let turn = arc_cosine(cos) / PI * (TURNS - 1) as f32;
        let lift = elevation_to_lift(arc_sine(d.y)) * (LIFTS - 1) as f32;
        let (ti, li) = (
            (turn as usize).min(TURNS - 2),
            (lift as usize).min(LIFTS - 2),
        );
        let (tf, lf) = (clamp01(turn - ti as f32), clamp01(lift - li as f32));
        let at = |l: usize, t: usize| self.table[l * TURNS + t];
        at(li, ti)
            .lerp(at(li, ti + 1), tf)
            .lerp(at(li + 1, ti).lerp(at(li + 1, ti + 1), tf), lf)
    }

    /// Everything seen in direction `d`; `pixel` is the size of a pixel in
    /// radians.
    pub(super) fn view(&self, d: Vec3, pixel: f32, jitter: f32) -> Vec3 {
        let (cloud, cover) = self.clouds(d, pixel, jitter);
        self.behind_clouds(d, pixel) * (1.0 - cover) + cloud
    }

    /// The clear sky with sun, stars, rings and moons.
    pub(super) fn behind_clouds(&self, d: Vec3, pixel: f32) -> Vec3 {
        let above = Vec3::new(d.x, d.y.max(0.0), d.z);
        let mut far = Vec3::ZERO;
        if self.stars > 0.01 {
            far += self.starlight(d, pixel) * self.stars;
        }
        let toward = d.dot(self.sun);
        if !self.night {
            // The disc, softened by one pixel, and its glare in the lens.
            let off = arc_cosine(toward);
            let disc = smoothstep(0.0105 + pixel, 0.0105 - pixel, off);
            let glare = 0.0022 / (off * off + 0.0009) + 0.010 / (off + 0.03);
            far += self.sunlight * (disc * 26.0 + glare * 0.10);
        }
        if let Some(arch) = &self.arch {
            let (colour, opacity) = arch.seen(d, self.sun, pixel);
            far = far * (1.0 - opacity) + colour * (opacity * arch.light);
        }
        for body in &self.bodies {
            if let Some((colour, opacity)) = body.seen(d) {
                far = far * (1.0 - opacity)
                    + colour * (opacity * if self.night { 0.8 } else { 1.25 });
            }
        }
        let light = self.glow(above);
        if self.air.is_visible() {
            let (gas, haze) = self.air.depth(0.0, above.y);
            far = mul3(far, exp3(self.air.loss(gas, haze) * -1.0));
        }
        light + far
    }

    fn starlight(&self, d: Vec3, pixel: f32) -> Vec3 {
        let mut light = Vec3::ZERO;
        // A band of far stars and dust across the sky.
        let across = d.dot(Vec3::new(0.55, 0.62, -0.56).normalize());
        let lod = Lod {
            max_frequency: 0.4 / pixel,
        };
        let band = exp_fast(-across * across * 22.0);
        if band > 0.02 {
            let dust = fbm(d, 3.2, 6, 0.58, self.seed ^ 0x71, lod);
            let lanes = ridged(d, 5.5, 5, 0.55, self.seed ^ 0x72, lod);
            let mist = band * clamp01(0.50 + dust * 0.8 - lanes * band * 0.42);
            let tint =
                Vec3::new(0.60, 0.66, 0.85).lerp(Vec3::new(0.95, 0.74, 0.58), clamp01(0.4 + dust));
            light += tint * (mist * 0.030);
        }
        for (layer, cells) in [90.0_f32, 190.0].into_iter().enumerate() {
            let q = d * cells;
            let (cx, cy, cz) = (
                (q.x + 1000.0) as i32,
                (q.y + 1000.0) as i32,
                (q.z + 1000.0) as i32,
            );
            let h = hash_cell(cx, cy, cz, self.seed ^ (0x80 + layer as u32));
            let traits = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
            if traits.x > 0.075 + band * 0.08 {
                continue;
            }
            let site = Vec3::new(cx as f32 - 1000.0, cy as f32 - 1000.0, cz as f32 - 1000.0)
                + hash_unit3(h) * 0.7
                + Vec3::splat(0.15);
            let direction = site.normalize();
            let off = (d - direction).length();
            let size = pixel * 0.62;
            let spot = exp_fast(-off * off / (size * size));
            let magnitude = 0.045 + traits.y.sq().sq().sq().sq() * 0.9;
            let tint = Vec3::new(0.75, 0.84, 1.0).lerp(Vec3::new(1.0, 0.80, 0.60), traits.z);
            light += tint * (spot * magnitude);
        }
        light
    }

    /// Cloud light already weighted by its cover, and the cover.
    pub(super) fn clouds(&self, d: Vec3, pixel: f32, jitter: f32) -> (Vec3, f32) {
        let weather = &self.weather;
        let mut total = Vec3::ZERO;
        let mut clear = 1.0_f32;
        if d.y <= 0.004 {
            return (total, 0.0);
        }
        // Distance to a layer over curved ground.
        let reach = |height: f32| {
            let b = RADIUS * d.y;
            -b + (b * b + 2.0 * RADIUS * height).sqrt()
        };
        let toward = d.dot(self.sun);
        let phase = henyey(toward, 0.72) * 1.5 + henyey(toward, -0.20) * 0.7 + 0.055;
        let lit = self.sunlight * (phase * PI * 0.95);
        let shaded = self.ambient * 0.95 + self.sunlight * 0.045;
        if weather.cover > 0.02 {
            let (near, far) = (reach(weather.base), reach(weather.base + weather.thickness));
            if near < 75.0 {
                const STEPS: usize = 40;
                let step = (far - near).min(16.0) / STEPS as f32;
                let mut distance = near + step * jitter;
                let lod = Lod {
                    max_frequency: 0.45 / (pixel * near).max(1e-5),
                };
                let mut opened = 0.0;
                for _ in 0..STEPS {
                    let p = d * distance;
                    let height = p.y + (p.x * p.x + p.z * p.z) / (2.0 * RADIUS) - weather.base;
                    let rise = height / weather.thickness;
                    let density = self.density(p, rise, lod, 6);
                    if density > 0.002 {
                        let mut shade = 0.0;
                        for hop in [0.10_f32, 0.28, 0.62] {
                            let q = p + self.sun * (hop * weather.thickness);
                            let up = rise + self.sun.y * hop;
                            shade += self.density(q, up, lod, 3) * hop;
                        }
                        let beer = exp_fast(-shade * 11.0) * 0.80 + exp_fast(-shade * 2.6) * 0.20;
                        let edge = 1.0 - exp_fast(-density * 14.0) * 0.45;
                        let colour = lit * (beer * edge) + shaded * (0.55 + 0.45 * clamp01(rise));
                        let opacity = 1.0 - exp_fast(-density * step * 6.0);
                        let through = self.air.clear(distance, 1.0);
                        let veiled = mul3(mul3(colour, weather.colour), through)
                            + mul3(self.glow(d), Vec3::splat(1.0) - through);
                        total += veiled * (clear * opacity);
                        clear *= 1.0 - opacity;
                        opened = 1.0;
                        if clear < 0.02 {
                            break;
                        }
                    }
                    distance += step;
                }
                // Far cloud melts into the haze along the horizon.
                if opened > 0.0 {
                    let fade = smoothstep(75.0, 42.0, near);
                    total = total * fade;
                    clear = 1.0 - (1.0 - clear) * fade;
                }
            }
        }
        if weather.veil > 0.02 {
            let distance = reach(9.0);
            if distance < 170.0 {
                let p = d * distance;
                let q = Vec3::new(
                    p.x * 0.35 + p.z * 0.94,
                    7.7,
                    (p.z * 0.35 - p.x * 0.94) * 3.6,
                );
                let lod = Lod {
                    max_frequency: 0.12 / (pixel * distance),
                };
                let field = fbm(q, 0.040, 7, 0.60, self.seed ^ 0x61, lod)
                    + noise(p * 0.028, self.seed ^ 0x62) * 0.7;
                let thin = smoothstep(0.62 - weather.veil, 1.45, field) * 0.62;
                let thin = thin * smoothstep(170.0, 80.0, distance);
                let colour = mul3(lit * 0.75 + shaded * 0.6, weather.colour);
                let through = self.air.clear(distance * 0.5, 3.0);
                let veiled = mul3(colour, through) + mul3(self.glow(d), Vec3::splat(1.0) - through);
                total += veiled * (clear * thin);
                clear *= 1.0 - thin;
            }
        }
        (total, 1.0 - clear)
    }

    fn density(&self, p: Vec3, rise: f32, lod: Lod, octaves: u32) -> f32 {
        if !(0.0..=1.0).contains(&rise) {
            return 0.0;
        }
        let weather = &self.weather;
        let scale = 0.42 / weather.thickness.max(0.4);
        let q = Vec3::new(p.x, p.y * 1.25, p.z) + Vec3::splat((self.seed & 0xFFF) as f32 * 0.37);
        let field = noise(q * (scale * 0.32), self.seed ^ 0x51) * 0.55
            + fbm(q, scale, octaves, 0.52, self.seed ^ 0x52, lod) * 0.85;
        // Flat below, rounded on top.
        let shape = smoothstep(0.0, 0.10, rise) * (1.0 - rise * rise * 0.9);
        let threshold = 0.62 - weather.cover * 1.05 + (1.0 - shape) * 0.75;
        let thick = clamp01((field - threshold) * 1.5);
        // Edges thin out instead of ending.
        thick * thick * (2.2 - 1.2 * thick)
    }

    /// Share of sunlight that gets through the clouds to a point below them.
    pub(super) fn sun_through_cloud(&self, p: Vec3) -> f32 {
        let weather = &self.weather;
        if weather.cover <= 0.02 {
            return 1.0;
        }
        let lift = weather.base + weather.thickness * 0.35 - p.y;
        let q = p + self.sun * (lift / self.sun.y.max(0.08));
        let lod = Lod { max_frequency: 6.0 };
        let mut thick = 0.0;
        for rise in [0.25_f32, 0.55] {
            thick += self.density(q, rise, lod, 4);
        }
        exp_fast(-thick * 2.4) * 0.85 + 0.15
    }
}

impl RingArch {
    /// Ring colour and opacity in direction `d` for someone on the ground.
    fn seen(&self, d: Vec3, sun: Vec3, pixel: f32) -> (Vec3, f32) {
        let along = d.dot(self.axis);
        if along.abs() < 1e-4 {
            return (Vec3::ZERO, 0.0);
        }
        // The ground stands at (0, 1, 0), one radius from the centre.
        let distance = -self.axis.y / along;
        if distance <= 0.0 {
            return (Vec3::ZERO, 0.0);
        }
        let place = Vec3::Y + d * distance;
        let r = place.length();
        let lod = Lod {
            max_frequency: 0.35 * along.abs() / (pixel * distance).max(1e-6),
        };
        let (matter, tint) = self.rings.matter(r, lod);
        if matter <= 0.0 {
            return (Vec3::ZERO, 0.0);
        }
        let towards = place.dot(sun);
        let shadow = if towards < 0.0 {
            smoothstep(0.97, 1.04, (place - sun * towards).length())
        } else {
            1.0
        };
        let colour = self.rings.tint(tint) * (SUN * 0.42 * shadow + 0.01);
        (colour, matter * 0.92)
    }
}

impl Body {
    fn seen(&self, d: Vec3) -> Option<(Vec3, f32)> {
        let depth = d.dot(self.centre);
        if depth <= 0.2 {
            return None;
        }
        let right = Vec3::Y.cross(self.centre).normalize();
        let up = self.centre.cross(right);
        let scale = 0.5 / (self.reach * depth);
        let u = 0.5 + d.dot(right) * scale;
        let v = 0.5 - d.dot(up) * scale;
        let side = self.picture.width() as f32;
        let (x, y) = (u * side - 0.5, v * side - 0.5);
        if x < 0.0 || y < 0.0 || x >= side - 1.0 || y >= side - 1.0 {
            return None;
        }
        let (ix, iy) = (x as u32, y as u32);
        let (tx, ty) = (x - ix as f32, y - iy as f32);
        let mut sum = [0.0_f32; 4];
        for (dx, dy, weight) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            let pixel = self.picture.get_pixel(ix + dx, iy + dy);
            let alpha = f32::from(pixel[3]) / 255.0 * weight;
            for channel in 0..3 {
                let value = f32::from(pixel[channel]) / 255.0;
                sum[channel] += value * value * alpha;
            }
            sum[3] += alpha;
        }
        if sum[3] <= 0.0 {
            return None;
        }
        let colour = Vec3::new(sum[0], sum[1], sum[2]) * (1.0 / sum[3]);
        Some((colour, sum[3]))
    }
}

fn henyey(cos: f32, g: f32) -> f32 {
    let under = (1.0 + g * g - 2.0 * g * cos).max(1e-4);
    (1.0 - g * g) / (4.0 * PI * under * under.sqrt())
}

/// Elevations are packed towards the horizon, where the colour changes most.
fn lift_to_elevation(t: f32) -> f32 {
    t * t * (PI * 0.5)
}

fn elevation_to_lift(elevation: f32) -> f32 {
    (elevation.max(0.0) / (PI * 0.5)).sqrt().min(1.0)
}

pub(super) fn arc_cosine(x: f32) -> f32 {
    PI * 0.5 - arc_sine(x)
}

fn arc_sine(x: f32) -> f32 {
    let a = x.abs().min(1.0);
    let root = (1.0 - a).sqrt();
    let series = 1.570_728_8 + a * (-0.212_114_4 + a * (0.074_261 - a * 0.018_729_3));
    let value = PI * 0.5 - root * series;
    if x < 0.0 {
        -value
    } else {
        value
    }
}
