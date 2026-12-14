//! Seeded, tiling 3D noise, the same in Rust, in `@open-formats/shading`'s TypeScript reference and in its TSL
//! After TextureCraft's `crates/texel/src/noise.rs` (storytold/texturecraft,
//! MIT or Apache-2.0; NOTICE): the PCG3D hash and its value, gradient and cellular noise. Ours adds a period (the lattice
//! wraps every `period` cells, so a baked volume tiles) and a fractal sum that keeps it: each octave doubles the
//! frequency and the period and takes a seed of its own, where TextureCraft's moved each octave by an offset that a
//! tiling sum cannot have.
//!
//! Everything is 32-bit floats and wrapping 32-bit integers, operation by operation, so the TypeScript reference
//! (packages/shading/src/reference/noise.ts, with `Math.fround` and `Math.imul`) gives the same bits: both are held to
//! the golden values in `tests`.

/// PCG3D (Jarzynski and Olano, "Hash Functions for GPU Rendering", 2020).
#[must_use]
pub fn pcg3d(x: u32, y: u32, z: u32) -> [u32; 3] {
    let mut v = [x, y, z].map(|a| a.wrapping_mul(1_664_525).wrapping_add(1_013_904_223));
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[2]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    v = v.map(|a| a ^ (a >> 16));
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[2]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    v
}

/// A lattice cell: its whole part and the fraction.
fn cell(p: f32) -> (i32, f32) {
    let f = p.floor();
    (f as i32, p - f)
}

/// A lattice coordinate wrapped to the period (none when 0).
fn wrap(i: i32, period: u32) -> u32 {
    if period == 0 { i as u32 } else { i.rem_euclid(period as i32) as u32 }
}

/// A hash's word as 0..1.
fn unit(h: u32) -> f32 {
    h as f32 / u32::MAX as f32
}

/// Perlin's quintic fade.
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

const SEED_VALUE: u32 = 0x9E37_79B9;
const SEED_GRADIENT: u32 = 0x85EB_CA6B;
const SEED_CELL: u32 = 0xC2B2_AE35;

/// Value noise, 0 to 1: a random value at each lattice point, blended by the fade.
#[must_use]
pub fn value(p: [f32; 3], seed: u32, period: u32) -> f32 {
    let (ix, fx) = cell(p[0]);
    let (iy, fy) = cell(p[1]);
    let (iz, fz) = cell(p[2]);
    let (sx, sy, sz) = (fade(fx), fade(fy), fade(fz));
    let h = |dx: i32, dy: i32, dz: i32| unit(pcg3d(wrap(ix + dx, period) ^ seed.wrapping_mul(SEED_VALUE), wrap(iy + dy, period), wrap(iz + dz, period))[0]);
    lerp(
        lerp(lerp(h(0, 0, 0), h(1, 0, 0), sx), lerp(h(0, 1, 0), h(1, 1, 0), sx), sy),
        lerp(lerp(h(0, 0, 1), h(1, 0, 1), sx), lerp(h(0, 1, 1), h(1, 1, 1), sx), sy),
        sz,
    )
}

/// One of Perlin's twelve edge gradients, picked by the lattice point's hash, dotted with `f`.
fn gradient(x: u32, y: u32, z: u32, seed: u32, f: [f32; 3]) -> f32 {
    let h = pcg3d(x ^ seed.wrapping_mul(SEED_GRADIENT), y, z)[1] % 12;
    let (a, b) = match h {
        0 => (f[0], f[1]),
        1 => (-f[0], f[1]),
        2 => (f[0], -f[1]),
        3 => (-f[0], -f[1]),
        4 => (f[0], f[2]),
        5 => (-f[0], f[2]),
        6 => (f[0], -f[2]),
        7 => (-f[0], -f[2]),
        8 => (f[1], f[2]),
        9 => (-f[1], f[2]),
        10 => (f[1], -f[2]),
        _ => (-f[1], -f[2]),
    };
    a + b
}

