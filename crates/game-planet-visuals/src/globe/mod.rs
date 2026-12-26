//! The procedural globe.
//!
//! A globe is drawn in screen space, in four passes, each split over threads:
//!
//! 1. *Relief*: the family's ground shape, evaluated on the sphere per sample.
//! 2. *Clouds*: thickness of the cloud layer per sample.
//! 3. *Shading*: normals from the relief, cast shadows, materials, water glint,
//!    cloud light and shadow, then the air in front of it all.
//! 4. *Resolve*: supersamples to pixels, sharpening, dithering.
//!
//! Every sample depends only on the profile and its own position, so the image
//! is the same whatever the thread count.

pub(crate) mod atmosphere;
mod clouds;
#[cfg(test)]
mod coastlines;
pub(crate) mod det;
pub(crate) mod families;
pub(crate) mod features;
pub(crate) mod noise;
pub(crate) mod resolve;
pub(crate) mod rings;
#[cfg(test)]
mod settled;

pub use families::GlobeFamily;

use crate::math::{clamp01, smoothstep, Vec3};
use crate::{
    icon_supersample_for_size, PlanetVisualProfile, RenderExecutionMode, RenderOptions, RenderSize,
};
use atmosphere::{exp3, mul3, Atmosphere};
use clouds::CloudField;
use det::Det;
use families::{GlobeSpec, Relief};
use image::RgbaImage;
use noise::Lod;
use rings::Rings;
use std::sync::Mutex;

/// Part of a cached globe's identity: raise it whenever the pixels change.
pub const GLOBE_RENDERER_VERSION: u32 = 38;

/// Disc radius as a share of the image width. The rest is room for the air.
const DISC_RADIUS: f32 = 0.414;
/// The same for a ringed world, whose rings need the room.
const RINGED_DISC_RADIUS: f32 = 0.272;
/// Height of the cloud layer, exaggerated like the relief.
const CLOUD_HEIGHT: f32 = 0.012;

/// Where the sun stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlobePhase {
    /// Mostly lit, with the terminator in view. The default portrait.
    Day,
    /// Half lit.
    Quarter,
    /// A thin lit edge.
    Crescent,
    /// Crescent with settlement lights.
    Night,
}

impl GlobePhase {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Quarter => "quarter",
            Self::Crescent => "crescent",
            Self::Night => "night",
        }
    }

    pub(crate) fn sun(self) -> Vec3 {
        match self {
            Self::Day => Vec3::new(-0.60, 0.42, 0.68),
            Self::Quarter => Vec3::new(-0.90, 0.40, 0.04),
            Self::Crescent => Vec3::new(-0.74, 0.36, -0.60),
            Self::Night => Vec3::new(-0.62, 0.34, -0.74),
        }
        .normalize()
    }
}

/// What a globe picture shows besides the planet itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlobeScene {
    pub phase: GlobePhase,
    /// How far the player has built up the planet, 0 to
    /// [`MAX_DEVELOPMENT`]. It shows as settlement lights on the dark side.
    pub development: u8,
}

/// The highest development stage that still changes a picture.
pub const MAX_DEVELOPMENT: u8 = 5;

impl From<GlobePhase> for GlobeScene {
    fn from(phase: GlobePhase) -> Self {
        Self {
            phase,
            development: 0,
        }
    }
}

/// Draws a planet as a square image with a transparent background.
pub fn render_globe(
    profile: &PlanetVisualProfile,
    size: u32,
    options: RenderOptions,
    scene: impl Into<GlobeScene>,
    execution_mode: RenderExecutionMode,
) -> RgbaImage {
    if size == 0 {
        return RgbaImage::new(0, 0);
    }
    let scale = globe_supersample(size, options);
    let share = disc_share(profile);
    let threads = execution_mode.resolved_worker_threads();
    let side = (size * scale) as usize;
    let view = View {
        width: side,
        height: side,
        centre: (side as f32 * 0.5, side as f32 * 0.5),
        radius: side as f32 * share,
        scale: scale as usize,
    };
    let linear = Globe::new(profile, view, scene.into(), threads).shade();
    resolve::resolve(&linear, (size, size), scale, profile.seed as u32, threads)
}

/// Disc radius as a share of the image width.
fn disc_share(profile: &PlanetVisualProfile) -> f32 {
    if profile.ringed {
        RINGED_DISC_RADIUS
    } else {
        DISC_RADIUS
    }
}

/// Samples along each side of a pixel. Large globes resolve their detail with
/// fewer of them.
pub fn globe_supersample(size: u32, options: RenderOptions) -> u32 {
    let full = icon_supersample_for_size(
        options,
        RenderSize {
            width: size,
            height: size,
        },
    );
    match size {
        0..=383 => full,
        384..=2048 => full.min(options.supersample.clamp(1, 4) + 1),
        _ => 1,
    }
}

/// A display-referred, premultiplied colour sample.
pub(crate) type Sample = [f32; 4];

/// Where the disc lies in the image, all in samples.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) centre: (f32, f32),
    pub(crate) radius: f32,
    /// Samples along each side of a pixel.
    pub(crate) scale: usize,
}

