//! Solid gradient noise sampled directly on the sphere.
//!
//! Everything here works in three dimensions, so a globe has no seam, no pole
//! pinch and no texel grid. Each fractal is band limited: octaves finer than
//! the pixel footprint fade out instead of aliasing.

use crate::math::Vec3;

const LACUNARITY: f32 = 2.03;

#[inline(always)]
pub(crate) fn floor_i(x: f32) -> i32 {
    let i = x as i32;
    i - i32::from(x < i as f32)
}

#[inline(always)]
pub(crate) fn hash_cell(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8DA6_B343)
        ^ (y as u32).wrapping_mul(0xD816_3841)
        ^ (z as u32).wrapping_mul(0xCB1A_B31F)
        ^ seed.wrapping_mul(0x9E37_79B1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

/// Three independent values in `0..1` from one hash.
#[inline(always)]
pub(crate) fn hash_unit3(h: u32) -> Vec3 {
    Vec3::new(
        (h & 0x3FF) as f32 / 1023.0,
        ((h >> 10) & 0x3FF) as f32 / 1023.0,
        ((h >> 20) & 0x3FF) as f32 / 1023.0,
    )
}

const TABLE: usize = 4096;
const MASK: u32 = TABLE as u32 - 1;
const GRADIENTS: usize = 1024;

/// A fixed shuffle of `0..TABLE`. Table lookups beat integer mixing here, and
/// noise is where a globe spends its time.
static SHUFFLE: [u16; TABLE] = build_shuffle();
static GRADIENT: [[f32; 3]; GRADIENTS] = build_gradients();

const fn step(state: u32) -> u32 {
    let state = state ^ (state << 13);
    let state = state ^ (state >> 17);
    state ^ (state << 5)
}

const fn build_shuffle() -> [u16; TABLE] {
    let mut table = [0_u16; TABLE];
    let mut i = 0;
    while i < TABLE {
        table[i] = i as u16;
        i += 1;
    }
    let mut state = 0x9E37_79B1;
    let mut i = TABLE - 1;
    while i > 0 {
        state = step(state);
        let j = state as usize % (i + 1);
        let kept = table[i];
        table[i] = table[j];
        table[j] = kept;
        i -= 1;
    }
    table
}

const fn build_gradients() -> [[f32; 3]; GRADIENTS] {
    let mut table = [[0.0_f32; 3]; GRADIENTS];
    let mut state = 0x2C1B_3C6D;
    let mut i = 0;
    while i < GRADIENTS {
        let mut axis = 0;
        while axis < 3 {
            state = step(state);
            table[i][axis] = (state >> 12 & 0xFFFF) as f32 / 32767.5 - 1.0;
            axis += 1;
        }
        i += 1;
    }
    table
}

/// Corner gradients and their dot products with the offsets to a point, for the
/// eight corners of one lattice cell.
struct Corners {
    gx: [f32; 8],
    gy: [f32; 8],
    gz: [f32; 8],
    dot: [f32; 8],
}

#[inline(always)]
fn corners(cell: (i32, i32, i32), offset: Vec3, seed: u32) -> Corners {
    let look = |i: u32| u32::from(SHUFFLE[(i & MASK) as usize]);
    let (x, y, z) = (cell.0 as u32, cell.1 as u32, cell.2 as u32);
    let y = y.wrapping_add(seed >> 12);
    let z = z.wrapping_add(seed >> 22);
    let columns = [look(x ^ seed & MASK), look(x.wrapping_add(1) ^ seed & MASK)];
    let mut out = Corners {
        gx: [0.0; 8],
        gy: [0.0; 8],
        gz: [0.0; 8],
        dot: [0.0; 8],
    };
    for dy in 0..2_u32 {
        for (dx, column) in columns.iter().enumerate() {
            let line = look(column.wrapping_add(y).wrapping_add(dy));
            for dz in 0..2_u32 {
                let h = look(line.wrapping_add(z).wrapping_add(dz));
                let g = &GRADIENT[h as usize % GRADIENTS];
                let i = dx + 2 * dy as usize + 4 * dz as usize;
                out.gx[i] = g[0];
                out.gy[i] = g[1];
                out.gz[i] = g[2];
            }
        }
    }
    const X: [f32; 8] = [0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0];
    const Y: [f32; 8] = [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0];
    const Z: [f32; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    for i in 0..8 {
        out.dot[i] = out.gx[i] * (offset.x - X[i])
            + out.gy[i] * (offset.y - Y[i])
            + out.gz[i] * (offset.z - Z[i]);
    }
    out
}

#[inline(always)]
fn trilinear(c: &[f32; 8], u: f32, v: f32, w: f32) -> f32 {
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(mix(c[0], c[1], u), mix(c[2], c[3], u), v),
        mix(mix(c[4], c[5], u), mix(c[6], c[7], u), v),
        w,
    )
}

#[inline(always)]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Gradient noise with its analytic derivative. The value is roughly `-1..1`.
#[inline(always)]
pub(crate) fn noise_d(p: Vec3, seed: u32) -> (f32, Vec3) {
    let cell = (floor_i(p.x), floor_i(p.y), floor_i(p.z));
    let t = Vec3::new(
        p.x - cell.0 as f32,
        p.y - cell.1 as f32,
        p.z - cell.2 as f32,
    );
    let (u, v, w) = (fade(t.x), fade(t.y), fade(t.z));
    let dfade = |t: f32| 30.0 * t * t * (t * (t - 2.0) + 1.0);
    let c = corners(cell, t, seed);
    let d = &c.dot;
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let along_x = mix(
        mix(d[1] - d[0], d[3] - d[2], v),
        mix(d[5] - d[4], d[7] - d[6], v),
        w,
    );
    let along_y = mix(
        mix(d[2] - d[0], d[3] - d[1], u),
        mix(d[6] - d[4], d[7] - d[5], u),
        w,
    );
    let along_z = mix(
        mix(d[4] - d[0], d[5] - d[1], u),
        mix(d[6] - d[2], d[7] - d[3], u),
        v,
    );
    let slope = Vec3::new(
        trilinear(&c.gx, u, v, w) + dfade(t.x) * along_x,
        trilinear(&c.gy, u, v, w) + dfade(t.y) * along_y,
        trilinear(&c.gz, u, v, w) + dfade(t.z) * along_z,
    );
    (trilinear(d, u, v, w) * 1.45, slope * 1.45)
}

/// Gradient noise without the derivative.
#[inline(always)]
pub(crate) fn noise(p: Vec3, seed: u32) -> f32 {
    let cell = (floor_i(p.x), floor_i(p.y), floor_i(p.z));
    let t = Vec3::new(
        p.x - cell.0 as f32,
        p.y - cell.1 as f32,
        p.z - cell.2 as f32,
    );
    let c = corners(cell, t, seed);
    trilinear(&c.dot, fade(t.x), fade(t.y), fade(t.z)) * 1.45
}

/// A fixed rotation before and between octaves. Lattice directions then never
/// line up with each other or with the axis of the globe.
#[inline(always)]
pub(crate) fn turn(p: Vec3) -> Vec3 {
    Vec3::new(
        0.36 * p.x + 0.48 * p.y - 0.80 * p.z,
        -0.80 * p.x + 0.60 * p.y,
        0.48 * p.x + 0.64 * p.y + 0.60 * p.z,
    )
}

#[inline(always)]
fn unturn(p: Vec3) -> Vec3 {
    Vec3::new(
        0.36 * p.x - 0.80 * p.y + 0.48 * p.z,
        0.48 * p.x + 0.60 * p.y + 0.64 * p.z,
        -0.80 * p.x + 0.60 * p.z,
    )
}

/// `e^x` to about one part in ten thousand, without a library call.
#[inline(always)]
pub(crate) fn exp_fast(x: f32) -> f32 {
    let t = x.clamp(-80.0, 80.0) * std::f32::consts::LOG2_E;
    let whole = floor_i(t);
    let f = t - whole as f32;
    let fraction = 1.0 + f * (0.695_976 + f * (0.224_94 + f * 0.079_084));
    f32::from_bits(((whole + 127) << 23) as u32) * fraction
}

/// A smooth stand-in for sine and cosine of `turns` full turns.
#[inline(always)]
pub(crate) fn wave(turns: f32) -> (f32, f32) {
    let arc = |t: f32| {
        let t = t - floor_i(t + 0.5) as f32;
        let y = 8.0 * t - 16.0 * t * t.abs();
        0.775 * y + 0.225 * y * y.abs()
    };
    (arc(turns), arc(turns + 0.25))
}

/// The finest frequency worth evaluating, in cycles per planet radius.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lod {
    pub(crate) max_frequency: f32,
}

