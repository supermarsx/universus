//! Light, camera and the way from a model to pixels: a path tracer.
//!
//! Its random numbers come from the place in the picture and the number of the
//! sample alone, so neither the number of threads nor the system matters.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::material::{Material, Pattern};
use crate::math::{exp, fbm, hash, ln, mix, noise, pow, sin_cos, step, v3, M3, V3};
use crate::picture::{Linear, Look, Maps, Pixel};
use crate::shape::Solid;
use crate::smooth::{smooth, Traits};
pub use crate::volume::Cloud;

/// A beam or flame: light without a surface, along a line.
#[derive(Debug, Clone, Copy)]
pub struct Beam {
    pub from: V3,
    pub to: V3,
    pub wide_from: f32,
    pub wide_to: f32,
    pub colour: V3,
    /// Fades out towards its end.
    pub fades: bool,
}

/// A half-transparent ball or dome with a net of light.
#[derive(Debug, Clone, Copy)]
pub struct Shell {
    pub middle: V3,
    pub radius: f32,
    pub colour: V3,
    /// Nothing below this height.
    pub floor: f32,
    pub strength: f32,
}

/// A small lamp that lights its surroundings.
#[derive(Debug, Clone, Copy)]
pub struct Lamp {
    pub at: V3,
    pub radius: f32,
    pub colour: V3,
    /// Shines only this way, if it is not zero.
    pub way: V3,
    /// Burns by day as well.
    pub always: bool,
}

/// The land about a building.
#[derive(Debug, Clone, Copy)]
pub struct Land {
    /// Level within this distance.
    pub level: f32,
    pub hills: f32,
    pub seed: f32,
    pub colour: V3,
    pub second: V3,
    /// A moon: black sky, hard shadows, no haze.
    pub airless: bool,
    pub soil: Soil,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Soil {
    Dust,
    Grass,
    Ice,
    Rock,
    /// Black crust with fire in its cracks.
    Lava,
}

/// Everything in one picture.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub solids: Vec<Solid>,
    pub beams: Vec<Beam>,
    pub shells: Vec<Shell>,
    pub lamps: Vec<Lamp>,
    pub land: Option<Land>,
    /// How many of the solids are the thing itself; the rest are surroundings.
    pub own: Option<usize>,
    /// Which solids only lie about it.
    pub loose: Vec<std::ops::Range<usize>>,
    pub clouds: Vec<Cloud>,
    /// A layer also draws the ground within about this distance; 0 draws none.
    pub apron: f32,
}

impl Model {
    /// The thing alone, for pictures without any ground.
    pub fn alone(mut self) -> Self {
        let end = self.own.take().unwrap_or(self.solids.len());
        let loose = std::mem::take(&mut self.loose);
        let mut index = 0;
        self.solids.retain(|_| {
            index += 1;
            index <= end && !loose.iter().any(|range| range.contains(&(index - 1)))
        });
        self
    }

