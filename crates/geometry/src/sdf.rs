//! Sparse distance fields and their surfaces: `@open-formats/geo`'s `field.ts` and `surface.ts` in Rust, step for step,
//! so the two give the same numbers (to a float's last bit, but where `exp`, `ln` and `hypot` round differently) and a
//! cook can run either. A field stores 8 × 8 × 8 blocks, only where something was written, in the order they were made;
//! everything else reads as the background. Shapes arrive as data (`ShapeSpec`), not closures.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A hasher for block coordinates: three small integers mixed by multiplication (FxHash's step), far cheaper than the
/// standard library's, which guards against chosen keys a field never sees.
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_i32(&mut self, n: i32) {
        self.write_u64(u64::from(n as u32));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

type Map<K, V> = HashMap<K, V, BuildHasherDefault<KeyHasher>>;
type Set<K> = HashSet<K, BuildHasherDefault<KeyHasher>>;

/// Cells along a block's side.
pub const BLOCK: i32 = 8;
const CELLS: usize = 512;

type Key = (i32, i32, i32);

/// A sparse grid of values: blocks in the order they were made, each `BLOCK³` values, x fastest.
#[derive(Clone, Debug)]
pub struct Field {
    pub voxel: f64,
    pub background: f32,
    index: Map<Key, usize>,
    pub keys: Vec<Key>,
    pub blocks: Vec<Box<[f32; CELLS]>>,
    /// The block read last (most reads fall in the same block as the one before), as geo's `lastKey`.
    last: Cell<(Key, usize)>,
}

const NO_BLOCK: (Key, usize) = ((i32::MIN, i32::MIN, i32::MIN), usize::MAX);

#[inline]
fn local(i: i32, j: i32, k: i32) -> usize {
    ((i & 7) + BLOCK * ((j & 7) + BLOCK * (k & 7))) as usize
}

impl Field {
    pub fn new(voxel: f64, background: f32) -> Field {
        Field { voxel, background, index: Map::default(), keys: Vec::new(), blocks: Vec::new(), last: Cell::new(NO_BLOCK) }
    }

    /// A field from blocks already made (block coordinates three a block, values `BLOCK³` a block).
    pub fn from_blocks(voxel: f64, background: f32, keys: &[i32], values: &[f32]) -> Field {
        let mut f = Field::new(voxel, background);
        for (n, key) in keys.as_chunks::<3>().0.iter().enumerate() {
            let mut b = Box::new([background; CELLS]);
            if let Some(v) = values.get(n * CELLS..(n + 1) * CELLS) {
                b.copy_from_slice(v);
            }
            f.index.insert((key[0], key[1], key[2]), f.blocks.len());
            f.keys.push((key[0], key[1], key[2]));
            f.blocks.push(b);
        }
        f
    }

    pub fn has_block(&self, key: Key) -> bool {
        self.index.contains_key(&key)
    }

    /// The block at `key`, if written.
    #[inline]
    fn find(&self, key: Key) -> Option<usize> {
        let (k, n) = self.last.get();
        if k == key {
            return Some(n);
        }
        let n = *self.index.get(&key)?;
        self.last.set((key, n));
        Some(n)
    }

    fn block_mut(&mut self, key: Key) -> &mut [f32; CELLS] {
        let n = match self.find(key) {
            Some(n) => n,
            None => {
                let n = self.blocks.len();
                self.index.insert(key, n);
                self.keys.push(key);
                self.blocks.push(Box::new([self.background; CELLS]));
                n
            }
        };
        &mut self.blocks[n]
    }

    #[inline]
    pub fn get(&self, i: i32, j: i32, k: i32) -> f32 {
        match self.find((i >> 3, j >> 3, k >> 3)) {
            Some(n) => self.blocks[n][local(i, j, k)],
            None => self.background,
        }
    }

    #[inline]
    pub fn set(&mut self, i: i32, j: i32, k: i32, v: f64) {
        self.block_mut((i >> 3, j >> 3, k >> 3))[local(i, j, k)] = v as f32;
    }

    /// Adds `v` to what is there (as a `Float32Array`'s `+=`: the sum rounded to `f32`).
    #[inline]
    pub fn add(&mut self, i: i32, j: i32, k: i32, v: f64) {
        let cell = &mut self.block_mut((i >> 3, j >> 3, k >> 3))[local(i, j, k)];
        *cell = (f64::from(*cell) + v) as f32;
    }

    /// The value at a point in space, interpolated between the grid's points.
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let (fx, fy, fz) = (x / self.voxel, y / self.voxel, z / self.voxel);
        let (i, j, k) = (fx.floor() as i32, fy.floor() as i32, fz.floor() as i32);
        let (tx, ty, tz) = (fx - f64::from(i), fy - f64::from(j), fz - f64::from(k));
        let c = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let g = |i, j, k| f64::from(self.get(i, j, k));
        c(
            c(c(g(i, j, k), g(i + 1, j, k), tx), c(g(i, j + 1, k), g(i + 1, j + 1, k), tx), ty),
            c(c(g(i, j, k + 1), g(i + 1, j, k + 1), tx), c(g(i, j + 1, k + 1), g(i + 1, j + 1, k + 1), tx), ty),
            tz,
        )
    }

    /// Every block's values, one after another, in the order the blocks were made.
    pub fn values(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.blocks.len() * CELLS);
        for b in &self.blocks {
            out.extend_from_slice(&b[..]);
        }
        out
    }

    /// Every block's coordinates, three a block.
    pub fn key_list(&self) -> Vec<i32> {
        self.keys.iter().flat_map(|&(a, b, c)| [a, b, c]).collect()
    }
}