impl View {
    /// Whether a disc position lies in the picture, clear of its edges. The
    /// view from orbit cuts off a part of the planet.
    fn holds(&self, x: f32, y: f32) -> bool {
        const EDGE: f32 = 0.06;
        let within = |at: f32, length: usize| {
            let at = at / self.radius;
            at > EDGE && at < length as f32 / self.radius - EDGE
        };
        within(self.centre.0 + x * self.radius, self.width)
            && within(self.centre.1 - y * self.radius, self.height)
    }

    /// Disc position of a sample and its squared distance from the centre.
    #[inline(always)]
    fn on_disc(&self, column: usize, row: usize) -> (f32, f32, f32) {
        let x = (column as f32 + 0.5 - self.centre.0) / self.radius;
        let y = (self.centre.1 - row as f32 - 0.5) / self.radius;
        (x, y, x * x + y * y)
    }
}

pub(crate) struct Globe {
    tidally_locked: bool,
    spec: GlobeSpec,
    seed: u64,
    /// Differs between kinds of planet, so that equal seeds do not settle in
    /// equal places.
    colony_seed: u64,
    time_days: f32,
    view: View,
    scene: GlobeScene,
    sun: Vec3,
    starlight: f32,
    /// How much more starlight dark ground gets at night, `1..`.
    adapted: f32,
    rings: Option<Rings>,
    threads: usize,
}

struct Frame {
    view: View,
    relief: Vec<Relief>,
    clouds: Vec<f32>,
    /// The highest ground in view.
    summit: f32,
}

impl Frame {
    /// Bilinear cloud thickness at a disc position.
    fn cloud_at(&self, x: f32, y: f32) -> f32 {
        bilinear(&self.view, x, y, |i| self.clouds[i])
    }

    fn height_at(&self, x: f32, y: f32) -> f32 {
        bilinear(&self.view, x, y, |i| self.relief[i].height)
    }

    /// Change per disc radius to the right and upwards.
    fn gradient(&self, i: usize, at: impl Fn(usize) -> f32) -> (f32, f32) {
        let View { width, height, .. } = self.view;
        let (column, row) = (i % width, i / width);
        let step = self.view.radius * 0.5;
        let right = at(i + usize::from(column + 1 < width));
        let left = at(i - usize::from(column > 0));
        let above = at(if row > 0 { i - width } else { i });
        let below = at(if row + 1 < height { i + width } else { i });
        ((right - left) * step, (above - below) * step)
    }
}

fn bilinear(view: &View, x: f32, y: f32, at: impl Fn(usize) -> f32) -> f32 {
    let fx = (view.centre.0 + x * view.radius - 0.5).clamp(0.0, (view.width - 2) as f32);
    let fy = (view.centre.1 - y * view.radius - 0.5).clamp(0.0, (view.height - 2) as f32);
    let (ix, iy) = (fx as usize, fy as usize);
    let (tx, ty) = (fx - ix as f32, fy - iy as f32);
    let row = iy * view.width;
    let top = at(row + ix) * (1.0 - tx) + at(row + ix + 1) * tx;
    let below = row + view.width;
    let bottom = at(below + ix) * (1.0 - tx) + at(below + ix + 1) * tx;
    top * (1.0 - ty) + bottom * ty
}

/// What an eye does that has grown used to the dark. Basalt, iron, carbon and
/// dark plates give back so little starlight that their night would be a black
/// disc; bright ground needs no help. Seas and glowing ground do not count.
fn adaptation(spec: &GlobeSpec) -> f32 {
    const READABLE: f32 = 0.21;
    // Living worlds have clouds, coasts and snow, and need little help.
    let most = if spec.land_in_view.is_some() {
        1.6
    } else {
        2.4
    };
    // Without air there is neither cloud nor a bright rim to show the shape.
    let bare = if spec.air.is_visible() { 1.0 } else { 2.5 };
    let lod = Lod { max_frequency: 8.0 };
    let mut ground: Vec<f32> = Vec::new();
    for index in 0..240 {
        let p = point_on_sphere(index, 240);
        let material = spec
            .surface
            .material(p, &spec.surface.relief(p, lod), 0.0, lod);
        if material.water < 0.5 && material.glow == Vec3::ZERO {
            let Vec3 { x, y, z } = material.albedo;
            ground.push(x * 0.2126 + y * 0.7152 + z * 0.0722);
        }
    }
    if ground.is_empty() {
        return 1.0;
    }
    ground.sort_by(f32::total_cmp);
    let middle = ground[ground.len() / 2];
    (READABLE / middle.max(1e-4) * bare).clamp(1.0, most)
}