    pub fn add(&mut self, solid: Solid) -> &mut Self {
        self.solids.push(solid);
        self
    }
    /// What is added from here on belongs to the surroundings.
    pub fn surroundings(&mut self) -> &mut Self {
        self.own = Some(self.solids.len());
        self
    }
    pub fn beam(&mut self, from: V3, to: V3, wide: (f32, f32), colour: V3) -> &mut Self {
        self.beams.push(Beam {
            from,
            to,
            wide_from: wide.0,
            wide_to: wide.1,
            colour,
            fades: false,
        });
        self
    }
    /// A flame out of an engine, to the back.
    pub fn flame(&mut self, at: V3, radius: f32, length: f32, colour: V3) -> &mut Self {
        self.beams.push(Beam {
            from: at,
            to: at - v3(length, 0.0, 0.0),
            wide_from: radius,
            wide_to: radius * 0.25,
            colour,
            fades: true,
        });
        self
    }
    pub fn lamp(&mut self, at: V3, radius: f32, colour: V3) -> &mut Self {
        self.lamps.push(Lamp {
            at,
            radius,
            colour,
            way: V3::default(),
            always: false,
        });
        self
    }
    /// A lamp that shines in a cone.
    pub fn spot(&mut self, at: V3, way: V3, radius: f32, colour: V3) -> &mut Self {
        self.lamp(at, radius, colour);
        if let Some(lamp) = self.lamps.last_mut() {
            lamp.way = way.unit();
        }
        self
    }
    /// Light of a process that never stops.
    pub fn always(&mut self) -> &mut Self {
        if let Some(lamp) = self.lamps.last_mut() {
            lamp.always = true;
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Air {
    /// Dark space with lamps, for things in flight and devices.
    Studio,
    /// Under the sky of a planet.
    Sky,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Degrees about the upright axis; 0 has the nose to the right.
    pub yaw: f32,
    /// Degrees from which the camera looks down.
    pub pitch: f32,
    /// Free part at every edge.
    pub margin: f32,
    pub night: bool,
    pub air: Air,
    /// Land and sky fill the picture. Otherwise it is cut out.
    pub photograph: bool,
    /// A photograph without land and sky, only with the shadow and the lamp
    /// light that fall on the ground.
    pub layer: bool,
    /// Light that shines past the outline.
    pub halo: bool,
    /// Places the lowest point on the lower edge instead of the middle.
    pub standing: bool,
    /// How far the camera is away, in sizes of the object.
    pub far: f32,
    /// Radius of its lens in the same measure. What is not at the distance of
    /// the middle gets soft; 0 is sharp everywhere.
    pub lens: f32,
    /// One hard light, a cold one from behind and little else, as in space.
    pub dark: bool,
}

/// Direction to the sun, as for the planets: x right, y up, z to the viewer.
pub const DAY: V3 = v3(-0.60, 0.42, 0.68);
/// Over a landscape it stands lower, so that shadows are long.
pub const LOW: V3 = v3(-0.88, 0.31, 0.24);
pub const NIGHT: V3 = v3(-0.62, 0.34, -0.74);

/// Light meets this many surfaces at most.
const BOUNCES: usize = 5;
/// Clear walls on one way, on top of those.
const PANES: usize = 14;
const MOST_LAMPS: usize = 48;
/// Light that comes from a chance hit is never stronger than this.
const MOST: f32 = 5.0;

/// Which solids can be the nearest in each cell of a box about the model.
struct Grid {
    low: V3,
    cell: f32,
    count: (usize, usize, usize),
    starts: Vec<u32>,
    items: Vec<u16>,
}

impl Grid {
    fn of(solids: &[Solid], low: V3, high: V3) -> Grid {
        let pad = 0.06;
        let low = low - v3(pad, pad, pad);
        let size = high + v3(pad, pad, pad) - low;
        let cell = size.x.max(size.y).max(size.z) / 44.0;
        let along = |x: f32| (x / cell).ceil().max(1.0) as usize;
        let count = (along(size.x), along(size.y), along(size.z));
        let (mut starts, mut items) = (vec![0_u32], Vec::new());
        let reach = cell * 0.866_026 * 1.35;
        for z in 0..count.2 {
            for y in 0..count.1 {
                for x in 0..count.0 {
                    let middle = low + v3(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5) * cell;
                    let far: Vec<f32> = solids
                        .iter()
                        .map(|s| s.distance(middle, f32::MAX))
                        .collect();
                    let near = far.iter().copied().fold(f32::MAX, f32::min);
                    items.extend(
                        (0..solids.len())
                            .filter(|index| far[*index] <= near + 2.0 * reach)
                            .map(|index| index as u16),
                    );
                    starts.push(items.len() as u32);
                }
            }
        }
        Grid {
            low,
            cell,
            count,
            starts,
            items,
        }
    }

    /// The candidates at a place, or the distance to the box.
    #[inline]
    fn at(&self, p: V3) -> Result<&[u16], f32> {
        let q = (p - self.low) * (1.0 / self.cell);
        let (nx, ny, nz) = self.count;
        let high = v3(nx as f32, ny as f32, nz as f32);
        if q.x < 0.0 || q.y < 0.0 || q.z < 0.0 || q.x >= high.x || q.y >= high.y || q.z >= high.z {
            let away = v3(
                (-q.x).max(q.x - high.x),
                (-q.y).max(q.y - high.y),
                (-q.z).max(q.z - high.z),
            );
            return Err(away.max0().len() * self.cell + 0.012);
        }
        let index = (q.z as usize * ny + q.y as usize) * nx + q.x as usize;
        Ok(&self.items[self.starts[index] as usize..self.starts[index + 1] as usize])
    }
}

struct Scene<'a> {
    model: &'a Model,
    grid: Grid,
    view: View,
    sun: V3,
    sun_colour: V3,
    /// Two directions across the sun, for its width.
    sun_wide: (V3, V3),
    lamps: Vec<Lamp>,
    /// Of the studio lights.
    ambient: f32,
    /// To the right and straight ahead of the camera, both level.
    right: V3,
    level: V3,
    cool_side: V3,
    soft_box: V3,
    up: V3,
    size: f32,
}

struct Camera {
    eye: V3,
    right: V3,
    up: V3,
    ahead: V3,
    middle: (f32, f32),
    scale: f32,
}

impl Camera {
    /// Through a place inside a pixel.
    fn ray_through(&self, at: (usize, usize), side: usize, (i, j): (f32, f32)) -> V3 {
        let x = (at.0 as f32 + i) / side as f32 * 2.0 - 1.0;
        let y = 1.0 - (at.1 as f32 + j) / side as f32 * 2.0;
        self.ray(x, y)
    }

    /// Ray through a place of the picture, both from -1 to 1.
    fn ray(&self, x: f32, y: f32) -> V3 {
        let (a, b) = (
            self.middle.0 + x * self.scale,
            self.middle.1 + y * self.scale,
        );
        (self.ahead + self.right * a + self.up * b).unit()
    }
    fn place(&self, p: V3) -> (f32, f32) {
        let q = p - self.eye;
        let depth = q.dot(self.ahead);
        (q.dot(self.right) / depth, q.dot(self.up) / depth)
    }
}

/// Evenly spread numbers for one sample of one pixel.
struct Chance {
    x: i32,
    y: i32,
    sample: u32,
    dimension: i32,
}

impl Chance {
    /// Two numbers from 0 to 1. Those of one pixel fill the square evenly.
    fn two(&mut self) -> (f32, f32) {
        self.dimension += 1;
        let d = self.dimension;
        // Every pair takes the samples in an order of its own. In one order the
        // choices along a path would hang together and leave spots for ever.
        let key = (hash(self.x, self.y, d + 5000) * 65535.0) as u32;
        let n = f64::from(shuffled(self.sample, key));
        let part = |start: f32, step: f64| {
            let v = f64::from(start) + n * step;
            (v - v.floor()) as f32
        };
        (
            part(hash(self.x, self.y, d * 2), 0.754_877_666_246_692_7).min(0.999_999),
            part(hash(self.x, self.y, d * 2 + 1), 0.569_840_290_998_053_3).min(0.999_999),
        )
    }
}

/// Another order of the numbers below 65,536, in which every run of 2, 4, 8 and
/// so on stays a run, so that the first few are still evenly spread.
fn shuffled(index: u32, key: u32) -> u32 {
    let mut x = (index & 0xffff).reverse_bits();
    x = x.wrapping_add(key.wrapping_mul(0x9e37_79b1));
    x ^= x.wrapping_mul(0x6c50_b47c);
    x ^= x.wrapping_mul(0xb82f_1e52);
    x ^= x.wrapping_mul(0xc7af_e638);
    x ^= x.wrapping_mul(0x8d22_f6e6);
    x.reverse_bits() & 0xffff
}

/// Two directions square to `n` and to each other.
fn beside(n: V3) -> (V3, V3) {
    let helper = if n.y.abs() < 0.9 {
        v3(0.0, 1.0, 0.0)
    } else {
        v3(1.0, 0.0, 0.0)
    };
    let a = helper.cross(n).unit();
    (a, n.cross(a))
}

const GROUND: usize = usize::MAX - 1;

struct Hit {
    p: V3,
    /// As the surface is shaped, and with its fine relief.
    flat: V3,
    n: V3,
    colour: V3,
    metal: f32,
    rough: f32,
    glow: V3,
}

impl Scene<'_> {
    fn land_height(&self, land: &Land, x: f32, z: f32) -> f32 {
        let r = (x * x + z * z).sqrt();
        let out = step(land.level, land.level * 2.6, r);
        // Dust lies a little over the edges of what is built on it.
        let drift = noise(v3(x * 9.0, land.seed, z * 9.0)) * 0.007;
        let dust = 0.0125 + if r > land.level * 1.6 { 0.0 } else { drift };
        if out <= 0.0 {
            return dust;
        }
        let p = v3(x * 0.55 + land.seed, land.seed * 1.7, z * 0.55);
        let near = fbm(p, 3) - 0.42;
        // The last hills are no higher than those at this distance.
        let far = (r - land.level * 2.0).max(0.0);
        let far = 11.0 * far / (11.0 + far);
        // Crests like those that water and wind leave: sharp above, wide below.
        let crest = |k: f32| {
            let n = noise(v3(x * k + land.seed, 3.0 + k, z * k)) * 2.0 - 1.0;
            1.0 - n.abs()
        };
        let ridge = crest(0.16);
        let small = fbm(v3(x * 0.9 + land.seed, 1.0, z * 0.9), 3);
        let ridge = ridge * ridge * (0.70 + 0.28 * crest(0.42) + 0.16 * small);
        dust + out * near * 0.55 + far * land.hills * (0.06 + ridge) * 0.17
    }

    #[inline]
    fn distance(&self, p: V3) -> (f32, usize) {
        let mut nearest = match self.grid.at(p) {
            Err(away) => (away, usize::MAX),
            Ok(items) => {
                let mut nearest = (f32::MAX, usize::MAX);
                for index in items {
                    let d = self.model.solids[*index as usize].distance(p, nearest.0);
                    if d < nearest.0 {
                        nearest = (d, *index as usize);
                    }
                }
                nearest
            }
        };
        if let (Some(land), true) = (&self.model.land, self.view.photograph) {
            // High above the land its exact height does not matter.
            let rough = p.y - land.hills * 0.2 * (p.x.abs() + p.z.abs()) - 0.6;
            let d = if rough > nearest.0 {
                rough
            } else {
                (p.y - self.land_height(land, p.x, p.z)) * 0.75
            };
            if d < nearest.0 {
                nearest = (d, GROUND);
            }
        }
        nearest
    }

    fn march(&self, from: V3, ray: V3, start: f32, end: f32, fine: f32) -> Option<(f32, usize)> {
        let mut t = start;
        for _ in 0..320 {
            let (d, index) = self.distance(from + ray * t);
            if d < (fine * t * 0.3).max(0.0002) && index != usize::MAX {
                return Some((t, index));
            }
            t += d * 0.92;
            if t > end {
                return None;
            }
        }
        None
    }

    /// Share of a light that gets from there to a place.
    fn free(&self, from: V3, way: V3, length: f32) -> V3 {
        let mut left = v3(1.0, 1.0, 1.0);
        let mut t = 0.004;
        for _ in 0..140 {
            let (d, index) = self.distance(from + way * t);
            if d < 0.0004 && index != usize::MAX {
                if index == GROUND {
                    return V3::default();
                }
                let solid = &self.model.solids[index];
                let material = &solid.material;
                let p = from + way * t;
                if material.pattern == Pattern::Pane {
                    left = left * (material.colour * 0.92);
                } else if material.clear() {
                    // Bent light gathers where the body is thick and leaves
                    // its rims dark: a cheap likeness of a burning glass.
                    let c = self.normal(p, index, 0.001).dot(way).abs();
                    let inside = (self.behind(p, way, solid) - p).len();
                    left = left * kept(material.colour, inside) * (0.22 + 1.75 * c * c);
                    if left.luma() < 0.01 {
                        return V3::default();
                    }
                } else {
                    return V3::default();
                }
                t = (self.behind(p, way, solid) - from).len();
            } else {
                t += d.max(0.0015) * 0.95;
            }
            if t > length {
                break;
            }
        }
        left
    }

    /// The way of light through a clear solid.
    fn through(&self, p: V3, ray: V3, n: V3, index: usize, chance: &mut Chance) -> Option<Passed> {
        const DENSITY: f32 = 1.52;
        let bent = |ray: V3, n: V3, ratio: f32| {
            let c = -ray.dot(n);
            let k = 1.0 - ratio * ratio * (1.0 - c * c);
            (k > 0.0).then(|| (ray * ratio + n * (ratio * c - k.sqrt())).unit())
        };
        let solid = &self.model.solids[index];
        let material = &solid.material;
        let flawed = material.pattern == Pattern::Flawed;
        let mut way = bent(ray, n, 1.0 / DENSITY)?;
        let mut at = p - n * 0.0015;
        let (mut left, mut glow) = (v3(1.0, 1.0, 1.0), V3::default());
        for _ in 0..12 {
            let mut t = 0.0;
            for _ in 0..90 {
                let inside = -solid.distance(at + way * t, f32::MAX);
                if inside < 0.0003 {
                    break;
                }
                t += inside * 0.95;
            }
            // A veil or crack on the way throws it to another side.
            let mut thrown = false;
            if flawed {
                let mut s = 0.0;
                for _ in 0..24 {
                    let (far, real) = chance.two();
                    s -= ln((1.0 - far).max(1e-6)) / Material::THICKEST;
                    if s >= t {
                        break;
                    }
                    if real * Material::THICKEST < material.veil(solid.local(at + way * s)) {
                        (t, thrown) = (s, true);
                        break;
                    }
                }
            }
            left = left * kept(material.colour, t);
            glow = glow + left * material.glow * t;
            let end = at + way * t;
            if thrown {
                let (u, v) = chance.two();
                let (s, c) = sin_cos(u * std::f32::consts::TAU);
                let (a, b) = beside(way);
                // Most of it goes on forward.
                let cosine = 1.0 - 1.7 * v * v;
                let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
                way = (a * (c * sine) + b * (s * sine) + way * cosine).unit();
                left = left * material.second;
                at = end;
                continue;
            }
            let out = self.normal(end, index, 0.001);
            if let Some(free) = bent(way, -out, DENSITY) {
                return Some(Passed {
                    at: end + out * 0.0015,
                    way: free,
                    left,
                    glow,
                });
            }
            way = (way - out * (2.0 * way.dot(out))).unit();
            at = end - out * 0.0015;
        }
        None
    }

    fn normal(&self, p: V3, index: usize, e: f32) -> V3 {
        let d = |x: f32, y: f32, z: f32| {
            let q = p + v3(x, y, z) * e;
            match (index, &self.model.land) {
                (GROUND, Some(land)) => q.y - self.land_height(land, q.x, q.z),
                _ => self.model.solids[index].distance(q, f32::MAX),
            }
        };
        let (a, b, c, f) = (
            d(1.0, -1.0, -1.0),
            d(-1.0, -1.0, 1.0),
            d(-1.0, 1.0, -1.0),
            d(1.0, 1.0, 1.0),
        );
        v3(a - b - c + f, -a - b + c + f, -a + b - c + f).unit()
    }

    /// `fine` is the width of a pixel at the place.
    fn surface(&self, p: V3, index: usize, fine: f32, first: bool) -> Hit {
        let e = (fine * 0.7).max(0.0006);
        if index == GROUND {
            let flat = self.normal(p, index, e.max(0.004));
            let land = self.model.land.expect("ground without land");
            let material = crate::material::ground();
            let material = material
                .tinted(land.colour.x, land.colour.y, land.colour.z)
                .second(land.second.x, land.second.y, land.second.z);
            let mut made = material.at(p, v3(0.0, 1.0, 0.0), fine);
            // Where it is steep, dust slides off and layered rock shows.
            let steep = step(0.90, 0.68, flat.y + 0.16 * (fbm(p * 2.3, 4) - 0.5));
            let layer = noise(v3(p.x * 0.9, p.y * 9.0 + fbm(p * 0.8, 3) * 6.0, p.z * 0.9));
            let grain = 0.75 + 0.5 * fbm(p * 7.0, 4);
            let stone = match land.soil {
                Soil::Dust => land.colour,
                Soil::Grass => v3(0.165, 0.150, 0.130),
                Soil::Ice => v3(0.235, 0.270, 0.310),
                Soil::Rock | Soil::Lava => land.colour * 0.9,
            };
            let rock = stone * ((0.62 + 0.45 * layer) * grain);
            made.colour = made.colour.mix(rock, steep * 0.9);
            let mut glow = V3::default();
            let far = (p.x * p.x + p.z * p.z).sqrt();
            match land.soil {
                Soil::Grass => {
                    // Bare earth where people walk, meadows farther out.
                    let bare = step(1.75, 1.25, far + 0.5 * fbm(p * 2.1, 3));
                    let earth = v3(0.150, 0.105, 0.066) * grain;
                    made.colour = made.colour.mix(earth, bare * 0.75);
                }
                Soil::Ice => {
                    let q = p + v3(1.0, 0.0, 1.0) * (0.5 * fbm(p * 1.4, 3));
                    let line = (noise(v3(q.x * 1.7, 2.0, q.z * 1.7)) - 0.5).abs();
                    let crack = step(0.022, 0.004, line) * (1.0 - steep);
                    made.colour = made.colour.mix(v3(0.10, 0.26, 0.38), crack * 0.75);
                    made.rough = 0.45;
                }
                Soil::Lava => {
                    let q = p + v3(1.0, 0.0, -1.0) * (0.45 * fbm(p * 1.9, 4));
                    let line = (noise(v3(q.x * 1.25, 5.0, q.z * 1.25)) - 0.5).abs();
                    let wide = 0.055 * step(1.15, 2.4, far);
                    let hot = if wide > 0.002 {
                        step(wide, wide * 0.15, line) * (1.0 - steep)
                    } else {
                        0.0
                    };
                    let shine = 0.35 + 1.3 * fbm(p * 6.0, 3);
                    // Set against the light of day; at night the camera opens.
                    let power = if self.view.night { 0.55 } else { 1.5 };
                    glow = v3(1.0, 0.24, 0.035) * (hot * shine * power);
                    made.colour = made.colour * (1.0 - 0.8 * hot);
                }
                Soil::Dust | Soil::Rock => {}
            }
            // Wheels have pressed two dark lines into the ground in front.
            let along = p.x * 0.96 + p.z * 0.28;
            let across =
                p.z * 0.96 - p.x * 0.28 - 0.98 - 0.10 * noise(v3(along * 1.4, land.seed, 0.5));
            // One pair of wheels, blown over in places.
            let lane = |off: f32| step(0.0100, 0.0070, (across - off).abs());
            let tracks = lane(-0.026).max(lane(0.026));
            let tread = (along * 95.0 - (along * 95.0).floor() - 0.5).abs() * 2.0;
            let profile = step(0.34, 0.58, fbm(v3(along * 2.4, 1.0, across * 6.0), 3))
                * (0.45 + 0.55 * step(0.35, 0.65, tread));
            made.colour = made.colour * (1.0 - 0.40 * tracks * profile);
            let n = if first {
                (flat + made.bump * 0.8).unit()
            } else {
                flat
            };
            return Hit {
                p,
                flat,
                n,
                colour: made.colour,
                metal: 0.0,
                rough: made.rough,
                glow,
            };
        }
        let solid = &self.model.solids[index];
        let flat = self.normal(p, index, e);
        let local = solid.local(p);
        let facing = solid.local_direction(p, flat);
        let mut made = solid.material.at(local, facing, fine);
        let windows = matches!(solid.material.pattern, crate::material::Pattern::Windows(_));
        if windows && self.view.air == Air::Sky && !self.view.night {
            // Few rooms are lit by day.
            made.glow = made.glow * 0.15;
        }
        let mut n = flat;
        if first && made.bump.dot(made.bump) > 0.0 {
            // How the part sees the three axes, to turn its relief back.
            let axis = |d: V3| solid.local_direction(p, d);
            let (x, y, z) = (
                axis(v3(1.0, 0.0, 0.0)),
                axis(v3(0.0, 1.0, 0.0)),
                axis(v3(0.0, 0.0, 1.0)),
            );
            n = (flat + v3(x.dot(made.bump), y.dot(made.bump), z.dot(made.bump))).unit();
        }
        if let (Some(relief), Some(form)) = (&solid.relief, solid.form(p)) {
            // By day the sky outshines the lamps behind the windows.
            let form = if self.view.air == Air::Sky && !self.view.night {
                crate::detail::Form {
                    window: form.window * 0.15,
                    ..form
                }
            } else if self.view.air == Air::Studio && self.view.dark {
                // Against the hard light of space they need more power.
                crate::detail::Form {
                    window: form.window * 2.6,
                    ..form
                }
            } else {
                form
            };
            relief.paint(&form, p, &mut made);
            if first && !solid.material.clear() {
                self.gathered(p, flat, &mut made);
            }
        } else if first && solid.material.worn() {
            self.wear(p, flat, &mut made, solid);
        }
        Hit {
            p,
            flat,
            n,
            colour: made.colour,
            metal: made.metal,
            rough: made.rough,
            glow: made.glow,
        }
    }

    /// Dirt where two things meet, and under a sky dust on whatever lies flat
    /// or stands on the ground.
    fn gathered(&self, p: V3, n: V3, made: &mut crate::material::Surface) {
        let outside = self.distance(p + n * 0.030).0;
        let corner = (1.0 - outside / 0.030).clamp(0.0, 1.0);
        let spots = fbm(p * 27.0, 3);
        let soot = corner * corner * (0.35 + 0.5 * spots);
        made.colour = made.colour.mix(v3(0.034, 0.029, 0.025), soot.min(0.7));
        made.metal *= 1.0 - 0.8 * soot.min(1.0);
        made.rough = mix(made.rough, 0.9, soot.min(1.0));
        if self.view.air == Air::Sky && !self.airless() {
            let lies = step(0.70, 0.97, n.y) * step(0.34, 0.66, fbm(p * 6.0, 4)) * 0.62;
            let low = (1.0 - step(0.0, 0.13, p.y)) * (0.25 + 0.55 * spots);
            let dust = (lies + low).min(0.8);
            made.colour = made.colour.mix(v3(0.235, 0.172, 0.122), dust);
            made.metal *= 1.0 - dust;
            made.rough = mix(made.rough, 0.95, dust);
        }
    }

    /// Paint comes off at edges, dirt gathers in corners and runs down walls.
    fn wear(&self, p: V3, n: V3, made: &mut crate::material::Surface, solid: &Solid) {
        let e = 0.014;
        let inside = solid.distance(p - n * e, f32::MAX);
        let outside = self.distance(p + n * 0.05).0;
        let edge = ((inside + e) / e).clamp(0.0, 1.0);
        let corner = (1.0 - outside / 0.05).clamp(0.0, 1.0);
        let spots = fbm(p * 21.0, 3);
        let bare = step(0.30, 0.55, edge * (0.45 + spots));
        if made.metal < 0.9 {
            made.colour = made.colour.mix(v3(0.52, 0.53, 0.55), bare * 0.65);
            made.metal = mix(made.metal, 0.9, bare * 0.65);
            made.rough = mix(made.rough, 0.33, bare * 0.6);
        }
        let mut dirt = corner * step(0.25, 0.7, spots) * 0.55;
        if self.view.air == Air::Sky {
            let wall = 1.0 - step(0.3, 0.8, n.y.abs());
            let run = noise(v3(p.x * 34.0, p.y * 1.6, p.z * 34.0));
            dirt += wall * step(0.55, 0.95, run) * 0.32;
            dirt += step(0.75, 0.98, n.y) * step(0.45, 0.8, fbm(p * 5.0, 3)) * 0.30;
            // Dust from the ground on the lowest part.
            dirt += (1.0 - step(0.0, 0.16, p.y)) * 0.25 * (0.4 + spots);
        }
        let dirt = dirt.clamp(0.0, 0.8);
        made.colour = made.colour.mix(v3(0.115, 0.095, 0.078), dirt);
        made.metal *= 1.0 - dirt * 0.8;
        made.rough = mix(made.rough, 0.85, dirt);
    }

    /// Light from far away: a studio or the sky.
    fn around(&self, way: V3, seen: bool) -> V3 {
        match self.view.air {
            Air::Studio => self.studio(way),
            Air::Sky => self.sky(way, seen),
        }
    }

    fn studio(&self, way: V3) -> V3 {
        let height = way.dot(self.up);
        if self.view.dark {
            // A faint nebula for metal to mirror, a cold star behind, and the
            // light that a planet throws back from below.
            let gas = fbm(way * 2.2 + v3(3.0, 8.0, 1.0), 4);
            let base = v3(0.010, 0.013, 0.020).mix(v3(0.075, 0.095, 0.135), gas * gas * 1.6);
            let below = v3(0.055, 0.080, 0.120) * step(0.10, -0.85, height);
            let rim = step(0.72, 0.93, way.dot(self.cool_side));
            let top = step(0.90, 0.965, way.dot(self.soft_box));
            // A long lamp overhead draws a line on everything round and smooth.
            let line = (height - 0.62) / 0.055;
            let line = exp(-line * line);
            return base
                + below
                + v3(0.62, 0.74, 0.90) * (1.5 * line)
                + v3(0.34, 0.58, 1.0) * (3.6 * rim)
                + v3(0.80, 0.90, 1.0) * (1.5 * top);
        }
        let mut light =
            v3(0.030, 0.033, 0.042).mix(v3(0.17, 0.21, 0.29), step(-0.25, 0.35, height));
        let line = height / 0.16;
        light = light + v3(0.26, 0.29, 0.34) * (0.6 * exp(-line * line));
        let lamp = |to: V3, inner: f32, outer: f32| step(outer, inner, way.dot(to));
        light = light + v3(0.86, 0.93, 1.0) * (2.1 * lamp(self.soft_box, 0.955, 0.90));
        light = light + v3(0.42, 0.66, 1.0) * (3.2 * lamp(self.cool_side, 0.95, 0.88));
        light * self.ambient
    }

    /// On moons and in orbit there is no air that scatters light.
    fn airless(&self) -> bool {
        self.model.land.is_none_or(|land| land.airless)
    }

    /// A black sky with stars; under it the ground of a moon, or the planet
    /// that a dock circles.
    fn space(&self, way: V3, seen: bool) -> V3 {
        let night = self.view.night;
        let aside = way.dot(self.right);
        if let Some(land) = self.model.land {
            if way.y < 0.0 {
                let ground = land.colour.mix(land.second, 0.5);
                return ground * if night { 0.03 } else { 0.9 };
            }
            // The planet of this moon stands above the hills.
            let middle = (self.right * 0.215 + v3(0.0, 0.125, 0.0) + self.level * 0.95).unit();
            let k = way.dot(middle);
            let edge = 0.9945;
            if k > edge {
                let off = (way - middle * k) * (1.0 / (1.0 - edge * edge).sqrt());
                let front = (1.0 - off.dot(off)).max(0.0).sqrt();
                let n = off - middle * front;
                let cloud = step(0.48, 0.70, fbm(n * 2.6 + v3(2.0, 5.0, 1.0), 5));
                let soil = v3(0.05, 0.13, 0.30)
                    .mix(v3(0.26, 0.19, 0.12), step(0.50, 0.58, fbm(n * 1.7, 4)));
                let lit = n.dot(self.sun).max(0.0);
                let rim = pow(1.0 - front, 3.0) * 0.5;
                let colour = soil.mix(v3(0.80, 0.82, 0.85), cloud) + v3(0.12, 0.28, 0.6) * rim;
                return colour * (1.5 * lit + 0.004);
            }
        } else {
            let limb = 0.020 - 0.16 * aside * aside;
            let deep = limb - way.y;
            let blue = v3(0.20, 0.48, 1.0);
            if deep > 0.0 {
                let near = 1.0 / (deep + 0.035);
                let q = v3(aside * near, 0.0, near) * 0.55;
                let bend = v3(1.0, 0.0, 0.6) * fbm(q * 1.3 + v3(9.0, 4.0, 0.0), 3);
                let cloud = step(0.40, 0.78, fbm(q * 3.4 + bend * 2.2, 5));
                let cloud = cloud * step(0.30, 0.62, fbm(q * 0.9 + v3(3.0, 0.0, 8.0), 3));
                let shore = step(0.47, 0.55, fbm(q * 0.8 + bend * 0.5, 5));
                let ground = v3(0.075, 0.095, 0.040).mix(v3(0.20, 0.145, 0.085), fbm(q * 2.6, 4));
                let soil = v3(0.012, 0.050, 0.145).mix(ground, shore);
                if night {
                    // Towns where people live, never on the sea.
                    let town = step(0.60, 0.80, fbm(q * 7.0, 4)) * shore * (1.0 - cloud);
                    return v3(0.004, 0.007, 0.016)
                        + v3(1.0, 0.62, 0.26) * (town * 0.16)
                        + blue * (0.05 * exp(-deep * 60.0));
                }
                let colour = soil.mix(v3(0.82, 0.84, 0.88), cloud * 0.9);
                return colour.mix(blue * 0.9, 0.12 + 0.6 * exp(-deep * 34.0)) * 1.05;
            }
            let air = blue * exp(deep * 75.0) * if night { 0.05 } else { 0.9 };
            return air + if seen { self.stars(way) } else { V3::default() };
        }
        if seen {
            self.stars(way)
        } else {
            v3(0.004, 0.005, 0.008)
        }
    }

    /// Round stars of three sizes, at most one in a cell.
    fn stars(&self, way: V3) -> V3 {
        // Few bright ones, many faint ones, each layer finer than the last.
        let mut light = V3::default();
        for (layer, (scale, rare, wide, power)) in [
            (105.0, 0.988, 0.105, 2.6),
            (210.0, 0.980, 0.150, 1.3),
            (400.0, 0.972, 0.230, 0.65),
        ]
        .into_iter()
        .enumerate()
        {
            let q = way * scale;
            let cell = (q.x.floor(), q.y.floor(), q.z.floor());
            let of = |k: i32| {
                let k = k + 20 * layer as i32;
                hash(cell.0 as i32 + k * 977, cell.1 as i32, cell.2 as i32)
            };
            if of(4) < rare {
                continue;
            }
            let middle = v3(
                cell.0 + 0.25 + 0.5 * of(1),
                cell.1 + 0.25 + 0.5 * of(2),
                cell.2 + 0.25 + 0.5 * of(3),
            );
            let away = middle - way * middle.dot(way);
            let own = of(5);
            let bright = power * (0.10 + 0.90 * own * own * own);
            let colour = v3(1.0, 0.80, 0.62).mix(v3(0.70, 0.82, 1.0), step(0.1, 0.7, of(6)));
            light = light + colour * (bright * step(wide, wide * 0.15, away.len()));
        }
        // By day the camera is set for sunlit ground and sees only a few.
        light * if self.view.night { 1.0 } else { 0.25 }
    }

    fn sky(&self, way: V3, seen: bool) -> V3 {
        let height = way.y;
        if self.airless() {
            return self.space(way, seen);
        }
        if self.view.night {
            let base =
                v3(0.022, 0.030, 0.052).mix(v3(0.006, 0.009, 0.021), step(-0.02, 0.5, height));
            if height < 0.0 {
                return base * 0.5;
            }
            if !seen {
                return base;
            }
            let milky = fbm(way * 3.0 + v3(4.0, 0.0, 2.0), 4);
            let band = way.dot(v3(0.45, 0.62, 0.64)).abs();
            let milky = step(0.4, 0.75, milky) * (1.0 - step(0.0, 0.42, band));
            return base
                + self.stars(way) * step(0.02, 0.25, height)
                + v3(0.030, 0.034, 0.055) * (milky * step(0.05, 0.4, height));
        }
        if height < 0.0 {
            // Sunlit land, for things without their surroundings.
            let land = self.model.land.map_or(v3(0.24, 0.18, 0.14), |land| {
                land.colour.mix(land.second, 0.5)
            });
            return land * 1.05;
        }
        let rise = 1.0 - (1.0 - height) * (1.0 - height) * (1.0 - height);
        let mut light =
            v3(0.60, 0.60, 0.59).mix(v3(0.085, 0.19, 0.41), step(0.0, 1.0, rise).max(rise));
        let to_sun = way.dot(self.sun).max(0.0);
        light = light + v3(1.0, 0.85, 0.62) * (0.45 * pow(to_sun, 6.0) + 1.2 * pow(to_sun, 60.0));
        if seen || height > 0.12 {
            let q = v3(way.x, 0.0, way.z) * (1.0 / (height + 0.09));
            let cloud = fbm(q * 0.8 + v3(7.0, 1.0, 3.0), 5);
            let thick = step(0.50, 0.74, cloud) * step(0.02, 0.22, height);
            light = light.mix(v3(0.98, 0.96, 0.94) * (0.85 + 0.35 * to_sun), thick * 0.8);
        }
        light
    }

    /// How much light of direction `to` goes to the eye, times the slant.
    fn answer(hit: &Hit, eye: V3, to: V3) -> V3 {
        let (nl, nv) = (hit.n.dot(to), hit.n.dot(eye).max(0.02));
        if nl <= 0.0 || hit.flat.dot(to) <= 0.0 {
            return V3::default();
        }
        let half = (to + eye).unit();
        let (nh, hv) = (hit.n.dot(half).max(0.0), eye.dot(half).max(0.0));
        let a2 = squared_roughness(hit.rough);
        let q = nh * nh * (a2 - 1.0) + 1.0;
        let spread = a2 / (std::f32::consts::PI * q * q);
        let side = |c: f32| c + (a2 + (1.0 - a2) * c * c).sqrt();
        let shine = (spread / (side(nl) * side(nv))).min(40.0);
        let mirror = hit.mirror();
        let fresnel = mirror + (v3(1.0, 1.0, 1.0) - mirror) * fifth(1.0 - hv);
        let diffuse = hit.colour * ((1.0 - hit.metal) * std::f32::consts::FRAC_1_PI);
        (diffuse * (v3(1.0, 1.0, 1.0) - fresnel) + fresnel * shine) * nl
    }

    fn lights_at(&self, hit: &Hit, eye: V3, chance: &mut Chance) -> V3 {
        let above = hit.p + hit.flat * 0.0012;
        let mut sum = V3::default();
        let (u, v) = chance.two();
        let (s, c) = sin_cos(u * std::f32::consts::TAU);
        let r = v.sqrt();
        let to = (self.sun + self.sun_wide.0 * (c * r) + self.sun_wide.1 * (s * r)).unit();
        let answer = Self::answer(hit, eye, to);
        if answer.x + answer.y + answer.z > 0.0 {
            let far = self.size * 5.0;
            let left = self.free(above, to, far);
            if left.luma() > 0.0 {
                let left = left * self.past_clouds(above, to, far, u);
                sum = sum + answer * self.sun_colour * left;
            }
        }
        sum + self.lamps_only(hit, eye, chance)
    }

    fn lamps_only(&self, hit: &Hit, eye: V3, chance: &mut Chance) -> V3 {
        let above = hit.p + hit.flat * 0.0012;
        let mut sum = V3::default();
        if !self.lamps.is_empty() {
            // The lamps that matter most here are asked most often.
            let (which, u) = chance.two();
            let mut weights = [0.0_f32; MOST_LAMPS];
            let mut all = 0.0;
            for (weight, lamp) in weights.iter_mut().zip(&self.lamps) {
                let way = lamp.at - hit.p;
                let far2 = way.dot(way);
                let mut seen = 1.0 / (far2 + 0.0025);
                if lamp.way.dot(lamp.way) > 0.0 {
                    let to = way * (1.0 / far2.sqrt().max(1e-6));
                    seen *= step(0.55, 0.92, -(to.dot(lamp.way)));
                }
                *weight = lamp.colour.luma()
                    * seen
                    * (0.05 + hit.n.dot(way).max(0.0) / far2.sqrt().max(1e-6));
                all += *weight;
            }
            let mut left = which * all;
            let mut chosen = 0;
            for (index, weight) in weights.iter().enumerate().take(self.lamps.len()) {
                if *weight > 0.0 {
                    chosen = index;
                    if left < *weight {
                        break;
                    }
                    left -= weight;
                }
            }
            let count = if weights[chosen] > 0.0 {
                all / weights[chosen]
            } else {
                0.0
            };
            let lamp = &self.lamps[chosen];
            // A place on the lamp that is seen from here.
            let (v, w) = chance.two();
            let (s, c) = sin_cos(v * std::f32::consts::TAU);
            let y = 1.0 - 2.0 * w;
            let ring = (1.0 - y * y).max(0.0).sqrt();
            let on = lamp.at + v3(ring * c, y, ring * s) * (lamp.radius * mix(0.6, 1.0, u));
            let way = on - above;
            let far = way.len();
            let to = way * (1.0 / far.max(1e-6));
            let mut power = 1.0 / (far * far + 0.0025);
            if lamp.way.dot(lamp.way) > 0.0 {
                power *= step(0.62, 0.92, -(to.dot(lamp.way)));
            }
            let answer = Self::answer(hit, eye, to);
            if power > 0.0 && answer.x + answer.y + answer.z > 0.0 {
                let left = self.free(above, to, (far - lamp.radius * 1.3).max(0.0));
                sum = sum + answer * lamp.colour * left * (power * count);
            }
        }
        sum
    }

    /// For a layer: how much of the daylight a place on the ground still gets,
    /// and what the lamps of the building add there.
    fn on_ground(&self, p: V3, ray: V3, chance: &mut Chance) -> (f32, V3) {
        let flat = v3(0.0, 1.0, 0.0);
        let hit = Hit {
            p,
            flat,
            n: flat,
            colour: v3(0.23, 0.20, 0.175),
            metal: 0.0,
            rough: 0.95,
            glow: V3::default(),
        };
        let above = p + flat * 0.0012;
        let direct = self.sun_colour * (self.sun.y.max(0.0) / std::f32::consts::PI);
        let from_sky = self
            .around(v3(0.0, 1.0, 0.0), false)
            .mix(self.around(self.level, false), 0.4);
        let whole = direct.luma() + from_sky.luma();
        let mut light = self.lamps_only(&hit, -ray, chance);
        let far = self.size * 5.0;
        let sunny = self.free(above, self.sun, far).luma();
        let sunny = sunny.min(1.0) * self.past_clouds(above, self.sun, far, 0.5);
        let (u, v) = chance.two();
        let (s, c) = sin_cos(u * std::f32::consts::TAU);
        let r = v.sqrt();
        let to = v3(c * r, (1.0 - v).max(0.0).sqrt(), s * r);
        let mut open = true;
        if let Some((t, index)) = self.march(above, to, 0.0015, self.size * 3.0, 0.004) {
            if index != GROUND {
                open = false;
                let glow = self.surface(above + to * t, index, 0.01, false).glow;
                light = light + limited(hit.colour * glow, 1);
            }
        }
        let kept = direct.luma() * sunny + if open { from_sky.luma() } else { 0.0 };
        (kept / whole, light)
    }

    /// A new direction and the share of its light that goes on.
    fn bounce(hit: &Hit, eye: V3, chance: &mut Chance) -> Option<(V3, V3)> {
        let mirror = hit.mirror();
        let nv = hit.n.dot(eye).max(0.02);
        let fresnel = mirror + (v3(1.0, 1.0, 1.0) - mirror) * fifth(1.0 - nv);
        let diffuse = hit.colour * (1.0 - hit.metal);
        let (shiny, plain) = (fresnel.luma(), diffuse.luma());
        let share = (shiny / (shiny + plain).max(1e-5)).clamp(0.08, 1.0);
        let share = if plain < 1e-4 { 1.0 } else { share };
        let (pick, _) = chance.two();
        let (u, v) = chance.two();
        let (s, c) = sin_cos(u * std::f32::consts::TAU);
        let (a, b) = beside(hit.n);
        if pick < share {
            let a2 = squared_roughness(hit.rough);
            let cosine = ((1.0 - v) / (1.0 + (a2 - 1.0) * v)).max(0.0).sqrt();
            let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
            let half = a * (c * sine) + b * (s * sine) + hit.n * cosine;
            let hv = eye.dot(half);
            let to = half * (2.0 * hv) - eye;
            let nl = hit.n.dot(to);
            if hv <= 0.0 || nl <= 0.0 || hit.flat.dot(to) <= 0.0 {
                return None;
            }
            let side = |c: f32| c + (a2 + (1.0 - a2) * c * c).sqrt();
            // Height-correlated masking over the chance of this direction.
            let seen = 4.0 * nl * nv / (side(nl) * side(nv));
            let weight = (seen * hv / (nv * cosine).max(1e-4)).min(3.0);
            let f = mirror + (v3(1.0, 1.0, 1.0) - mirror) * fifth(1.0 - hv);
            Some((to.unit(), f * (weight / share)))
        } else {
            let r = v.sqrt();
            let to = a * (c * r) + b * (s * r) + hit.n * (1.0 - v).max(0.0).sqrt();
            if hit.flat.dot(to) <= 0.0 {
                return None;
            }
            let f = v3(1.0, 1.0, 1.0) - fresnel;
            Some((to.unit(), diffuse * f * (1.0 / (1.0 - share))))
        }
    }

    /// The light of beams and shells between the eye and `depth`.
    fn lights(&self, eye: V3, ray: V3, depth: f32) -> (V3, f32) {
        let mut sum = V3::default();
        for beam in &self.model.beams {
            let along = beam.to - beam.from;
            let length = along.len();
            let d = along * (1.0 / length);
            let w = eye - beam.from;
            let b = ray.dot(d);
            let slant = (1.0 - b * b).max(1e-5);
            let s = ((w.dot(d) - b * w.dot(ray)) / slant).clamp(0.0, length);
            let t = (beam.from + d * s - eye).dot(ray);
            if t < 0.0 {
                continue;
            }
            let s = (w + ray * t).dot(d).clamp(0.0, length);
            let gap = (eye + ray * t - (beam.from + d * s)).len();
            let k = s / length;
            let wide = mix(beam.wide_from, beam.wide_to, k);
            // Goes softly behind surfaces.
            let shown = step(-wide, wide * 0.5, depth - t);
            let q = gap / wide;
            let mut power = (exp(-q * q * 2.2) + 0.9 * exp(-q * q * 9.0)) * shown;
            if beam.fades {
                power *= (1.0 - k) * (1.0 - k) * step(0.0, 0.03, k + 0.02);
            }
            let hot = exp(-q * q * 7.0) * if beam.fades { 1.0 - k } else { 1.0 };
            sum = sum + beam.colour.mix(v3(1.0, 1.0, 1.0), hot * 0.65) * (power * 1.5);
        }
        let mut cover = 0.0;
        for shell in &self.model.shells {
            let w = eye - shell.middle;
            let b = w.dot(ray);
            let c = w.dot(w) - shell.radius * shell.radius;
            let h = b * b - c;
            if h <= 0.0 {
                continue;
            }
            let h = h.sqrt();
            for (t, side) in [(-b + h, 0.55), (-b - h, 1.0)] {
                let q = w + ray * t;
                if t > depth || t < 0.0 || q.y + shell.middle.y < shell.floor {
                    continue;
                }
                let n = q * (1.0 / shell.radius);
                let rim = fifth(1.0 - n.dot(ray).abs() * 0.82);
                let net = honeycomb(n);
                let low = (q.y + shell.middle.y - shell.floor) / shell.radius;
                let low = 1.0 - step(0.0, 0.30, low);
                let to = (self.sun - ray).unit();
                let shine = if side == 1.0 {
                    pow(n.dot(to).max(0.0), 90.0)
                } else {
                    0.0
                };
                let power =
                    (0.07 + 1.15 * rim + 0.36 * net + 0.45 * low * low) * side * shell.strength;
                sum = sum + shell.colour * power + self.sun_colour * (shine * 0.25);
                cover += power * 0.42;
            }
        }
        (sum, cover.min(0.85))
    }

    /// The other side of a thin solid that begins at `p`.
    fn behind(&self, p: V3, ray: V3, solid: &Solid) -> V3 {
        let mut t = 0.002;
        for _ in 0..60 {
            let inside = -solid.distance(p + ray * t, f32::MAX);
            if inside < -0.0004 {
                break;
            }
            t += inside.max(0.0006);
        }
        p + ray * (t + 0.0006)
    }

    /// Whether a layer draws the ground here itself. About a building people
    /// have changed it; farther out it is the ground of the planet.
    fn trodden(&self, p: V3) -> bool {
        let apron = self.model.apron;
        if apron <= 0.0 {
            return false;
        }
        let far = (p.x * p.x + p.z * p.z * 1.9).sqrt() + 0.34 * (fbm(p * 2.7, 4) - 0.5);
        // It ends in patches and grains of dust that was carried out. The same
        // for every ray, or the edge would be noise.
        let grains = 0.55 * fbm(p * 17.0, 3) + 0.45 * fbm(p * 90.0 + v3(3.0, 0.0, 1.0), 3);
        step(0.25, 0.75, grains) < step(apron, apron * 0.66, far)
    }

    /// The first particle of any cloud on a way.
    fn first_cloud(
        &self,
        from: V3,
        ray: V3,
        end: f32,
        chance: &mut Chance,
    ) -> Option<(f32, &Cloud)> {
        let mut nearest = None;
        let mut end = end;
        for cloud in &self.model.clouds {
            if let Some(t) = cloud.first(from, ray, end, || chance.two().0) {
                end = t;
                nearest = Some((t, cloud));
            }
        }
        nearest
    }

    /// Share of the light that gets through all clouds.
    fn past_clouds(&self, from: V3, way: V3, length: f32, shift: f32) -> f32 {
        if self.model.clouds.is_empty() {
            return 1.0;
        }
        let met: f32 = self
            .model
            .clouds
            .iter()
            .map(|cloud| cloud.along(from, way, length, shift))
            .sum();
        // Light that is thrown forward goes on nearly as before.
        exp(-met * 0.72)
    }

    /// Light that a particle at `p` sends to the eye.
    fn in_cloud(&self, p: V3, ray: V3, cloud: &Cloud, chance: &mut Chance) -> V3 {
        const EVEN: f32 = 0.25 * std::f32::consts::FRAC_1_PI;
        let (shift, pick) = chance.two();
        // Smoke throws light forward more than back.
        let phase = |to: V3| {
            let g = 0.45;
            let q: f32 = 1.0 + g * g - 2.0 * g * ray.dot(to);
            EVEN * (0.35 + 0.65 * (1.0 - g * g) / (q * q.sqrt()))
        };
        let far = self.size * 5.0;
        let mut sum =
            self.around(v3(0.0, 1.0, 0.0), false) * 0.40 + self.around(self.level, false) * 0.35;
        // Some light is thrown on from particle to particle.
        let deep = 1.55;
        let sun = self.free(p, self.sun, far);
        if sun.luma() > 0.0 {
            let left = self.past_clouds(p, self.sun, far, shift);
            sum = sum + self.sun_colour * sun * (phase(self.sun) * left * deep);
        }
        if !self.lamps.is_empty() {
            let count = self.lamps.len();
            let lamp = &self.lamps[((pick * count as f32) as usize).min(count - 1)];
            let way = lamp.at - p;
            let length = way.len();
            let to = way * (1.0 / length.max(1e-6));
            let mut power = count as f32 / (length * length + 0.0025);
            if lamp.way.dot(lamp.way) > 0.0 {
                power *= step(0.62, 0.92, -(to.dot(lamp.way)));
            }
            if power > 0.0 {
                let seen = self.free(p, to, (length - lamp.radius * 1.3).max(0.0));
                let left = self.past_clouds(p, to, length, shift);
                sum = sum + lamp.colour * seen * (power * phase(to) * left * deep);
            }
        }
        sum * cloud.colour
    }

    fn path(
        &self,
        eye: V3,
        first: V3,
        start: f32,
        fine: f32,
        chance: &mut Chance,
        traits: &mut Traits,
    ) -> Pixel {
        let (mut from, mut ray) = (eye, first);
        let (mut share, mut light) = (v3(1.0, 1.0, 1.0), V3::default());
        let (mut alpha, mut depth) = (0.0, 1e6);
        // Walls of glass on the way do not count as turns.
        let (mut turn, mut panes) = (0, 0);
        // Whether the picture still shows this straight from the eye.
        let mut plain = true;
        loop {
            let straight = turn == 0 && panes == 0;
            let (begin, end, width) = if straight {
                let end = if self.view.photograph {
                    self.size * 60.0
                } else {
                    start + self.size * 4.0
                };
                (start, end, fine)
            } else {
                (
                    0.0015,
                    self.size * 8.0,
                    if turn == 0 { 0.0015 } else { 0.004 },
                )
            };
            let met = self.march(from, ray, begin, end, width);
            if turn == 0 && !self.model.clouds.is_empty() {
                let end = met.map_or(end, |(t, _)| t);
                if let Some((t, cloud)) = self.first_cloud(from, ray, end, chance) {
                    let p = from + ray * t;
                    let lit = self.in_cloud(p, ray, cloud, chance) + cloud.glow;
                    light = light + limited(share * lit, turn);
                    if plain {
                        (alpha, depth) = (1.0, t);
                        traits.colour = traits.colour + cloud.colour;
                        traits.normal = traits.normal - ray;
                        traits.depth += t;
                    }
                    break;
                }
            }
            let Some((t, index)) = met else {
                let backdrop = self.view.photograph && !self.view.layer;
                if !straight || backdrop {
                    let seen = self.around(ray, straight);
                    light = light + limited(share * seen, turn);
                }
                if straight && backdrop {
                    alpha = 1.0;
                }
                break;
            };
            let p = from + ray * t;
            if index != GROUND && self.model.solids[index].material.pattern == Pattern::Pane {
                let solid = &self.model.solids[index];
                let n = self.normal(p, index, 0.001);
                let slant = n.dot(-ray).abs();
                // Two faces, and a thin coat against the glare of suns.
                if chance.two().0 < 0.17 + 0.83 * fifth(1.0 - slant) {
                    let n = if n.dot(ray) > 0.0 { -n } else { n };
                    ray = (ray - n * (2.0 * ray.dot(n))).unit();
                    from = p + n * 0.002;
                    turn += 1;
                } else {
                    share = share * solid.material.colour;
                    from = self.behind(p, ray, solid);
                    panes += 1;
                }
                if plain && turn > 0 {
                    // A reflection moves with the glass, not with what is behind.
                    (alpha, depth) = (1.0, t);
                    traits.colour = traits.colour + v3(0.04, 0.04, 0.04);
                    traits.normal = traits.normal + n;
                    traits.depth += t;
                    plain = false;
                }
                if turn > BOUNCES || panes > PANES {
                    break;
                }
                continue;
            }
            let own_ground = index == GROUND && straight && self.trodden(p);
            if straight && index == GROUND && self.view.layer && !own_ground {
                if p.x * p.x + p.z * p.z > 2.6 * 2.6 {
                    // Too far away for any shadow of the building.
                    break;
                }
                let (kept, lit) = self.on_ground(p, ray, chance);
                traits.ground += 1.0;
                traits.kept += kept;
                light = lit;
                depth = t;
                break;
            }
            let width = if straight {
                fine * t
            } else if turn == 0 {
                0.003
            } else {
                0.01
            };
            let mut hit = self.surface(p, index, width, turn == 0);
            if plain {
                (alpha, depth) = (1.0, t);
                traits.colour = traits.colour + hit.colour;
                traits.normal = traits.normal + hit.n;
                traits.depth += t;
                plain = false;
            }
            let clear = index != GROUND && self.model.solids[index].material.clear();
            if clear {
                // Nothing of the light stays on the surface itself.
                hit.colour = V3::default();
                // Glow of a clear body is in its depth.
                hit.glow = V3::default();
            }
            light = light + limited(share * hit.glow, turn);
            light = light + limited(share * self.lights_at(&hit, -ray, chance), turn);
            if turn == BOUNCES {
                break;
            }
            if clear {
                let mirror = 0.04 + 0.96 * fifth(1.0 - hit.flat.dot(-ray).max(0.0));
                if chance.two().0 > mirror {
                    let Some(passed) = self.through(p, ray, hit.flat, index, chance) else {
                        break;
                    };
                    light = light + limited(share * passed.glow, turn);
                    share = share * passed.left;
                    (from, ray) = (passed.at, passed.way);
                } else {
                    ray = (ray - hit.flat * (2.0 * ray.dot(hit.flat))).unit();
                    from = p + hit.flat * 0.0012;
                }
                panes += 1;
                if panes > PANES || share.luma() < 0.004 {
                    break;
                }
                continue;
            }
            let Some((to, weight)) = Self::bounce(&hit, -ray, chance) else {
                break;
            };
            share = share * weight;
            // Paths that carry little end by chance, the others make up for it.
            let most = share.x.max(share.y).max(share.z);
            if turn > 1 {
                let go_on = most.clamp(0.05, 0.95);
                if chance.two().0 > go_on {
                    break;
                }
                share = share * (1.0 / go_on);
            }
            from = p + hit.flat * 0.0012;
            ray = to;
            turn += 1;
        }
        if self.view.photograph && !self.view.layer && depth < 1e5 && !self.airless() {
            // Air between here and far hills.
            let thick = 1.0 - exp(-(depth - start - self.size * 2.0).max(0.0) * 0.022 / self.size);
            let level = v3(first.x, 0.03, first.z).unit();
            light = light.mix(self.sky(level, false), thick);
        }
        if self.view.night && self.view.air == Air::Sky {
            // The camera opens longer at night.
            light = light * 2.8;
        }
        let (own, cover) = self.lights(eye, first, depth);
        light = light * (1.0 - cover * 0.6) + own;
        if alpha < 1.0 {
            let bright = own.x.max(own.y).max(own.z);
            alpha = cover.max(1.0 - exp(-1.6 * bright)).min(1.0);
        }
        [light.x, light.y, light.z, alpha]
    }
}

/// Light that has come out of a clear solid.
struct Passed {
    at: V3,
    way: V3,
    /// What is left of the light, and what the inside added to it.
    left: V3,
    glow: V3,
}

/// What a clear body of this colour leaves of light on its way inside.
fn kept(colour: V3, length: f32) -> V3 {
    let one = |c: f32| exp((c - 1.0) * 5.5 * length);
    v3(one(colour.x), one(colour.y), one(colour.z))
}

impl Hit {
    fn mirror(&self) -> V3 {
        v3(0.04, 0.04, 0.04).mix(self.colour, self.metal)
    }
}

#[inline]
fn squared_roughness(rough: f32) -> f32 {
    let a = (rough * rough).max(0.004);
    a * a
}

fn limited(light: V3, turn: usize) -> V3 {
    let most = light.x.max(light.y).max(light.z);
    let limit = if turn == 0 { 12.0 } else { MOST };
    if most > limit {
        light * (limit / most)
    } else {
        light
    }
}

#[inline(always)]
fn fifth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let x2 = x * x;
    x2 * x2 * x
}

