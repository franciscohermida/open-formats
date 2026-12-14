//! 3ds Max's noise function: Perlin's, on a lattice of period 512 whose gradients and hash tables
//! were measured through MAXScript's `noise3` (`noise_table.rs`). On
//! 2,000 scattered points it agrees with `noise3` to 0.0006 on average and 0.003 at most, the measuring's
//! own precision.

use super::noise_table::{GRADIENTS, PLANE, ROW, SEED, SIZE};

const MASK: i32 = SIZE as i32 - 1;

fn gradient(i: i32, j: i32, k: i32) -> [f32; 3] {
    let row = (PLANE[(i & MASK) as usize] as i32 + (j & MASK)) & MASK;
    GRADIENTS[((ROW[row as usize] as i32 + (k & MASK)) & MASK) as usize]
}

fn curve(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// `noise3` at a point.
pub fn noise3(x: f32, y: f32, z: f32) -> f32 {
    let (fx, fy, fz) = (x.floor(), y.floor(), z.floor());
    let (cx, cy, cz) = (fx as i32, fy as i32, fz as i32);
    let (dx, dy, dz) = (x - fx, y - fy, z - fz);
    let (u, v, w) = (curve(dx), curve(dy), curve(dz));
    let d = |i: i32, j: i32, k: i32| {
        let g = gradient(cx + i, cy + j, cz + k);
        g[0] * (dx - i as f32) + g[1] * (dy - j as f32) + g[2] * (dz - k as f32)
    };
    lerp(
        lerp(lerp(d(0, 0, 0), d(1, 0, 0), u), lerp(d(0, 1, 0), d(1, 1, 0), u), v),
        lerp(lerp(d(0, 0, 1), d(1, 0, 1), u), lerp(d(0, 1, 1), d(1, 1, 1), u), v),
        w,
    )
}

/// The slice of the lattice a Noise modifier's seed takes (period 512: read for seeds 0 to 1,100).
pub fn seed_slice(seed: i32) -> f32 {
    f32::from(SEED[(seed & MASK) as usize])
}

/// Fractal noise: `octaves` of it at doubling frequency (all three coordinates), each weaker by
/// `2^(roughness − 1)`; a fraction of an octave adds that fraction of the next.
pub fn fractal(x: f32, y: f32, z: f32, octaves: f32, roughness: f32) -> f32 {
    let gain = 2f32.powf(roughness - 1.0);
    let whole = octaves.floor().max(0.0) as usize;
    let (mut sum, mut amplitude, mut frequency) = (0.0, 1.0, 1.0);
    for _ in 0..whole {
        sum += noise3(x * frequency, y * frequency, z * frequency) * amplitude;
        amplitude *= gain;
        frequency *= 2.0;
    }
    let part = octaves - whole as f32;
    if part > 0.0 {
        sum += noise3(x * frequency, y * frequency, z * frequency) * amplitude * part;
    }
    sum
}