/// Gradient (Perlin) noise, about 0 to 1, 0.5 on average.
#[must_use]
pub fn perlin(p: [f32; 3], seed: u32, period: u32) -> f32 {
    let (ix, fx) = cell(p[0]);
    let (iy, fy) = cell(p[1]);
    let (iz, fz) = cell(p[2]);
    let (sx, sy, sz) = (fade(fx), fade(fy), fade(fz));
    let g = |dx: i32, dy: i32, dz: i32| {
        gradient(wrap(ix + dx, period), wrap(iy + dy, period), wrap(iz + dz, period), seed, [fx - dx as f32, fy - dy as f32, fz - dz as f32])
    };
    let v = lerp(
        lerp(lerp(g(0, 0, 0), g(1, 0, 0), sx), lerp(g(0, 1, 0), g(1, 1, 0), sx), sy),
        lerp(lerp(g(0, 0, 1), g(1, 0, 1), sx), lerp(g(0, 1, 1), g(1, 1, 1), sx), sy),
        sz,
    );
    (v * 0.5 + 0.5).clamp(0.0, 1.0)
}

/// Cellular noise: the distances to the nearest and second-nearest feature points (one a lattice cell, placed by its
/// hash; each distance at most 1) and a 0..1 id of the nearest one's cell.
#[must_use]
pub fn cellular(p: [f32; 3], seed: u32, period: u32) -> (f32, f32, f32) {
    let (ix, fx) = cell(p[0]);
    let (iy, fy) = cell(p[1]);
    let (iz, fz) = cell(p[2]);
    let (mut f1, mut f2, mut id) = (f32::MAX, f32::MAX, 0u32);
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let h = pcg3d(wrap(ix + dx, period) ^ seed.wrapping_mul(SEED_CELL), wrap(iy + dy, period), wrap(iz + dz, period));
                let o = h.map(unit);
                let d = [dx as f32 + o[0] - fx, dy as f32 + o[1] - fy, dz as f32 + o[2] - fz];
                let d2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                if d2 < f1 {
                    (f2, f1, id) = (f1, d2, h[0] ^ h[1]);
                } else if d2 < f2 {
                    f2 = d2;
                }
            }
        }
    }
    (f1.sqrt().min(1.0), f2.sqrt().min(1.0), unit(id))
}

/// What a noise gives: its kind, and for cellular which of its numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Value,
    Perlin,
    /// The nearest feature's distance (Worley's F1).
    Worley,
    /// The second-nearest's less the nearest's: 0 on the walls between cells (veins, cracks).
    WorleyEdge,
    /// The nearest feature's cell id (a flat random value a cell).
    Cell,
}

impl Kind {
    /// From its name in the catalogue (`"value"`, `"perlin"`, `"worley"`, `"worleyEdge"`, `"cell"`).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Kind> {
        Some(match name {
            "value" => Kind::Value,
            "perlin" => Kind::Perlin,
            "worley" => Kind::Worley,
            "worleyEdge" => Kind::WorleyEdge,
            "cell" => Kind::Cell,
            _ => return None,
        })
    }
}

/// One octave of a kind.
#[must_use]
pub fn noise(kind: Kind, p: [f32; 3], seed: u32, period: u32) -> f32 {
    match kind {
        Kind::Value => value(p, seed, period),
        Kind::Perlin => perlin(p, seed, period),
        Kind::Worley => cellular(p, seed, period).0,
        Kind::WorleyEdge => {
            let (f1, f2, _) = cellular(p, seed, period);
            f2 - f1
        }
        Kind::Cell => cellular(p, seed, period).2,
    }
}

/// A fractal sum of `octaves` (1 to 12) of a kind, normalised to the kind's range: each octave twice the frequency
/// (and the period, so the sum tiles as the first octave does), `gain` times the amplitude, and a seed of its own.
#[must_use]
pub fn fractal(kind: Kind, p: [f32; 3], octaves: u32, gain: f32, seed: u32, period: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut q, mut per) = (0.0f32, 1.0f32, 0.0f32, p, period);
    for o in 0..octaves.clamp(1, 12) {
        sum += amp * noise(kind, q, seed.wrapping_add(o.wrapping_mul(31)), per);
        norm += amp;
        q = q.map(|v| v * 2.0);
        per = per.wrapping_mul(2);
        amp *= gain;
    }
    sum / norm
}