impl Globe {
    pub(crate) fn new(
        profile: &PlanetVisualProfile,
        view: View,
        scene: GlobeScene,
        threads: usize,
    ) -> Self {
        let family = GlobeFamily::of(profile);
        let spec = family.spec(profile, scene.phase.sun());
        let night = scene.phase == GlobePhase::Night;
        let adapted = if night { adaptation(&spec) } else { 1.0 };
        Self {
            tidally_locked: family == GlobeFamily::Eyeball,
            spec,
            seed: profile.seed,
            colony_seed: colony_seed(profile),
            time_days: profile.snapshot_time_days,
            view,
            scene,
            sun: scene.phase.sun(),
            // An empty night has no lights to show its shape, so moon and
            // stars must.
            starlight: if night { 9.0 } else { 1.0 },
            adapted,
            rings: profile.ringed.then(|| Rings::new(profile)),
            threads,
        }
    }

    /// More light on the dark side of a world with air. A globe on a page is
    /// small and reads by its outline; a night that fills the view does not.
    /// Giants have no towns to give their night a shape, and get more.
    pub(crate) fn with_bright_night(mut self) -> Self {
        self.starlight = if self.spec.solid { 6.0 } else { 13.0 };
        self
    }

    /// Lights the globe from `sun` instead of the direction of its phase.
    pub(crate) fn lit_from(mut self, profile: &PlanetVisualProfile, sun: Vec3) -> Self {
        self.sun = sun;
        self.spec = GlobeFamily::of(profile).spec(profile, sun);
        self
    }

    fn pose(&self, turn: f32) -> Pose {
        Pose::new(self.seed, turn, self.rings.is_some())
    }

    /// Turns the globe until it shows a side that is typical of its family.
    /// Otherwise some continental worlds would present only open sea.
    fn portrait(&self, field: &CloudField) -> Pose {
        let Some(target) = self.spec.land_in_view else {
            return self.pose(0.0);
        };
        const TURNS: usize = 12;
        const POINTS: usize = 72;
        let lod = Lod {
            max_frequency: 24.0,
        };
        let sun = GlobePhase::Day.sun();
        let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
        let mut best = (f32::MAX, self.pose(0.0));
        for turn in 0..TURNS {
            let angle = turn as f32 / TURNS as f32 * std::f32::consts::TAU;
            let pose = self.pose(angle);
            let (mut seen, mut total) = (0.0, 0.0);
            for index in 0..POINTS {
                let r = ((index as f32 + 0.5) / POINTS as f32).sqrt() * 0.92;
                let (s, c) = (golden * index as f32).sin_cos_det();
                let n = to_sphere(r * c, r * s);
                let weight = n.dot(sun).max(0.0) * n.z;
                let p = pose.object(n);
                let clear = 1.0 - field.density(p, lod);
                seen += self.spec.surface.land(p, lod) * clear * weight;
                total += weight;
            }
            let miss = (seen / total - target).abs();
            if miss < best.0 {
                best = (miss, pose);
            }
        }
        best.1
    }

    pub(crate) fn shade(&self) -> Vec<Sample> {
        let view = self.view;
        let View { width, height, .. } = view;
        let radius = view.radius;
        let lod = Lod::for_radius(radius, radius / view.scale as f32);
        let field = CloudField::new(self.spec.clouds, self.seed, self.time_days);
        let pose = self.portrait(&field);
        let rings = self.rings.as_ref().map(|rings| rings.placed(pose.rows[1]));
        let sun = self.sun;
        let colony = Colony::new(self, &pose, sun);
        // A few samples past the edge keep the normals there well defined.
        let reach = 1.0 + 3.0 / radius;

        let mut relief = vec![Relief::default(); width * height];
        parallel_rows(&mut relief, width, self.threads, |row, line| {
            for (column, slot) in line.iter_mut().enumerate() {
                let (x, y, r2) = view.on_disc(column, row);
                if r2 < reach * reach {
                    *slot = self.spec.surface.relief(pose.object(to_sphere(x, y)), lod);
                }
            }
        });
        let mut clouds = vec![0.0_f32; width * height];
        if self.spec.clouds.coverage > 0.01 {
            parallel_rows(&mut clouds, width, self.threads, |row, line| {
                for (column, slot) in line.iter_mut().enumerate() {
                    let (x, y, r2) = view.on_disc(column, row);
                    if r2 < reach * reach {
                        *slot = field.density(pose.object(to_sphere(x, y)), lod);
                    }
                }
            });
        }

        let summit = relief.iter().fold(0.0_f32, |top, r| top.max(r.height));
        let frame = Frame {
            view,
            relief,
            clouds,
            summit,
        };
        let air = Atmosphere::new(self.spec.air);
        let mut out = vec![[0.0_f32; 4]; width * height];
        parallel_rows(&mut out, width, self.threads, |row, line| {
            let mut shared = None;
            for (index, slot) in line.iter_mut().enumerate() {
                let (x, y, r2) = view.on_disc(index, row);
                let r = r2.sqrt();
                let cover = clamp01((1.0 - r) * radius + 0.5);
                let ring = rings
                    .as_ref()
                    .and_then(|rings| rings.sample(x, y, sun, lod));
                if cover <= 0.0 && r >= air.model.top() && ring.is_none() {
                    continue;
                }
                // Away from the limb the air changes slowly: one evaluation
                // serves all samples of a pixel in this row.
                let light = match shared {
                    Some((until, light)) if index < until => light,
                    _ if r < 0.96 => {
                        let half = (view.scale - 1) as f32 * 0.5 / radius;
                        let light = air.view(x + half, y, sun);
                        shared = Some((index + view.scale, light));
                        light
                    }
                    _ => air.view(x, y, sun),
                };
                let mut colour = light.scattered;
                if cover > 0.0 {
                    let i = row * width + index;
                    let n = to_sphere(x, y);
                    let ring_shade = rings
                        .as_ref()
                        .map_or(1.0, |rings| rings.light_through(n, sun, lod));
                    let ground =
                        self.ground(&frame, &air, &pose, sun, lod, i, n, ring_shade, &colony);
                    colour = colour * (0.35 + 0.65 * ring_shade)
                        + mul3(ground, light.transmittance) * cover;
                }
                let mut solid = cover;
                if let Some(ring) = ring {
                    let hidden = if ring.in_front { 1.0 } else { 1.0 - cover };
                    let share = ring.opacity * hidden;
                    if ring.in_front {
                        colour = colour * (1.0 - share) + ring.colour * share;
                    } else {
                        // Seen through the air that lies in front of it.
                        colour += mul3(ring.colour * share, light.transmittance);
                    }
                    solid += (1.0 - solid) * share;
                }
                let shown = tone_map(colour * self.spec.exposure, self.spec.saturation);
                // Outside the disc the air glows over whatever lies behind it.
                let glow = shown.x.max(shown.y).max(shown.z);
                let alpha = (solid + (1.0 - solid) * glow).clamp(0.0, 1.0);
                *slot = [shown.x, shown.y, shown.z, alpha];
            }
        });
        out
    }