/// JavaScript's `Math.hypot` for three numbers, as near as plain arithmetic gets.
#[inline]
fn hypot3(x: f64, y: f64, z: f64) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

/// A shape as data: what `field.ts`' sphere, capsule, ellipsoid, disc and flatCapsule make.
#[derive(Clone, Debug)]
pub enum ShapeSpec {
    Sphere { c: [f64; 3], r: f64 },
    Capsule { a: [f64; 3], b: [f64; 3], ra: f64, rb: f64 },
    Ellipsoid { c: [f64; 3], r: [f64; 3] },
    Disc { c: [f64; 3], n: [f64; 3], radius: f64, thickness: f64 },
    FlatCapsule { a: [f64; 3], b: [f64; 3], ra: f64, rb: f64, n: [f64; 3], flat: f64 },
}

/// How many numbers a shape record has: its kind, then up to fourteen parameters.
pub const SHAPE_STRIDE: usize = 15;

impl ShapeSpec {
    /// One record: kind (0 sphere, 1 capsule, 2 ellipsoid, 3 disc, 4 flat capsule), then its numbers in the order the
    /// TypeScript constructor takes them.
    pub fn from_record(r: &[f64]) -> Option<ShapeSpec> {
        let v3 = |o: usize| [r[o], r[o + 1], r[o + 2]];
        Some(match r.first()?.round() as i32 {
            0 => ShapeSpec::Sphere { c: v3(1), r: r[4] },
            1 => ShapeSpec::Capsule { a: v3(1), b: v3(4), ra: r[7], rb: r[8] },
            2 => ShapeSpec::Ellipsoid { c: v3(1), r: v3(4) },
            3 => ShapeSpec::Disc { c: v3(1), n: v3(4), radius: r[7], thickness: r[8] },
            4 => ShapeSpec::FlatCapsule { a: v3(1), b: v3(4), ra: r[7], rb: r[8], n: v3(9), flat: r[12] },
            _ => return None,
        })
    }