/// Lines of a net of hexagons on a ball, 0 to 1.
fn honeycomb(n: V3) -> f32 {
    // Laid on from the nearest of the three axes, so that no pole is pinched.
    let a = n.abs();
    let (u, v) = if a.y > a.x && a.y > a.z {
        (n.x / (0.6 + a.y), n.z / (0.6 + a.y))
    } else if a.x > a.z {
        (n.z / (0.6 + a.x), n.y / (0.6 + a.x))
    } else {
        (n.x / (0.6 + a.z), n.y / (0.6 + a.z))
    };
    let (x, y) = (u * 9.0, v * 9.0);
    let r = (1.0, 1.732_050_8);
    let near = |x: f32, y: f32| {
        let (i, j) = ((x / r.0).round(), (y / r.1).round());
        (x - i * r.0, y - j * r.1)
    };
    let p = near(x, y);
    let q = near(x - 0.5, y - r.1 * 0.5);
    let g = if p.0 * p.0 + p.1 * p.1 < q.0 * q.0 + q.1 * q.1 {
        p
    } else {
        q
    };
    let far = (g.0.abs() * 0.5 + g.1.abs() * 0.866_025_4).max(g.0.abs());
    step(0.42, 0.495, far)
}

/// Points on the surface of the model, for the frame of the picture.
fn outline(model: &Model, own: usize) -> Vec<V3> {
    let mut points = Vec::new();
    for solid in &model.solids[..own] {
        let (middle, radius) = solid.ball();
        // From many sides to the middle, until the surface.
        let count = 220;
        for index in 0..count {
            let y = 1.0 - (index as f32 + 0.5) * 2.0 / count as f32;
            let (s, c) = sin_cos(index as f32 * 2.399_963_2);
            let r = (1.0 - y * y).sqrt();
            let way = v3(r * c, y, r * s);
            for shift in 0..4 {
                let aside = v3(
                    hash(index, shift, 1) - 0.5,
                    hash(index, shift, 2) - 0.5,
                    hash(index, shift, 3) - 0.5,
                ) * (1.6 * radius * if shift == 0 { 0.0 } else { 1.0 });
                let from = middle + aside + way * (radius * 2.0);
                let mut t = 0.0;
                for _ in 0..90 {
                    let d = solid.distance(from - way * t, f32::MAX);
                    if d < 0.002 {
                        points.push(from - way * t);
                        break;
                    }
                    t += d * 0.95;
                    if t > radius * 4.0 {
                        break;
                    }
                }
            }
        }
    }
    for shell in &model.shells {
        for index in 0..400 {
            let y = 1.0 - (index as f32 + 0.5) / 200.0;
            let (s, c) = sin_cos(index as f32 * 2.399_963_2);
            let r = (1.0 - y * y).sqrt();
            let p = shell.middle + v3(r * c, y, r * s) * shell.radius;
            if p.y >= shell.floor {
                points.push(p);
            }
        }
    }
    for beam in &model.beams {
        // A flame may fade out near the edge.
        points.push(beam.from);
        points.push(if beam.fades {
            beam.from.mix(beam.to, 0.55)
        } else {
            beam.to
        });
    }
    points
}