    /// Light leaving the ground and clouds at one sample, before the air.
    #[allow(clippy::too_many_arguments)]
    fn ground(
        &self,
        frame: &Frame,
        air: &Atmosphere,
        pose: &Pose,
        sun: Vec3,
        lod: Lod,
        i: usize,
        n: Vec3,
        ring_shade: f32,
        colony: &Colony,
    ) -> Vec3 {
        let relief = &frame.relief[i];
        let (gx, gy) = frame.gradient(i, |i| frame.relief[i].height);
        let ground_slope = tangent(n, gx, gy) * self.spec.relief_scale;
        let slope = ground_slope.length();
        // Very steep samples only occur where the limb is badly foreshortened.
        let limb = 0.35 + 0.65 * smoothstep(0.05, 0.50, n.z);
        let ground_slope = ground_slope * (limb / (1.0 + slope * 0.28));
        let normal = (n - ground_slope).normalize();
        let slope = slope.min(3.0);

        let p = pose.object(n);
        let material = self.spec.surface.material(p, relief, slope, lod);

        let mu = n.dot(sun);
        let sunlight = air.sun_transmittance(mu) * (SUN * ring_shade);
        let facing = smoothstep(-0.075, 0.03, mu);
        let facet = normal.dot(sun).max(0.0) * facing;
        let mut visible = 0.0;
        if facet > 0.0 {
            // At the very limb the samples are too sparse to cast a shadow.
            let known = smoothstep(0.06, 0.26, n.z);
            visible = 1.0 - known * (1.0 - self.terrain_shadow(frame, n, relief.height, sun));
        }
        let mut cloud_shade = 1.0;
        if self.spec.clouds.coverage > 0.01 && mu > -0.05 {
            let reach = CLOUD_HEIGHT * 1.35 / mu.max(0.13);
            let above = (n + sun * reach).normalize();
            let thickness = frame.cloud_at(above.x, above.y);
            cloud_shade = 1.0 - thickness * self.spec.clouds.opacity * 0.74;
        }

        // Dust scatters light back, which flattens the falloff to the limb.
        let regolith = self.spec.regolith;
        let lambert = facet;
        let lunar = 1.55 * facet / (facet + n.z.max(0.0) + 0.12);
        let diffuse = lambert + (lunar.min(facet * 1.8) - lambert) * regolith;

        let sky = self.sky_light(air, mu, normal, n);
        let cavity = self.cavity(frame, n, relief.height);
        let direct = sunlight * (diffuse * visible * cloud_shade * cavity);
        let mut colour = mul3(material.albedo, direct + sky * cavity);

        if material.water > 0.01 {
            if facing > 0.0 {
                let glint = self.glint(p, n, sun, lod);
                let clear = cloud_shade.sq() * facing;
                colour += sunlight * (glint * material.water * clear);
            }
            // Water mirrors the sky at grazing angles.
            let grazing = pow5(1.0 - n.z) * 0.55 * material.water;
            colour += sky * grazing;
        }

        let thickness = frame.clouds[i];
        let mut cover = 0.0;
        if thickness > 0.002 {
            let (lit, opacity) = self.cloud_light(frame, n, i, thickness, sun, mu);
            cover = opacity;
            let cloud = self.spec.clouds.colour;
            let cloud_colour = mul3(cloud, sunlight * (lit * facing) + sky * 1.25);
            colour = colour.lerp(cloud_colour, opacity);
        }

        let clear = 1.0 - thickness * 0.7;
        colour += material.glow * clear;
        let dark = smoothstep(0.02, -0.16, mu);
        if dark > 0.0 {
            // Nobody lives on a world without a colony, so nothing shines there
            // but the ground itself and the sky.
            colour += self.aurora(p, lod) * (dark * (1.0 - cover * 0.5));
            // Low ground beside the sea; dry worlds have no coast.
            let coast = if self.spec.land_in_view.is_some() {
                noise::exp_fast(-relief.height * 26.0)
            } else {
                0.25
            };
            let wild = self.spec.uninhabitable(&material);
            colour += colony.light(p, wild, coast, cover, lod) * dark;
        }
        colour
    }

