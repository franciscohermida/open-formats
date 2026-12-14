// The noise's plain TypeScript twin: the same algorithm as crates/geometry's
// noise.rs and as ../noise.ts's TSL, operation by operation in 32-bit floats (`Math.fround`) and wrapping 32-bit
// integers (`Math.imul`, `>>> 0`), so it gives Rust's bits: a check holds it to the golden values pinned in
// noise.rs's tests. After TextureCraft's crates/texel/src/noise.rs (storytold/texturecraft, MIT or Apache-2.0; NOTICE).

const f = Math.fround;

/** PCG3D (Jarzynski and Olano, "Hash Functions for GPU Rendering", 2020): three 32-bit words from three. */
export function pcg3d(x: number, y: number, z: number): [number, number, number] {
  let a = (Math.imul(x, 1664525) + 1013904223) >>> 0;
  let b = (Math.imul(y, 1664525) + 1013904223) >>> 0;
  let c = (Math.imul(z, 1664525) + 1013904223) >>> 0;
  a = (a + Math.imul(b, c)) >>> 0;
  b = (b + Math.imul(c, a)) >>> 0;
  c = (c + Math.imul(a, b)) >>> 0;
  a = (a ^ (a >>> 16)) >>> 0;
  b = (b ^ (b >>> 16)) >>> 0;
  c = (c ^ (c >>> 16)) >>> 0;
  a = (a + Math.imul(b, c)) >>> 0;
  b = (b + Math.imul(c, a)) >>> 0;
  c = (c + Math.imul(a, b)) >>> 0;
  return [a, b, c];
}

/** Seeds mixed into the first coordinate, one a noise, so value, gradient and cellular noise don't share a pattern. */
export const SEED_VALUE = 0x9e3779b9;
export const SEED_GRADIENT = 0x85ebca6b;
export const SEED_CELL = 0xc2b2ae35;

const cell = (p: number): [number, number] => {
  const fl = Math.floor(p);
  return [fl | 0, f(p - fl)];
};
/** A lattice coordinate wrapped to the period (0: none), as a u32. */
const wrap = (i: number, period: number) => (period === 0 ? i >>> 0 : (((i % period) + period) % period) >>> 0);
const MAX = f(4294967295);
/** A hash word as 0..1. */
export const unit = (h: number) => f(f(h) / MAX);
const fade = (t: number) => f(f(f(t * t) * t) * f(f(t * f(f(t * 6) - 15)) + 10));
const lerp = (a: number, b: number, t: number) => f(a + f(f(b - a) * t));
const seeded = (x: number, seed: number, salt: number) => (x ^ Math.imul(seed, salt)) >>> 0;

export type V3 = readonly [number, number, number];

/** Value noise, 0 to 1. */
export function value(p: V3, seed: number, period = 0): number {
  const [ix, fx] = cell(f(p[0]));
  const [iy, fy] = cell(f(p[1]));
  const [iz, fz] = cell(f(p[2]));
  const [sx, sy, sz] = [fade(fx), fade(fy), fade(fz)];
  const h = (dx: number, dy: number, dz: number) => unit(pcg3d(seeded(wrap(ix + dx, period), seed, SEED_VALUE), wrap(iy + dy, period), wrap(iz + dz, period))[0]);
  return lerp(lerp(lerp(h(0, 0, 0), h(1, 0, 0), sx), lerp(h(0, 1, 0), h(1, 1, 0), sx), sy), lerp(lerp(h(0, 0, 1), h(1, 0, 1), sx), lerp(h(0, 1, 1), h(1, 1, 1), sx), sy), sz);
}

/** One of Perlin's twelve edge gradients, picked by the lattice point's hash, dotted with the offset. */
function gradient(x: number, y: number, z: number, seed: number, d: V3): number {
  const h = pcg3d(seeded(x, seed, SEED_GRADIENT), y, z)[1] % 12;
  const [a, b] =
    h === 0 ? [d[0], d[1]] : h === 1 ? [-d[0], d[1]] : h === 2 ? [d[0], -d[1]] : h === 3 ? [-d[0], -d[1]]
    : h === 4 ? [d[0], d[2]] : h === 5 ? [-d[0], d[2]] : h === 6 ? [d[0], -d[2]] : h === 7 ? [-d[0], -d[2]]
    : h === 8 ? [d[1], d[2]] : h === 9 ? [-d[1], d[2]] : h === 10 ? [d[1], -d[2]] : [-d[1], -d[2]];
  return f(a + b);
}