/// Turns what the ground of a layer lost into black and what lamps added into
/// colour, both see-through, and takes the grain out of them.
fn lay_shadows(pixels: &mut [Pixel], traits: &[Traits], side: usize) {
    let before = pixels.to_vec();
    let bell = [0.375_f32, 0.25, 0.0625];
    for (at, trait_) in traits.iter().enumerate() {
        if trait_.ground <= 0.0 {
            continue;
        }
        let (x, y) = ((at % side) as isize, (at / side) as isize);
        let (mut kept, mut light, mut total, mut lit) = (0.0, [0.0_f32; 3], 0.0, 0.0);
        for dy in -2..=2_isize {
            for dx in -2..=2_isize {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= side as isize || ny >= side as isize {
                    continue;
                }
                let other = ny as usize * side + nx as usize;
                let weight = bell[dx.unsigned_abs()] * bell[dy.unsigned_abs()];
                kept += traits[other].kept * weight;
                total += traits[other].ground * weight;
                // Colours only from places that are nothing but ground.
                if traits[other].ground > 0.999 {
                    for (sum, value) in light.iter_mut().zip(before[other]) {
                        *sum += value * weight;
                    }
                    lit += weight;
                }
            }
        }
        // A share of linear light is a smaller share of what one sees.
        let shade = 1.0 - pow((kept / total).clamp(0.0, 1.0), 0.45);
        let pixel = &mut pixels[at];
        if trait_.ground > 0.999 && lit > 0.0 {
            for (to, from) in pixel.iter_mut().zip(light) {
                *to = from / lit;
            }
        }
        let bright = if trait_.ground > 0.999 {
            pixel[0].max(pixel[1]).max(pixel[2])
        } else {
            0.0
        };
        let glow = 1.0 - exp(-1.3 * bright);
        pixel[3] = (pixel[3] + trait_.ground * (1.0 - (1.0 - shade) * (1.0 - glow))).min(1.0);
    }
}