    /// Thin curtains of light around the poles of worlds with clear air.
    fn aurora(&self, p: Vec3, lod: Lod) -> Vec3 {
        let fits = self.spec.solid && self.spec.land_in_view.is_some() && !self.spec.veiled;
        let height = p.y.abs();
        if !fits || !(0.72..0.985).contains(&height) {
            return Vec3::ZERO;
        }
        let s = self.colony_seed as u32 ^ 0xA0;
        let wave = noise::fbm(p, 2.6, 3, 0.5, s, lod) * 0.075;
        let off = (height - 0.885 - wave) / 0.030;
        let band = noise::exp_fast(-off * off);
        let rays = noise::ridged(Vec3::new(p.x, p.y * 0.2, p.z), 13.0, 3, 0.5, s ^ 1, lod);
        let part = smoothstep(-0.25, 0.35, noise::fbm(p, 1.7, 2, 0.5, s ^ 2, lod));
        let green = Vec3::new(0.030, 0.150, 0.085);
        let violet = Vec3::new(0.060, 0.035, 0.110);
        let hue = green.lerp(violet, smoothstep(-0.4, 1.2, off));
        hue * (band * part * (0.35 + 0.65 * rays) * 0.55)
    }

    /// Light from the sky and the stars.
    fn sky_light(&self, air: &Atmosphere, mu: f32, normal: Vec3, n: Vec3) -> Vec3 {
        // Not physical: enough light to keep the dark side readable against
        // a dark page, a little stronger towards the limb.
        let rim = 1.0 - n.z;
        let stars = Vec3::new(0.0560, 0.0640, 0.0820) * (0.75 * self.adapted + 1.5 * rim * rim);
        if !air.model.is_visible() {
            // No air and no colony: only the stars show the ground.
            return stars * 1.6;
        }
        let stars = stars * (0.18 * self.starlight);
        let day = smoothstep(-0.16, 0.45, mu);
        let model = &air.model;
        let vertical = model.rayleigh * model.scale_height + model.mie * model.haze_height;
        let tint = Vec3::splat(1.0) - exp3(vertical * -1.6);
        let up = 0.65 + 0.35 * normal.dot(n);
        stars + mul3(tint, Vec3::splat(SUN * 0.36)) * (day * up)
    }

    /// Hollows are darker and crests lighter, at two scales. This carries the
    /// relief where the sun stands high and slopes alone hardly show.
    fn cavity(&self, frame: &Frame, n: Vec3, height: f32) -> f32 {
        let mut hollow = 0.0;
        for (reach, share) in [(0.010, 1.0), (0.030, 0.5)] {
            // Along and across the limb direction, shortened as it is seen.
            let flat = (n.x * n.x + n.y * n.y).sqrt().max(1e-3);
            let (ux, uy) = (n.x / flat, n.y / flat);
            let near = reach * n.z.max(0.12);
            let around = frame.height_at(n.x + ux * near, n.y + uy * near)
                + frame.height_at(n.x - ux * near, n.y - uy * near)
                + frame.height_at(n.x - uy * reach, n.y + ux * reach)
                + frame.height_at(n.x + uy * reach, n.y - ux * reach);
            hollow += (around * 0.25 - height) * self.spec.relief_scale / reach * share;
        }
        let edge = smoothstep(0.04, 0.35, n.z);
        (1.0 - hollow * 1.5 * edge).clamp(0.55, 1.35)
    }

    /// Share of the sun that passes the surrounding terrain, `0..1`.
    fn terrain_shadow(&self, frame: &Frame, n: Vec3, height: f32, sun: Vec3) -> f32 {
        // Relief is exaggerated for shading. Full-height shadows would then
        // swallow whole valleys, so they are cast from lower ground.
        let scale = self.spec.relief_scale * 0.62;
        let start = n * (1.0 + height * scale);
        let mut distance = 1.8 / frame.view.radius;
        let mut clear = 1.0_f32;
        // Short steps: long ones skip narrow ridges, and a low sun then draws
        // their shadows as a row of teeth.
        let longest = 1.4 / frame.view.radius;
        while distance <= 0.22 {
            let q = start + sun * distance;
            if q.z <= 0.0 || q.x * q.x + q.y * q.y >= 1.0 {
                break;
            }
            // The ground below `q` is seen where the radius through it pierces
            // the sphere, not straight behind it on the screen.
            let length = q.length();
            // From here on nothing is high enough to reach the ray.
            if (length - 1.0 - frame.summit * scale) * 11.0 > distance * 0.5 {
                break;
            }
            let ground = 1.0 + frame.height_at(q.x / length, q.y / length) * scale;
            let margin = (length - ground) / distance;
            clear = clear.min(0.5 + margin * 11.0);
            if clear <= 0.0 {
                return 0.0;
            }
            distance += (distance * 0.20).min(longest);
        }
        smoothstep(0.0, 1.0, clear)
    }