/** Gradient (Perlin) noise, about 0 to 1, 0.5 on average. */
export function perlin(p: V3, seed: number, period = 0): number {
  const [ix, fx] = cell(f(p[0]));
  const [iy, fy] = cell(f(p[1]));
  const [iz, fz] = cell(f(p[2]));
  const [sx, sy, sz] = [fade(fx), fade(fy), fade(fz)];
  const g = (dx: number, dy: number, dz: number) => gradient(wrap(ix + dx, period), wrap(iy + dy, period), wrap(iz + dz, period), seed, [f(fx - dx), f(fy - dy), f(fz - dz)]);
  const v = lerp(lerp(lerp(g(0, 0, 0), g(1, 0, 0), sx), lerp(g(0, 1, 0), g(1, 1, 0), sx), sy), lerp(lerp(g(0, 0, 1), g(1, 0, 1), sx), lerp(g(0, 1, 1), g(1, 1, 1), sx), sy), sz);
  return Math.min(1, Math.max(0, f(f(v * 0.5) + 0.5)));
}

/** Cellular noise: the nearest and second-nearest feature distances (at most 1 each) and the nearest's cell id, 0..1. */
export function cellular(p: V3, seed: number, period = 0): [number, number, number] {
  const [ix, fx] = cell(f(p[0]));
  const [iy, fy] = cell(f(p[1]));
  const [iz, fz] = cell(f(p[2]));
  let f1 = f(3.4028234663852886e38), f2 = f1, id = 0;
  for (let dz = -1; dz <= 1; dz++)
    for (let dy = -1; dy <= 1; dy++)
      for (let dx = -1; dx <= 1; dx++) {
        const h = pcg3d(seeded(wrap(ix + dx, period), seed, SEED_CELL), wrap(iy + dy, period), wrap(iz + dz, period));
        const d0 = f(f(dx + unit(h[0])) - fx), d1 = f(f(dy + unit(h[1])) - fy), d2 = f(f(dz + unit(h[2])) - fz);
        const dd = f(f(f(d0 * d0) + f(d1 * d1)) + f(d2 * d2));
        if (dd < f1) {
          f2 = f1;
          f1 = dd;
          id = (h[0] ^ h[1]) >>> 0;
        } else if (dd < f2) f2 = dd;
      }
  return [Math.min(f(Math.sqrt(f1)), 1), Math.min(f(Math.sqrt(f2)), 1), unit(id)];
}

/** What a noise gives: the catalogue's names, as in noise.rs's `Kind::from_name`. */
export type NoiseKind = "value" | "perlin" | "worley" | "worleyEdge" | "cell";
export const NOISE_KINDS: readonly NoiseKind[] = ["value", "perlin", "worley", "worleyEdge", "cell"];

/** One octave of a kind. */
export function noise(kind: NoiseKind, p: V3, seed: number, period = 0): number {
  switch (kind) {
    case "value":
      return value(p, seed, period);
    case "perlin":
      return perlin(p, seed, period);
    case "worley":
      return cellular(p, seed, period)[0];
    case "worleyEdge": {
      const [a, b] = cellular(p, seed, period);
      return f(b - a);
    }
    case "cell":
      return cellular(p, seed, period)[2];
  }
}

/** The most octaves a fractal sum takes. */
export const MAX_OCTAVES = 12;

/**
 * A fractal sum of `octaves` of a kind, normalised to the kind's range: each octave twice the frequency (and the
 * period, so the sum tiles as the first octave does), `gain` times the amplitude, and its own seed (`seed + 31·o`).
 */
export function fractal(kind: NoiseKind, p: V3, octaves: number, gain: number, seed: number, period = 0): number {
  let sum = 0, amp = 1, norm = 0, per = period;
  let q: V3 = [f(p[0]), f(p[1]), f(p[2])];
  const g = f(gain);
  for (let o = 0; o < Math.min(MAX_OCTAVES, Math.max(1, Math.round(octaves))); o++) {
    sum = f(sum + f(amp * noise(kind, q, (seed + Math.imul(o, 31)) >>> 0, per)));
    norm = f(norm + amp);
    q = [f(q[0] * 2), f(q[1] * 2), f(q[2] * 2)];
    per = (per * 2) >>> 0;
    amp = f(amp * g);
  }
  return f(sum / norm);
}

/**
 * A tiling noise volume: `size`³ texels, x fastest, each the fractal noise at its centre, the volume spanning `period`
 * lattice cells (above 0: a volume must tile). noise.rs's `volume`, value for value.
 */
export function noiseVolume(size: number, period: number, kind: NoiseKind, octaves: number, gain: number, seed: number): Float32Array {
  if (!(size > 0) || !(period > 0)) throw new Error("noiseVolume: the size and the period must be above 0");
  const out = new Float32Array(size * size * size);
  const step = f(period / size);
  let n = 0;
  for (let k = 0; k < size; k++)
    for (let j = 0; j < size; j++)
      for (let i = 0; i < size; i++) out[n++] = fractal(kind, [f(f(i + 0.5) * step), f(f(j + 0.5) * step), f(f(k + 0.5) * step)], octaves, gain, seed, period);
  return out;
}