/// Draws the model at `side` pixels with `samples` paths for each.
pub fn draw(model: &Model, view: View, side: usize, samples: usize, threads: usize) -> Linear {
    in_frame(model, view, side, |frame| {
        let (mut pixels, traits): (Vec<_>, Vec<_>) =
            every_pixel(side, threads, |at| pixel(frame, at, side, samples))
                .into_iter()
                .unzip();
        smooth(&mut pixels, &traits, side, frame.scene.size * 0.05);
        if view.layer {
            lay_shadows(&mut pixels, &traits, side);
        }
        let mut picture = Linear::new(side, pixels);
        picture.across = 2.0 * frame.camera.scale * view.far * frame.scene.size;
        picture.bloom(view.halo || view.photograph);
        picture
    })
}

/// What a shader needs to know about each pixel of a picture, for light that
/// moves. The frame is the one of the picture with the same view.
pub fn maps(model: &Model, view: View, side: usize, samples: usize, threads: usize) -> Maps {
    in_frame(model, view, side, |frame| {
        Maps::new(
            side,
            every_pixel(side, threads, |at| looked_at(frame, at, side, samples)),
        )
    })
}

/// The first surface under a pixel, without any path of light.
fn looked_at(frame: &Frame, at: (usize, usize), side: usize, samples: usize) -> Look {
    let (scene, camera) = (&frame.scene, &frame.camera);
    let toward = -camera.ahead;
    let mut sum = Look::default();
    for sample in 0..samples {
        let mut chance = Chance {
            x: at.0 as i32,
            y: at.1 as i32,
            sample: sample as u32,
            dimension: 0,
        };
        let ray = camera.ray_through(at, side, chance.two());
        let end = frame.start + scene.size * 4.0;
        let met = scene.march(camera.eye, ray, frame.start, end, frame.fine);
        let depth = met.map_or(1e6, |(t, _)| t);
        sum.glow = sum.glow + scene.lights(camera.eye, ray, depth).0;
        let Some((t, index)) = met.filter(|(_, index)| *index != GROUND) else {
            continue;
        };
        let p = camera.eye + ray * t;
        let hit = scene.surface(p, index, frame.fine * t, true);
        let clear = scene.model.solids[index].material.clear();
        sum.cover += 1.0;
        sum.normal = sum.normal
            + v3(
                hit.n.dot(camera.right),
                hit.n.dot(camera.up),
                hit.n.dot(toward),
            );
        // 0 is one size of the thing behind its middle, 1 is one in front.
        let near = (p - camera.eye).dot(toward) + scene.view.far * scene.size;
        sum.near += (0.5 + 0.5 * near / scene.size).clamp(0.0, 1.0);
        sum.mirror += if clear { 1.0 } else { hit.metal } * (1.0 - hit.rough).max(0.0);
        sum.glow = sum.glow + hit.glow;
        // Half of the light of the sky that is not stopped nearby.
        let (u, v) = chance.two();
        let (s, c) = sin_cos(u * std::f32::consts::TAU);
        let (a, b) = beside(hit.flat);
        let way = a * (c * v.sqrt()) + b * (s * v.sqrt()) + hit.flat * (1.0 - v).max(0.0).sqrt();
        let open = scene.free(p + hit.flat * 0.0012, way, scene.size * 0.6);
        sum.open += open.luma().min(1.0);
    }
    sum.samples = samples as f32;
    sum
}