    /// Sun reflected by waves. Wind roughens some of the water more.
    fn glint(&self, p: Vec3, n: Vec3, sun: Vec3, lod: Lod) -> f32 {
        let half = (sun + Vec3::new(0.0, 0.0, 1.0)).normalize();
        let nh = n.dot(half).max(0.0);
        if nh < 0.70 {
            return 0.0;
        }
        let seed = self.seed as u32 ^ 0x06C1;
        let wind = noise::fbm(p, 4.0, 5, 0.6, seed, lod);
        let chop = noise::fbm(p, 46.0, 3, 0.7, seed ^ 0x5, lod);
        let alpha = (0.165 + wind * 0.075).clamp(0.09, 0.28);
        let a2 = alpha * alpha;
        let d = nh * nh * (a2 - 1.0) + 1.0;
        let lobe = a2 / (std::f32::consts::PI * d * d);
        let fresnel = 0.021 + 0.979 * pow5(1.0 - half.z);
        let shine = lobe * fresnel / (4.0 * n.z.max(0.25));
        // Ends smoothly where the early return above cuts the lobe off.
        let shine = shine / (1.0 + shine * 0.8) * smoothstep(0.70, 0.84, nh);
        shine * (1.0 + chop * 0.22).max(0.15) * (1.75 + wind * 0.9).max(0.6)
    }

    /// Brightness and opacity of the cloud at one sample.
    fn cloud_light(
        &self,
        frame: &Frame,
        n: Vec3,
        i: usize,
        thickness: f32,
        sun: Vec3,
        mu: f32,
    ) -> (f32, f32) {
        let (gx, gy) = frame.gradient(i, |i| frame.clouds[i]);
        let bulge = tangent(n, gx, gy) * 0.011;
        let bulge = bulge * (1.0 / (1.0 + bulge.length() * 0.7));
        let normal = (n - bulge).normalize();
        // Thicker cloud between here and the sun leaves this part in shade.
        let mut shade = 0.0;
        for hop in 1..=5 {
            let distance = 0.0055 * hop as f32 * (1.0 + hop as f32 * 0.35);
            let q = n + tangent_of(n, sun) * distance;
            shade += (frame.cloud_at(q.x, q.y) - thickness * 0.92).max(0.0);
        }
        let shade = (-shade * 0.85).exp_det();
        let facet = normal.dot(sun).max(0.0) * 0.72 + mu.max(0.0) * 0.28;
        let lit = facet * (0.42 + 0.58 * shade) * 0.76;
        let opacity = 1.0 - (-thickness * 3.6).exp_det();
        (lit, clamp01(opacity * 1.03) * self.spec.clouds.opacity)
    }
}

/// Lights of the player's own settlements. They gather around a few sites that
/// face the viewer from the dark side.
struct Colony {
    sites: Vec<(Vec3, f32)>,
    seed: u32,
    /// The settlements lie under a closed cloud deck.
    veiled: bool,
}

fn colony_seed(profile: &PlanetVisualProfile) -> u64 {
    // FNV-1a over the archetype.
    let kind = profile
        .archetype_key
        .bytes()
        .fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
        });
    profile.seed ^ kind
}

impl Colony {
    fn new(globe: &Globe, pose: &Pose, sun: Vec3) -> Self {
        let mut colony = Self {
            sites: Vec::new(),
            seed: globe.colony_seed as u32 ^ 0x0C01,
            veiled: globe.spec.veiled,
        };
        let stage = globe.scene.development.min(MAX_DEVELOPMENT);
        if stage == 0 || !globe.spec.solid {
            return colony;
        }
        let mut rolls = Rolls::new(globe.colony_seed, 0xC017);
        let lod = Lod {
            max_frequency: 24.0,
        };
        // At night most of the disc is open to towns, and they go where the
        // picture shows them. The dark strip of the day is too narrow for that:
        // the towns of all planets would crowd into the same corner.
        let night = sun.z < 0.0;
        for _ in 0..if globe.tidally_locked { 2400 } else { 400 } {
            // Every stage adds sites and keeps the earlier ones.
            if colony.sites.len() >= 12 + usize::from(stage) * 6 {
                break;
            }
            let (x, y) = (rolls.range(-0.9, 0.9), rolls.range(-0.9, 0.9));
            let size = rolls.range(0.045, 0.085);
            if x * x + y * y > 0.80 || (night && !globe.view.holds(x, y)) {
                continue;
            }
            let n = to_sphere(x, y);
            let mu = n.dot(sun);
            // On a locked planet the habitable strip is just inside the night rim.
            if globe.tidally_locked && !(-0.16..-0.06).contains(&mu) {
                continue;
            }
            let p = pose.object(n);
            // On living worlds towns lie on dry land without ice.
            let surface = &globe.spec.surface;
            let dry = globe.spec.land_in_view.is_none() || {
                let ground = surface.material(p, &surface.relief(p, lod), 0.0, lod);
                surface.land(p, lod) > 0.5 && globe.spec.uninhabitable(&ground) < 0.3
            };
            // The middle of the night lies far from the sun. A limit there kept
            // all towns in a narrow band beside the light.
            let deepest = if night { -1.0 } else { -0.75 };
            if mu >= deepest && mu < -0.06 && dry {
                colony
                    .sites
                    .push((p, size * (0.7 + 0.20 * f32::from(stage))));
            }
        }
        colony
    }

