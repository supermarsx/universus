//! Deterministic noise and coordinate helpers.

use super::*;

pub(crate) fn fbm_periodic(
    u: f32,
    v: f32,
    base_cells: i32,
    octaves: i32,
    seed: u64,
    persistence: f32,
) -> f32 {
    let mut amp = 1.0;
    let mut total = 0.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        let cells = base_cells * (1 << octave);
        total += value_noise_periodic(
            u,
            v,
            cells,
            (cells / 2).max(2),
            seed + octave as u64 * 7_919,
        ) * amp;
        norm += amp;
        amp *= persistence;
    }
    total / norm
}

pub(crate) fn fbm_tiled(
    u: f32,
    v: f32,
    base_cells: i32,
    octaves: i32,
    seed: u64,
    persistence: f32,
) -> f32 {
    fbm_periodic(
        u.rem_euclid(1.0),
        v.rem_euclid(1.0),
        base_cells,
        octaves,
        seed,
        persistence,
    )
}

pub(crate) fn value_noise_periodic(u: f32, v: f32, cells_x: i32, cells_y: i32, seed: u64) -> f32 {
    let x = u.rem_euclid(1.0) * cells_x as f32;
    let y = clamp01(v) * cells_y as f32;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let tx = fade(x - ix as f32);
    let ty = fade(y - iy as f32);
    let ix0 = ix.rem_euclid(cells_x);
    let ix1 = (ix + 1).rem_euclid(cells_x);
    let iy0 = iy.clamp(0, cells_y - 1);
    let iy1 = (iy + 1).clamp(0, cells_y - 1);

    let v00 = hash2(ix0, iy0, seed);
    let v10 = hash2(ix1, iy0, seed);
    let v01 = hash2(ix0, iy1, seed);
    let v11 = hash2(ix1, iy1, seed);
    bilerp(v00, v10, v01, v11, tx, ty)
}

pub(crate) fn hash2(x: i32, y: i32, seed: u64) -> f32 {
    let mut n = seed
        ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    n ^= n >> 30;
    n = n.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    n ^= n >> 27;
    n = n.wrapping_mul(0x94D0_49BB_1331_11EB);
    n ^= n >> 31;
    ((n >> 40) as f32) / ((1_u64 << 24) as f32)
}

pub(crate) fn bilerp(a: f32, b: f32, c: f32, d: f32, tx: f32, ty: f32) -> f32 {
    let ab = a + (b - a) * tx;
    let cd = c + (d - c) * tx;
    ab + (cd - ab) * ty
}