    /// The box it fills, as the TypeScript shape's `min` and `max`.
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        match *self {
            ShapeSpec::Sphere { c, r } => ([c[0] - r, c[1] - r, c[2] - r], [c[0] + r, c[1] + r, c[2] + r]),
            ShapeSpec::Capsule { a, b, ra, rb } | ShapeSpec::FlatCapsule { a, b, ra, rb, .. } => {
                let r = ra.max(rb);
                ([a[0].min(b[0]) - r, a[1].min(b[1]) - r, a[2].min(b[2]) - r], [a[0].max(b[0]) + r, a[1].max(b[1]) + r, a[2].max(b[2]) + r])
            }
            ShapeSpec::Ellipsoid { c, r } => {
                let m = r[0].max(r[1]).max(r[2]);
                ([c[0] - m, c[1] - m, c[2] - m], [c[0] + m, c[1] + m, c[2] + m])
            }
            ShapeSpec::Disc { c, radius, thickness, .. } => {
                let e = radius + thickness / 2.0;
                ([c[0] - e, c[1] - e, c[2] - e], [c[0] + e, c[1] + e, c[2] + e])
            }
        }
    }

    /// Signed distance (negative inside), as the TypeScript shape's `sd`.
    pub fn sd(&self, x: f64, y: f64, z: f64) -> f64 {
        match *self {
            ShapeSpec::Sphere { c, r } => hypot3(x - c[0], y - c[1], z - c[2]) - r,
            ShapeSpec::Capsule { a, b, ra, rb } => capsule_sd(a, b, ra, rb, x, y, z),
            ShapeSpec::Ellipsoid { c, r } => {
                let (p, q, d) = ((x - c[0]) / r[0], (y - c[1]) / r[1], (z - c[2]) / r[2]);
                let k0 = hypot3(p, q, d);
                let k1 = hypot3(p / r[0], q / r[1], d / r[2]);
                if k1 > 1e-9 { (k0 * (k0 - 1.0)) / k1 } else { -r[0].min(r[1]).min(r[2]) }
            }
            ShapeSpec::Disc { c, n, radius, thickness } => {
                let h = thickness / 2.0;
                let (px, py, pz) = (x - c[0], y - c[1], z - c[2]);
                let along = px * n[0] + py * n[1] + pz * n[2];
                let across = (px * px + py * py + pz * pz - along * along).max(0.0).sqrt();
                (across - (radius - h)).max(0.0).hypot(along) - h
            }
            ShapeSpec::FlatCapsule { a, b, ra, rb, n, flat } => {
                let k = flat.max(1.0);
                let (mx, my, mz) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0);
                let along = (x - mx) * n[0] + (y - my) * n[1] + (z - mz) * n[2];
                let e = along * (k - 1.0);
                capsule_sd(a, b, ra, rb, x + n[0] * e, y + n[1] * e, z + n[2] * e) / k.sqrt()
            }
        }
    }
}