    /// `cover` is the share of the ground that cloud hides; it only dims.
    /// People live along the coast and along the roads between towns.
    /// `wild` is 1 where nobody can live.
    fn light(&self, p: Vec3, wild: f32, coast: f32, cover: f32, lod: Lod) -> Vec3 {
        let mut people = 0.0_f32;
        for (site, size) in &self.sites {
            let offset = p - *site;
            let near = offset.dot(offset) / (size * size);
            if near < 7.0 {
                people += noise::exp_fast(-near) - 0.001;
            }
        }
        if people <= 0.0 {
            return Vec3::ZERO;
        }
        let people = people.min(1.0) * (1.0 - wild);
        let warm = Vec3::new(1.0, 0.62, 0.29);
        if self.veiled {
            return warm * (people * people * 0.045);
        }
        // Land that nobody wants breaks up the round reach of a settlement.
        let region = noise::fbm(p, 8.5, 5, 0.58, self.seed ^ 0x51, lod);
        let used = smoothstep(-0.22, 0.30, region + coast * 0.34 - 0.06);
        let people = people * used;
        let roads = noise::ridged(p, 15.0, 3, 0.5, self.seed ^ 0x52, lod);
        let threads = smoothstep(0.80, 0.97, roads).max(coast * coast * 0.85);
        let points = features::towns(p, 0.16 + people * 0.40 + threads * 0.44, self.seed, lod);
        let open = 1.0 - cover;
        let glow = 0.012 + 0.030 * threads + 0.045 * points.min(1.0);
        warm * (people * (glow + points * 1.5) * open * open)
    }
}

/// Sunlight at the planet. Together with the exposure this puts light ground
/// just under white.
pub(crate) const SUN: f32 = 3.1;

/// Surface gradient of a field known on the screen.
fn tangent(n: Vec3, gx: f32, gy: f32) -> Vec3 {
    let g = Vec3::new(gx, gy, 0.0);
    g - n * g.dot(n)
}

fn tangent_of(n: Vec3, direction: Vec3) -> Vec3 {
    direction - n * direction.dot(n)
}

fn to_sphere(x: f32, y: f32) -> Vec3 {
    let r2 = x * x + y * y;
    if r2 >= 0.9999 {
        let r = r2.sqrt();
        return Vec3::new(x / r, y / r, 0.01).normalize();
    }
    Vec3::new(x, y, (1.0 - r2).sqrt())
}

/// Filmic curve with a gentle shoulder that keeps hue in bright areas.
pub(crate) fn tone_map(colour: Vec3, saturation: f32) -> Vec3 {
    let curve = |x: f32| {
        let x = x.max(0.0) * 0.52;
        ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).min(1.0)
    };
    let luma = |c: Vec3| c.x * 0.2126 + c.y * 0.7152 + c.z * 0.0722;
    let per_channel = Vec3::new(curve(colour.x), curve(colour.y), curve(colour.z));
    let bright = luma(colour);
    let kept = if bright > 1e-6 {
        colour * (curve(bright) / bright)
    } else {
        Vec3::ZERO
    };
    let mixed = per_channel * 0.65 + kept * 0.35;
    let grey = Vec3::splat(luma(mixed));
    let vivid = grey + (mixed - grey) * saturation;
    Vec3::new(clamp01(vivid.x), clamp01(vivid.y), clamp01(vivid.z))
}

/// The sub-solar point of an unturned globe, for worlds that always show their
/// star the same face.
pub(crate) fn substellar_point(profile: &PlanetVisualProfile, sun: Vec3) -> Vec3 {
    Pose::new(profile.seed, 0.0, profile.ringed).object(sun)
}

fn pow5(x: f32) -> f32 {
    let x2 = x * x;
    x2 * x2 * x
}

/// Seeded tilt of the globe towards the viewer, and its turn about the axis.
struct Pose {
    rows: [Vec3; 3],
    turn: (f32, f32),
}