impl Lod {
    /// Limits detail to what the samples can carry, and to what the final
    /// pixels can show. Finer detail would only turn into grain.
    pub(crate) fn for_radius(sample_radius: f32, pixel_radius: f32) -> Self {
        Self {
            max_frequency: (sample_radius * 0.42).min(pixel_radius * 1.15),
        }
    }

    /// Weight of an octave: 1 when resolved, 0 when finer than the pixels.
    #[inline(always)]
    pub(crate) fn weight(self, frequency: f32) -> f32 {
        (self.max_frequency / frequency - 0.6).clamp(0.0, 1.0)
    }
}

/// Fractal sum of `octaves` starting at `frequency`.
pub(crate) fn fbm(p: Vec3, frequency: f32, octaves: u32, gain: f32, seed: u32, lod: Lod) -> f32 {
    let mut q = turn(p) * frequency;
    let mut f = frequency;
    let mut amplitude = 1.0;
    let mut sum = 0.0;
    for octave in 0..octaves {
        let weight = lod.weight(f);
        if weight <= 0.0 {
            break;
        }
        sum += noise(q, seed.wrapping_add(octave * 131)) * amplitude * weight;
        amplitude *= gain;
        f *= LACUNARITY;
        q = turn(q) * LACUNARITY;
    }
    sum
}