#[inline]
fn capsule_sd(a: [f64; 3], b: [f64; 3], ra: f64, rb: f64, x: f64, y: f64, z: f64) -> f64 {
    let (bx, by, bz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    let ll = bx * bx + by * by + bz * bz;
    let ll = if ll == 0.0 { 1e-12 } else { ll };
    let (px, py, pz) = (x - a[0], y - a[1], z - a[2]);
    let t = ((px * bx + py * by + pz * bz) / ll).clamp(0.0, 1.0);
    hypot3(px - bx * t, py - by * t, pz - bz * t) - (ra + (rb - ra) * t)
}

/// The grid points (inclusive) whose positions fall in a box, cut to `clip` when there is one.
fn cell_range(voxel: f64, min: [f64; 3], max: [f64; 3], clip: Option<([f64; 3], [f64; 3])>) -> [i32; 6] {
    let (lo, hi) = match clip {
        Some((cmin, cmax)) => {
            ([min[0].max(cmin[0]), min[1].max(cmin[1]), min[2].max(cmin[2])], [max[0].min(cmax[0]), max[1].min(cmax[1]), max[2].min(cmax[2])])
        }
        None => (min, max),
    };
    [
        (lo[0] / voxel).ceil() as i32,
        (hi[0] / voxel).floor() as i32,
        (lo[1] / voxel).ceil() as i32,
        (hi[1] / voxel).floor() as i32,
        (lo[2] / voxel).ceil() as i32,
        (hi[2] / voxel).floor() as i32,
    ]
}

/// `shapesFields`' settings.
#[derive(Clone, Debug)]
pub struct ShapeFieldOptions {
    pub voxel: f64,
    /// Voxels either side of the surface holding exact distances (3 in TypeScript when not given).
    pub band: f64,
    /// How far shapes melt into each other; 0 for a hard union.
    pub smooth: f64,
    pub clip: Option<([f64; 3], [f64; 3])>,
}

/// Signed distance to the union of shapes, and a field per channel of the values they carry (`values[shape]`), as
/// `field.ts`' `shapesFields`.
pub fn shapes_fields(shapes: &[ShapeSpec], values: &[Vec<f64>], channels: usize, o: &ShapeFieldOptions) -> (Field, Vec<Field>) {
    let v = o.voxel;
    let band = o.band * v;
    let k = o.smooth;
    let mut ch: Vec<Field> = (0..channels).map(|_| Field::new(v, 0.0)).collect();
    let value = |s: usize, c: usize| values.get(s).and_then(|vals| vals.get(c)).copied().unwrap_or(0.0);
    if k <= 0.0 {
        let mut f = Field::new(v, band as f32);
        for (si, s) in shapes.iter().enumerate() {
            let (min, max) = s.bounds();
            let r = cell_range(v, [min[0] - band, min[1] - band, min[2] - band], [max[0] + band, max[1] + band, max[2] + band], o.clip);
            for kk in r[4]..=r[5] {
                for j in r[2]..=r[3] {
                    for i in r[0]..=r[1] {
                        let d = s.sd(f64::from(i) * v, f64::from(j) * v, f64::from(kk) * v);
                        if d >= band {
                            continue;
                        }
                        let was = f64::from(f.get(i, j, kk));
                        let dd = d.max(-band);
                        if dd < was {
                            f.set(i, j, kk, dd);
                            for (c, field) in ch.iter_mut().enumerate() {
                                field.set(i, j, kk, value(si, c));
                            }
                        }
                    }
                }
            }
        }
        return (f, ch);
    }
    // Smooth: sum w = exp(−d / k) per point, then d = −k ln(sum); a channel is the sum of w·value over the sum of w.
    let reach = band + 2.0 * k;
    let mut acc = Field::new(v, 0.0);
    for (si, s) in shapes.iter().enumerate() {
        let (min, max) = s.bounds();
        let r = cell_range(v, [min[0] - reach, min[1] - reach, min[2] - reach], [max[0] + reach, max[1] + reach, max[2] + reach], o.clip);
        for kk in r[4]..=r[5] {
            for j in r[2]..=r[3] {
                for i in r[0]..=r[1] {
                    let d = s.sd(f64::from(i) * v, f64::from(j) * v, f64::from(kk) * v);
                    if d >= reach {
                        continue;
                    }
                    let w = (-d.max(-band) / k).exp();
                    acc.add(i, j, kk, w);
                    for (c, field) in ch.iter_mut().enumerate() {
                        field.add(i, j, kk, w * value(si, c));
                    }
                }
            }
        }
    }
    for (n, key) in acc.keys.iter().enumerate() {
        let a = &acc.blocks[n];
        for field in ch.iter_mut() {
            let cb = field.block_mut(*key);
            for i in 0..CELLS {
                cb[i] = if a[i] > 0.0 { (f64::from(cb[i]) / f64::from(a[i])) as f32 } else { 0.0 };
            }
        }
    }
    for b in acc.blocks.iter_mut() {
        for x in b.iter_mut() {
            let a = f64::from(*x);
            *x = if a > 0.0 { (-k * a.ln()).clamp(-band, band) as f32 } else { band as f32 };
        }
    }
    // The background now means "far outside".
    acc.background = band as f32;
    (acc, ch)
}

/// A field's surface as an indexed triangle mesh (`surface.ts`' naive Surface Nets): vertices, triangles, normals from
/// the field's gradient (when asked), and each of `sample`'s fields read at every vertex.
pub struct Surface {
    pub positions: Vec<f32>,
    pub indices: Vec<u32>,
    pub normals: Vec<f32>,
    pub samples: Vec<Vec<f32>>,
}

const EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];