/// Everything that decides where a thing lies in its picture.
struct Frame<'a> {
    scene: Scene<'a>,
    camera: Camera,
    /// Where rays begin, and the width of a pixel at distance 1.
    start: f32,
    fine: f32,
}

fn in_frame<R>(model: &Model, view: View, side: usize, work: impl FnOnce(&Frame) -> R) -> R {
    // The camera moves, the model does not: turn view directions back.
    let turn = M3::about(0, view.pitch)
        .then(&M3::about(1, view.yaw))
        .turned();
    let (right, up, toward) = (
        turn.apply(v3(1.0, 0.0, 0.0)),
        turn.apply(v3(0.0, 1.0, 0.0)),
        turn.apply(v3(0.0, 0.0, 1.0)),
    );
    let own = model.own.unwrap_or(model.solids.len());
    let mut shown = model.clone();
    if !view.photograph {
        shown.solids.truncate(own);
    }
    // Photographs are all taken from one place, so that any building fits on
    // any ground.
    let points = if view.photograph {
        [-0.98, 0.98]
            .into_iter()
            .flat_map(|x| [-0.58, 0.58].map(|z| (x, z)))
            .flat_map(|(x, z)| [0.0, 0.86].map(|y| v3(x, y, z)))
            .collect()
    } else {
        outline(&shown, own)
    };
    let bounds = |points: &[V3]| {
        let mut low = v3(f32::MAX, f32::MAX, f32::MAX);
        let mut high = -low;
        for p in points {
            low = v3(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z));
            high = v3(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z));
        }
        (low, high)
    };
    let (low, high) = bounds(&points);
    let centre = (low + high) * 0.5;
    let size = (high - low).len() * 0.5;
    let mut camera = Camera {
        eye: centre + toward * (view.far * size),
        right,
        up,
        ahead: -toward,
        middle: (0.0, 0.0),
        scale: 1.0,
    };
    let (mut l, mut r, mut b, mut t) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in &points {
        let (x, y) = camera.place(*p);
        (l, r, b, t) = (l.min(x), r.max(x), b.min(y), t.max(y));
    }
    camera.scale = (r - l).max(t - b) * 0.5 / (1.0 - 2.0 * view.margin);
    camera.middle = ((l + r) * 0.5, (b + t) * 0.5);
    if view.photograph {
        // Less ground than sky.
        camera.scale *= 0.96;
        camera.middle.1 = b + camera.scale * 0.84;
    }

    // The light is fixed to the camera; under a sky, up stays up.
    let to_model = |d: V3| {
        if view.air == Air::Sky {
            M3::about(1, view.yaw).turned().apply(d.unit())
        } else {
            turn.apply(d.unit())
        }
    };
    let sun = to_model(match (view.night, view.photograph) {
        (true, _) => NIGHT,
        (false, true) => LOW,
        (false, false) => DAY,
    });
    let sun_colour = match (view.night, view.air) {
        (false, Air::Studio) if view.dark => v3(1.0, 0.945, 0.86) * 5.6,
        (false, Air::Sky) if view.photograph => v3(1.0, 0.80, 0.585) * 5.2,
        (true, Air::Studio) => v3(0.55, 0.72, 1.0) * 1.5,
        (true, Air::Sky) => v3(0.55, 0.70, 1.0) * 0.16,
        (false, Air::Studio) => v3(1.0, 0.955, 0.88) * 4.2,
        (false, Air::Sky) => v3(1.0, 0.90, 0.76) * 4.6,
    };
    let across = beside(sun);
    let (box_low, box_high) = {
        let (mut low, mut high) = (
            v3(f32::MAX, f32::MAX, f32::MAX),
            v3(f32::MIN, f32::MIN, f32::MIN),
        );
        for solid in &shown.solids {
            let (middle, radius) = solid.ball();
            low = v3(
                low.x.min(middle.x - radius),
                low.y.min(middle.y - radius),
                low.z.min(middle.z - radius),
            );
            high = v3(
                high.x.max(middle.x + radius),
                high.y.max(middle.y + radius),
                high.z.max(middle.z + radius),
            );
        }
        if view.photograph && shown.land.is_some() {
            low.y = low.y.max(-0.25);
        }
        (low, high)
    };
    assert!(shown.lamps.len() <= MOST_LAMPS, "too many lamps");
    let scene = Scene {
        grid: Grid::of(&shown.solids, box_low, box_high),
        lamps: shown
            .lamps
            .iter()
            .filter(|lamp| view.night || lamp.always)
            .copied()
            .collect(),
        model: &shown,
        view,
        sun,
        sun_colour,
        sun_wide: (across.0 * 0.022, across.1 * 0.022),
        ambient: if view.night { 0.10 } else { 1.0 },
        right,
        level: v3(-toward.x, 0.0, -toward.z).unit(),
        cool_side: to_model(v3(0.80, 0.20, -0.56)),
        soft_box: to_model(v3(-0.25, 0.86, 0.44)),
        up,
        size,
    };

    let start = ((view.far - 1.6) * size).max(0.0);
    // Look once coarsely where the thing really ends, then frame it.
    if !view.photograph {
        let end = start + size * 4.0;
        camera.scale *= 1.25;
        let rays = 220;
        let (mut l, mut r, mut b, mut t) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for j in 0..rays {
            for i in 0..rays {
                let x = (i as f32 + 0.5) / rays as f32 * 2.0 - 1.0;
                let y = 1.0 - (j as f32 + 0.5) / rays as f32 * 2.0;
                let ray = camera.ray(x, y);
                let solid = scene.march(camera.eye, ray, start, end, 0.004).is_some();
                let (light, cover) = scene.lights(camera.eye, ray, 1e6);
                if solid || cover > 0.02 || light.luma() > 0.25 {
                    let (x, y) = (
                        camera.middle.0 + x * camera.scale,
                        camera.middle.1 + y * camera.scale,
                    );
                    (l, r, b, t) = (l.min(x), r.max(x), b.min(y), t.max(y));
                }
            }
        }
        assert!(l < r && b < t, "an empty picture");
        camera.scale = (r - l).max(t - b) * 0.5 / (1.0 - 2.0 * view.margin);
        camera.middle = ((l + r) * 0.5, (b + t) * 0.5);
        if view.standing {
            // On the margin at the lower edge.
            camera.middle.1 = b + camera.scale * (1.0 - 2.0 * view.margin);
        }
    }
    let fine = 2.0 * camera.scale / side as f32 * 0.6;
    work(&Frame {
        scene,
        camera,
        start,
        fine,
    })
}