/// Eroded fractal: detail fades on steep ground, as sediment smooths valleys
/// and leaves ridges rough. Returns the value and an approximate gradient.
pub(crate) fn eroded_fbm(
    p: Vec3,
    frequency: f32,
    octaves: u32,
    gain: f32,
    seed: u32,
    lod: Lod,
) -> (f32, Vec3) {
    let mut q = turn(p) * frequency;
    let mut f = frequency;
    let mut amplitude = 1.0;
    let mut sum = 0.0;
    let mut gradient_sum = Vec3::ZERO;
    let mut slope = Vec3::ZERO;
    // Maps the gradient of the turned domain back to the object domain.
    let mut back: [Vec3; 3] = [
        unturn(Vec3::X),
        unturn(Vec3::Y),
        unturn(Vec3::new(0.0, 0.0, 1.0)),
    ];
    for octave in 0..octaves {
        let weight = lod.weight(f);
        if weight <= 0.0 {
            break;
        }
        let (n, d) = noise_d(q, seed.wrapping_add(octave * 131));
        let d = back[0] * d.x + back[1] * d.y + back[2] * d.z;
        slope += d * amplitude;
        let damp = 1.0 / (1.0 + slope.dot(slope) * 0.55);
        sum += n * amplitude * weight * damp;
        gradient_sum += d * (amplitude * weight * damp * f);
        amplitude *= gain;
        f *= LACUNARITY;
        q = turn(q) * LACUNARITY;
        // Columns of the accumulated inverse rotation.
        back = [
            compose(&back, unturn(Vec3::X)),
            compose(&back, unturn(Vec3::Y)),
            compose(&back, unturn(Vec3::new(0.0, 0.0, 1.0))),
        ];
    }
    (sum, gradient_sum)
}

#[inline(always)]
fn compose(back: &[Vec3; 3], v: Vec3) -> Vec3 {
    back[0] * v.x + back[1] * v.y + back[2] * v.z
}

/// Ridged multifractal in `0..~1.2`: sharp crests that branch into spurs.
pub(crate) fn ridged(p: Vec3, frequency: f32, octaves: u32, gain: f32, seed: u32, lod: Lod) -> f32 {
    let mut q = turn(p) * frequency;
    let mut f = frequency;
    let mut amplitude = 0.62;
    let mut carry = 1.0_f32;
    let mut sum = 0.0;
    for octave in 0..octaves {
        let weight = lod.weight(f);
        if weight <= 0.0 {
            break;
        }
        let crest = 1.0 - noise(q, seed.wrapping_add(octave * 131)).abs() * 1.35;
        let crest = crest.max(0.0);
        let crest = crest * crest * carry;
        carry = (crest * 1.7).clamp(0.0, 1.0);
        sum += crest * amplitude * weight;
        amplitude *= gain;
        f *= LACUNARITY;
        q = turn(q) * LACUNARITY;
    }
    sum
}

/// A smooth vector field used to bend other fields.
pub(crate) fn warp(p: Vec3, frequency: f32, octaves: u32, seed: u32, lod: Lod) -> Vec3 {
    Vec3::new(
        fbm(p, frequency, octaves, 0.5, seed ^ 0x51A3, lod),
        fbm(
            p + Vec3::new(17.3, 4.1, 9.7),
            frequency,
            octaves,
            0.5,
            seed ^ 0x9C27,
            lod,
        ),
        fbm(
            p + Vec3::new(3.9, 28.6, 14.2),
            frequency,
            octaves,
            0.5,
            seed ^ 0xE46D,
            lod,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytic_derivative_matches_finite_difference() {
        let p = Vec3::new(1.37, -2.41, 0.83);
        let (value, d) = noise_d(p, 7);
        assert!((value - noise(p, 7)).abs() < 1e-5);
        let e = 1e-2;
        let dx = (noise(p + Vec3::X * e, 7) - noise(p - Vec3::X * e, 7)) / (2.0 * e);
        let dy = (noise(p + Vec3::Y * e, 7) - noise(p - Vec3::Y * e, 7)) / (2.0 * e);
        assert!((d.x - dx).abs() < 1e-2, "{} vs {dx}", d.x);
        assert!((d.y - dy).abs() < 1e-2, "{} vs {dy}", d.y);
    }

    #[test]
    fn unresolved_octaves_are_dropped() {
        let coarse = Lod { max_frequency: 4.0 };
        assert_eq!(coarse.weight(1.0), 1.0);
        assert_eq!(coarse.weight(8.0), 0.0);
    }
}