pub fn surface_nets(f: &Field, iso: f64, normals: bool, sample: &[&Field]) -> Surface {
    // Cells are scanned in every written block and the blocks below each, in the order the TypeScript visits them.
    let mut scan: Vec<Key> = Vec::new();
    let mut seen: Set<Key> = Set::default();
    for &(bi, bj, bk) in &f.keys {
        for dz in -1..=0 {
            for dy in -1..=0 {
                for dx in -1..=0 {
                    let key = (bi + dx, bj + dy, bk + dz);
                    if seen.insert(key) {
                        scan.push(key);
                    }
                }
            }
        }
    }
    let mut vertex_of: Map<Key, Box<[i32; CELLS]>> = Map::default();
    let mut pos: Vec<f64> = Vec::new();
    let mut nrm: Vec<f64> = Vec::new();
    let mut cells: Vec<(i32, i32, i32, u8)> = Vec::new();
    let mut c = [0f64; 8];
    for &(bi, bj, bk) in &scan {
        let own = f.has_block((bi, bj, bk));
        for lz in 0..BLOCK {
            for ly in 0..BLOCK {
                for lx in 0..BLOCK {
                    // A cell wholly inside an unwritten block is all background.
                    if !own && lx < BLOCK - 1 && ly < BLOCK - 1 && lz < BLOCK - 1 {
                        continue;
                    }
                    let (i, j, k) = (bi * BLOCK + lx, bj * BLOCK + ly, bk * BLOCK + lz);
                    let mut mask = 0u8;
                    for (q, cq) in c.iter_mut().enumerate() {
                        let q = q as i32;
                        *cq = f64::from(f.get(i + (q & 1), j + ((q >> 1) & 1), k + ((q >> 2) & 1)));
                        if *cq < iso {
                            mask |= 1 << q;
                        }
                    }
                    if mask == 0 || mask == 255 {
                        continue;
                    }
                    let (mut x, mut y, mut z, mut m) = (0.0, 0.0, 0.0, 0.0);
                    for &(a, b) in &EDGES {
                        let (va, vb) = (c[a], c[b]);
                        if (va < iso) == (vb < iso) {
                            continue;
                        }
                        let t = (iso - va) / (vb - va);
                        let bit = |q: usize, s: usize| ((q >> s) & 1) as f64;
                        x += bit(a, 0) + (bit(b, 0) - bit(a, 0)) * t;
                        y += bit(a, 1) + (bit(b, 1) - bit(a, 1)) * t;
                        z += bit(a, 2) + (bit(b, 2) - bit(a, 2)) * t;
                        m += 1.0;
                    }
                    let ids = vertex_of.entry((bi, bj, bk)).or_insert_with(|| Box::new([-1; CELLS]));
                    ids[(lx + BLOCK * (ly + BLOCK * lz)) as usize] = (pos.len() / 3) as i32;
                    let (fx, fy, fz) = (x / m, y / m, z / m);
                    let vx = f.voxel;
                    pos.extend_from_slice(&[(f64::from(i) + fx) * vx, (f64::from(j) + fy) * vx, (f64::from(k) + fz) * vx]);
                    // The normal: the trilinear field's gradient at the vertex, from the corners already read.
                    let gx =
                        (1.0 - fy) * (1.0 - fz) * (c[1] - c[0]) + fy * (1.0 - fz) * (c[3] - c[2]) + (1.0 - fy) * fz * (c[5] - c[4]) + fy * fz * (c[7] - c[6]);
                    let gy =
                        (1.0 - fx) * (1.0 - fz) * (c[2] - c[0]) + fx * (1.0 - fz) * (c[3] - c[1]) + (1.0 - fx) * fz * (c[6] - c[4]) + fx * fz * (c[7] - c[5]);
                    let gz =
                        (1.0 - fx) * (1.0 - fy) * (c[4] - c[0]) + fx * (1.0 - fy) * (c[5] - c[1]) + (1.0 - fx) * fy * (c[6] - c[2]) + fx * fy * (c[7] - c[3]);
                    let gl = hypot3(gx, gy, gz);
                    let gl = if gl == 0.0 { 1.0 } else { gl };
                    nrm.extend_from_slice(&[gx / gl, gy / gl, gz / gl]);
                    cells.push((i, j, k, mask));
                }
            }
        }
    }
    let positions: Vec<f32> = pos.iter().map(|&p| p as f32).collect();
    let vid = |i: i32, j: i32, k: i32| -> i32 { vertex_of.get(&(i >> 3, j >> 3, k >> 3)).map_or(-1, |ids| ids[local(i, j, k)]) };
    let d2 = |p: i32, q: i32| -> f64 {
        let (p, q) = (p as usize * 3, q as usize * 3);
        (0..3).map(|c| (f64::from(positions[p + c]) - f64::from(positions[q + c])).powi(2)).sum()
    };
    let mut tris: Vec<u32> = Vec::new();
    let mut quad = |a: i32, mut b: i32, cc: i32, mut d: i32, flip: bool| {
        if a < 0 || b < 0 || cc < 0 || d < 0 {
            return;
        }
        if flip {
            std::mem::swap(&mut b, &mut d);
        }
        // The shorter diagonal.
        if d2(a, cc) <= d2(b, d) {
            tris.extend_from_slice(&[a as u32, b as u32, cc as u32, a as u32, cc as u32, d as u32]);
        } else {
            tris.extend_from_slice(&[a as u32, b as u32, d as u32, b as u32, cc as u32, d as u32]);
        }
    };
    for (n, &(i, j, k, mask)) in cells.iter().enumerate() {
        let n = n as i32;
        let in0 = mask & 1 != 0;
        // Wound so the faces look toward rising values (out of a solid).
        if in0 != (mask & 2 != 0) {
            quad(n, vid(i, j - 1, k), vid(i, j - 1, k - 1), vid(i, j, k - 1), !in0);
        }
        if in0 != (mask & 4 != 0) {
            quad(n, vid(i, j, k - 1), vid(i - 1, j, k - 1), vid(i - 1, j, k), !in0);
        }
        if in0 != (mask & 16 != 0) {
            quad(n, vid(i - 1, j, k), vid(i - 1, j - 1, k), vid(i, j - 1, k), !in0);
        }
    }
    let samples = sample
        .iter()
        .map(|field| positions.as_chunks::<3>().0.iter().map(|p| field.sample(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])) as f32).collect())
        .collect();
    Surface { positions, indices: tris, normals: if normals { nrm.iter().map(|&x| x as f32).collect() } else { Vec::new() }, samples }
}