/// A tiling noise volume: `size`³ texels, x fastest, each the fractal noise at its centre, the volume spanning `period`
/// lattice cells (`period` 0 is refused: a volume must tile).
#[must_use]
pub fn volume(size: u32, period: u32, kind: Kind, octaves: u32, gain: f32, seed: u32) -> Vec<f32> {
    if size == 0 || period == 0 {
        return Vec::new();
    }
    let n = size as usize;
    let mut out = Vec::with_capacity(n * n * n);
    let step = period as f32 / size as f32;
    for k in 0..size {
        for j in 0..size {
            for i in 0..size {
                let p = [(i as f32 + 0.5) * step, (j as f32 + 0.5) * step, (k as f32 + 0.5) * step];
                out.push(fractal(kind, p, octaves, gain, seed, period));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden values, shared with `@open-formats/shading`'s checks: the TypeScript reference must give these bits.
    const POINTS: [[f32; 3]; 4] = [[0.25, 0.5, 0.75], [3.7, -1.2, 8.9], [-5.5, 2.25, -0.125], [12.0, 7.5, 3.3]];

    #[test]
    fn golden() {
        assert_eq!(GOLDEN.len(), POINTS.len());
        for (p, g) in POINTS.iter().zip(GOLDEN) {
            let c = cellular(*p, 7, 0);
            let got = [
                value(*p, 7, 0).to_bits(),
                perlin(*p, 7, 0).to_bits(),
                c.0.to_bits(),
                c.1.to_bits(),
                c.2.to_bits(),
                fractal(Kind::Perlin, *p, 4, 0.5, 7, 0).to_bits(),
                fractal(Kind::Perlin, *p, 3, 0.5, 7, 4).to_bits(),
            ];
            assert_eq!(got, g, "at {p:?}");
        }
    }

    /// value, perlin, worley f1, worley f2, cell id, fractal perlin (4 octaves), fractal perlin period 4 (3 octaves),
    /// as f32 bits, seed 7.
    const GOLDEN: [[u32; 7]; 4] = [
        [1_056_095_042, 1_059_147_832, 1_051_205_190, 1_062_797_072, 1_061_140_232, 1_058_688_235, 1_058_811_351],
        [1_063_418_822, 1_060_995_892, 1_055_079_396, 1_055_108_248, 1_042_154_336, 1_059_554_526, 1_053_956_384],
        [1_041_277_544, 1_053_821_806, 1_057_292_580, 1_058_590_859, 1_064_317_871, 1_052_781_695, 1_055_612_665],
        [1_063_136_744, 1_052_925_157, 1_058_815_773, 1_062_564_266, 1_027_258_827, 1_054_296_412, 1_056_619_190],
    ];

    #[test]
    fn a_period_tiles() {
        for kind in [Kind::Value, Kind::Perlin, Kind::Worley, Kind::WorleyEdge, Kind::Cell] {
            for p in POINTS {
                let a = fractal(kind, p, 3, 0.5, 11, 4);
                let b = fractal(kind, [p[0] + 4.0, p[1] - 8.0, p[2] + 12.0], 3, 0.5, 11, 4);
                assert!((a - b).abs() < 1e-5, "{kind:?} at {p:?}: {a} against {b}");
            }
        }
    }

    #[test]
    fn in_range_and_seeded() {
        for i in 0..400 {
            let p = [i as f32 * 0.37, i as f32 * 0.11 - 5.0, i as f32 * 0.23];
            for v in [value(p, 1, 0), perlin(p, 1, 0), cellular(p, 1, 0).0, cellular(p, 1, 0).1, cellular(p, 1, 0).2] {
                assert!((0.0..=1.0).contains(&v));
            }
        }
        assert_ne!(perlin([0.3, 0.4, 0.5], 1, 0), perlin([0.3, 0.4, 0.5], 2, 0));
    }

    #[test]
    fn a_volume_tiles_across_its_faces() {
        let n = 8u32;
        let v = volume(n, 2, Kind::Perlin, 2, 0.5, 3);
        assert_eq!(v.len(), 512);
        // The texel past the last one is the first one again: sample the noise there directly.
        let step = 2.0 / n as f32;
        let past = fractal(Kind::Perlin, [(n as f32 + 0.5) * step, 0.5 * step, 0.5 * step], 2, 0.5, 3, 2);
        assert!((past - v[0]).abs() < 1e-5);
    }
}