fn every_pixel<T: Send>(
    side: usize,
    threads: usize,
    one: impl Fn((usize, usize)) -> T + Sync,
) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<(usize, Vec<T>)>> = Mutex::new(Vec::with_capacity(side));
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| loop {
                let row = next.fetch_add(1, Ordering::Relaxed);
                if row >= side {
                    break;
                }
                let drawn = (0..side).map(|column| one((column, row))).collect();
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

fn pixel(frame: &Frame, at: (usize, usize), side: usize, samples: usize) -> (Pixel, Traits) {
    let (scene, camera) = (&frame.scene, &frame.camera);
    let (start, fine) = (frame.start, frame.fine);
    let mut sum = [0.0_f32; 4];
    let mut traits = Traits::default();
    let mut squares = 0.0;
    let share = 1.0 / samples as f32;
    for sample in 0..samples {
        let mut chance = Chance {
            x: at.0 as i32,
            y: at.1 as i32,
            sample: sample as u32,
            dimension: 0,
        };
        let ray = camera.ray_through(at, side, chance.two());
        let (eye, ray) = if scene.view.lens > 0.0 {
            // Every place of the lens looks at the same sharp point.
            let (u, v) = chance.two();
            let (s, c) = sin_cos(u * std::f32::consts::TAU);
            let r = v.sqrt() * scene.view.lens * scene.size;
            let sharp =
                camera.eye + ray * (scene.view.far * scene.size / ray.dot(camera.ahead).max(1e-3));
            let eye = camera.eye + camera.right * (c * r) + camera.up * (s * r);
            (eye, (sharp - eye).unit())
        } else {
            (camera.eye, ray)
        };
        let one = scene.path(eye, ray, start, fine, &mut chance, &mut traits);
        // One very bright sample must not decide the whole pixel.
        let most = one[0].max(one[1]).max(one[2]);
        let k = if most > 5.0 { 5.0 / most } else { 1.0 };
        for (index, (to, from)) in sum.iter_mut().zip(one).enumerate() {
            *to += from * share * if index < 3 { k } else { 1.0 };
        }
        let bright = v3(one[0], one[1], one[2]).luma() * k;
        squares += bright * bright * share;
    }
    let mean = v3(sum[0], sum[1], sum[2]).luma();
    traits.variance = (squares - mean * mean).max(0.0) * share;
    traits.colour = traits.colour * share;
    traits.normal = traits.normal * share;
    traits.depth *= share;
    traits.ground *= share;
    traits.kept *= share;
    (sum, traits)
}