/// Squared distance from p to the triangle abc (Ericson, Real-Time Collision Detection 5.1.5), as `field.ts` has it.
#[allow(clippy::too_many_arguments)]
fn point_triangle_dist2(px: f64, py: f64, pz: f64, ax: f64, ay: f64, az: f64, bx: f64, by: f64, bz: f64, cx: f64, cy: f64, cz: f64) -> f64 {
    let (abx, aby, abz) = (bx - ax, by - ay, bz - az);
    let (acx, acy, acz) = (cx - ax, cy - ay, cz - az);
    let (apx, apy, apz) = (px - ax, py - ay, pz - az);
    let d1 = abx * apx + aby * apy + abz * apz;
    let d2 = acx * apx + acy * apy + acz * apz;
    let q = |x: f64, y: f64, z: f64| (px - x) * (px - x) + (py - y) * (py - y) + (pz - z) * (pz - z);
    if d1 <= 0.0 && d2 <= 0.0 {
        return q(ax, ay, az);
    }
    let (bpx, bpy, bpz) = (px - bx, py - by, pz - bz);
    let d3 = abx * bpx + aby * bpy + abz * bpz;
    let d4 = acx * bpx + acy * bpy + acz * bpz;
    if d3 >= 0.0 && d4 <= d3 {
        return q(bx, by, bz);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let t = d1 / (d1 - d3);
        return q(ax + abx * t, ay + aby * t, az + abz * t);
    }
    let (cpx, cpy, cpz) = (px - cx, py - cy, pz - cz);
    let d5 = abx * cpx + aby * cpy + abz * cpz;
    let d6 = acx * cpx + acy * cpy + acz * cpz;
    if d6 >= 0.0 && d5 <= d6 {
        return q(cx, cy, cz);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let t = d2 / (d2 - d6);
        return q(ax + acx * t, ay + acy * t, az + acz * t);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let t = (d4 - d3) / (d4 - d3 + (d5 - d6));
        return q(bx + (cx - bx) * t, by + (cy - by) * t, bz + (cz - bz) * t);
    }
    let den = 1.0 / (va + vb + vc);
    let (v, w) = (vb * den, vc * den);
    q(ax + abx * v + acx * w, ay + aby * v + acy * w, az + abz * v + acz * w)
}