impl Pose {
    fn new(seed: u64, turn: f32, ringed: bool) -> Self {
        let mut rolls = Rolls::new(seed, 0x9053);
        let (mut lean, mut nod) = (rolls.range(-0.42, 0.42), rolls.range(-0.34, 0.34));
        if !ringed {
            // Most stand nearly upright, a few lie far over.
            let far = lean / 0.42;
            lean = far * (0.16 + 0.80 * far * far);
            nod *= 1.35;
        }
        if ringed {
            // Rings seen edge-on would vanish, and level ones look stiff.
            nod = (0.17 + nod.abs() * 0.75) * nod.signum();
            lean = (0.12 + lean.abs()) * lean.signum();
        }
        let (lean_s, lean_c) = lean.sin_cos_det();
        let (nod_s, nod_c) = nod.sin_cos_det();
        let x = Vec3::new(lean_c, lean_s, 0.0);
        let y = Vec3::new(-lean_s * nod_c, lean_c * nod_c, nod_s);
        Self {
            rows: [x, y, x.cross(y)],
            turn: turn.sin_cos_det(),
        }
    }

    fn object(&self, v: Vec3) -> Vec3 {
        let (x, y, z) = (
            self.rows[0].dot(v),
            self.rows[1].dot(v),
            self.rows[2].dot(v),
        );
        let (sine, cosine) = self.turn;
        Vec3::new(x * cosine + z * sine, y, z * cosine - x * sine)
    }
}

/// Small deterministic stream of choices, separate for each salt.
pub(crate) struct Rolls {
    rng: crate::profile::ProfileRng,
}

impl Rolls {
    pub(crate) fn new(seed: u64, salt: u64) -> Self {
        Self {
            rng: crate::profile::ProfileRng::new(crate::profile::mix_seed(seed, salt)),
        }
    }

    pub(crate) fn range(&mut self, low: f32, high: f32) -> f32 {
        self.rng.range_f32(low, high)
    }

    pub(crate) fn pick(&mut self, count: usize) -> usize {
        self.rng.range_u64(0, count as u64) as usize
    }

    /// A far-off place in noise space, so that no two seeds share terrain.
    pub(crate) fn offset(&mut self) -> Vec3 {
        Vec3::new(
            self.range(-90.0, 90.0),
            self.range(-90.0, 90.0),
            self.range(-90.0, 90.0),
        )
    }
}

/// The place number `index` of `count` that are spread evenly over the sphere.
fn point_on_sphere(index: usize, count: usize) -> Vec3 {
    let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
    let y = 1.0 - 2.0 * (index as f32 + 0.5) / count as f32;
    let ring = (1.0 - y * y).sqrt();
    let turn = golden * index as f32;
    Vec3::new(ring * turn.cos_det(), y, ring * turn.sin_det())
}

/// The value below which `share` of the sphere lies.
pub(crate) fn quantile_on_sphere(share: f32, field: impl Fn(Vec3) -> f32) -> f32 {
    const POINTS: usize = 3000;
    let mut values: Vec<f32> = (0..POINTS)
        .map(|index| field(point_on_sphere(index, POINTS)))
        .collect();
    values.sort_by(f32::total_cmp);
    values[((share.clamp(0.0, 1.0) * POINTS as f32) as usize).min(POINTS - 1)]
}

/// Fills `data` row by row over `threads` threads. Rows are handed out in
/// small groups, so a slow band of the image does not hold the others up.
pub(crate) fn parallel_rows<T: Send>(
    data: &mut [T],
    width: usize,
    threads: usize,
    work: impl Fn(usize, &mut [T]) + Sync,
) {
    const GROUP: usize = 4;
    let rows = data.len() / width.max(1);
    let threads = threads.clamp(1, rows.div_ceil(GROUP).max(1));
    if threads == 1 {
        for (row, line) in data.chunks_mut(width).enumerate() {
            work(row, line);
        }
        return;
    }
    let queue = Mutex::new(data.chunks_mut(width * GROUP).enumerate());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let next = queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .next();
                let Some((group, lines)) = next else { break };
                for (offset, line) in lines.chunks_mut(width).enumerate() {
                    work(group * GROUP + offset, line);
                }
            });
        }
    });
}

#[cfg(test)]
mod tidal_tests {
    use super::*;
    use crate::ProfileSeedInput;

    #[test]
    fn tidal_colonies_follow_the_twilight_border() {
        let profile = PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(77)
                .with_archetype_key("catalog.archetype.twilight-belt".to_owned()),
        );
        let view = View {
            width: 256,
            height: 256,
            centre: (128.0, 128.0),
            radius: 106.0,
            scale: 1,
        };
        for phase in [GlobePhase::Day, GlobePhase::Night] {
            let globe = Globe::new(
                &profile,
                view,
                GlobeScene {
                    phase,
                    development: 5,
                },
                1,
            );
            let pose = globe.pose(0.0);
            let colony = Colony::new(&globe, &pose, globe.sun);
            let sun = pose.object(globe.sun);
            assert!(!colony.sites.is_empty(), "{phase:?}");
            for (p, _) in colony.sites {
                assert!((-0.161..-0.059).contains(&p.dot(sun)));
            }
        }
    }
}