/// Unsigned distance to triangles (nine numbers each), in a narrow band of `band` voxels: `field.ts`' `trianglesField`.
pub fn triangles_field(tris: &[f64], voxel: f64, band: f64, clip: Option<([f64; 3], [f64; 3])>) -> Field {
    let v = voxel;
    let band = band * v;
    let mut f = Field::new(v, band as f32);
    for t in tris.as_chunks::<9>().0 {
        let [ax, ay, az, bx, by, bz, cx, cy, cz] = *t;
        let (ux, uy, uz, wx, wy, wz) = (bx - ax, by - ay, bz - az, cx - ax, cy - ay, cz - az);
        let (nx, ny, nz) = (uy * wz - uz * wy, uz * wx - ux * wz, ux * wy - uy * wx);
        let area2 = hypot3(nx, ny, nz);
        if area2 < 1e-12 {
            continue;
        }
        let r = cell_range(
            v,
            [ax.min(bx).min(cx) - band, ay.min(by).min(cy) - band, az.min(bz).min(cz) - band],
            [ax.max(bx).max(cx) + band, ay.max(by).max(cy) + band, az.max(bz).max(cz) + band],
            clip,
        );
        // The plane's distance first: most points of a big triangle's box are far off its plane.
        let (inx, iny, inz) = (nx / area2, ny / area2, nz / area2);
        for k in r[4]..=r[5] {
            for j in r[2]..=r[3] {
                for i in r[0]..=r[1] {
                    let (px, py, pz) = (f64::from(i) * v, f64::from(j) * v, f64::from(k) * v);
                    if ((px - ax) * inx + (py - ay) * iny + (pz - az) * inz).abs() >= band {
                        continue;
                    }
                    let d = point_triangle_dist2(px, py, pz, ax, ay, az, bx, by, bz, cx, cy, cz).sqrt();
                    if d < band {
                        let cell = &mut f.block_mut((i >> 3, j >> 3, k >> 3))[local(i, j, k)];
                        if d < f64::from(*cell) {
                            *cell = d as f32;
                        }
                    }
                }
            }
        }
    }
    f
}

/// Signs an unsigned distance by flooding the air from the box's open faces and from `air`: `field.ts`'
/// `signByFlood`. Returns how many points the air reached and how many were found enclosed.
pub fn sign_by_flood(f: &mut Field, iso: f64, min: [f64; 3], max: [f64; 3], air: &[[f64; 3]]) -> (usize, usize) {
    let v = f.voxel;
    let (i0, i1) = ((min[0] / v).ceil() as i32, (max[0] / v).floor() as i32);
    let (j0, j1) = ((min[1] / v).ceil() as i32, (max[1] / v).floor() as i32);
    let (k0, k1) = ((min[2] / v).ceil() as i32, (max[2] / v).floor() as i32);
    let (nx, ny, nz) = (i1 - i0 + 1, j1 - j0 + 1, k1 - k0 + 1);
    if nx <= 0 || ny <= 0 || nz <= 0 {
        return (0, 0);
    }
    let (ux, uy, uz) = (nx as usize, ny as usize, nz as usize);
    let n = ux * uy * uz;
    let mut val = vec![0f32; n];
    // 0 unknown open, 1 near a surface, 2 reached by the air.
    let mut state = vec![0u8; n];
    let mut c = 0;
    for k in k0..=k1 {
        for j in j0..=j1 {
            for i in i0..=i1 {
                let d = f.get(i, j, k);
                val[c] = d;
                if f64::from(d) < iso {
                    state[c] = 1;
                }
                c += 1;
            }
        }
    }
    let mut queue: Vec<u32> = Vec::with_capacity(n / 4);
    let idx = |i: i32, j: i32, k: i32| ((i - i0) + nx * ((j - j0) + ny * (k - k0))) as usize;
    let seed = |c: usize, state: &mut [u8], queue: &mut Vec<u32>| {
        if state[c] == 0 {
            state[c] = 2;
            queue.push(c as u32);
        }
    };
    // The box's faces where nothing is near (the background), and the points given as air.
    for k in k0..=k1 {
        for j in j0..=j1 {
            for i in i0..=i1 {
                if i != i0 && i != i1 && j != j0 && j != j1 && k != k0 && k != k1 {
                    continue;
                }
                let c = idx(i, j, k);
                if val[c] >= f.background {
                    seed(c, &mut state, &mut queue);
                }
            }
        }
    }
    // An air point may fall in something: the nearest open point within 60 cm of it is taken instead.
    let look = (0.6 / v).ceil() as i32;
    for p in air {
        // JavaScript's Math.round: halves go up.
        let round = |x: f64| (x + 0.5).floor() as i32;
        let (pi, pj, pk) = (round(p[0] / v), round(p[1] / v), round(p[2] / v));
        let (mut best, mut bd) = (usize::MAX, i32::MAX);
        for dk in -look..=look {
            for dj in -look..=look {
                for di in -look..=look {
                    let (i, j, k) = (pi + di, pj + dj, pk + dk);
                    if i < i0 || i > i1 || j < j0 || j > j1 || k < k0 || k > k1 {
                        continue;
                    }
                    let d = di * di + dj * dj + dk * dk;
                    if d < bd && state[idx(i, j, k)] == 0 {
                        bd = d;
                        best = idx(i, j, k);
                    }
                }
            }
        }
        if best != usize::MAX {
            seed(best, &mut state, &mut queue);
        }
    }
    let (sy, sz) = (ux, ux * uy);
    let mut head = 0;
    while head < queue.len() {
        let c = queue[head] as usize;
        head += 1;
        let (i, j, k) = (c % ux, (c / ux) % uy, c / sz);
        if i > 0 {
            seed(c - 1, &mut state, &mut queue);
        }
        if i < ux - 1 {
            seed(c + 1, &mut state, &mut queue);
        }
        if j > 0 {
            seed(c - sy, &mut state, &mut queue);
        }
        if j < uy - 1 {
            seed(c + sy, &mut state, &mut queue);
        }
        if k > 0 {
            seed(c - sz, &mut state, &mut queue);
        }
        if k < uz - 1 {
            seed(c + sz, &mut state, &mut queue);
        }
    }
    let mut inside = 0;
    let mut c = 0;
    let background = f.background;
    for k in k0..=k1 {
        for j in j0..=j1 {
            for i in i0..=i1 {
                if state[c] == 0 {
                    f.set(i, j, k, -f64::from(val[c].min(background)));
                    inside += 1;
                }
                c += 1;
            }
        }
    }
    (queue.len(), inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spheres_surface_lies_at_its_radius() {
        let o = ShapeFieldOptions { voxel: 0.05, band: 3.0, smooth: 0.0, clip: None };
        let (f, _) = shapes_fields(&[ShapeSpec::Sphere { c: [0.0, 0.0, 0.0], r: 1.0 }], &[], 0, &o);
        let s = surface_nets(&f, 0.0, true, &[]);
        assert!(s.indices.len() > 1000);
        for p in s.positions.as_chunks::<3>().0 {
            let r = hypot3(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
            assert!((r - 1.0).abs() < 0.01, "a vertex at {r}");
        }
    }

    #[test]
    fn a_closed_box_of_triangles_is_signed_inside() {
        // A cube's twelve triangles, 1 m a side; the inside is enclosed, the outside reached by the air.
        let p = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]];
        let faces = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        let tris: Vec<f64> = faces.iter().flat_map(|f: &[usize; 3]| f.iter().flat_map(|&i| p[i])).collect();
        let mut f = triangles_field(&tris, 0.05, 3.0, None);
        let (outside, inside) = sign_by_flood(&mut f, 0.0375, [-0.5, -0.5, -0.5], [1.5, 1.5, 1.5], &[]);
        assert!(outside > 0 && inside > 0);
        assert!(f.sample(0.5, 0.5, 0.5) < 0.0, "the middle is inside");
        assert!(f.sample(1.3, 0.5, 0.5) > 0.0, "beside it is outside");
    }
}
