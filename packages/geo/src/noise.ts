// Seeded 3D gradient noise (Perlin's improved noise) and fractal sums of it. A field over space, so an attribute
// made from it (a cost, a wear mask) agrees wherever two pieces of geometry meet.

import { rng, shuffle } from "./random.ts";

export type Noise3 = (x: number, y: number, z: number) => number;

const GRAD = [
  [1, 1, 0], [-1, 1, 0], [1, -1, 0], [-1, -1, 0],
  [1, 0, 1], [-1, 0, 1], [1, 0, -1], [-1, 0, -1],
  [0, 1, 1], [0, -1, 1], [0, 1, -1], [0, -1, -1],
] as const;

const fade = (t: number) => t * t * t * (t * (t * 6 - 15) + 10);

/** Gradient noise in about [−1, 1], zero on the integer lattice, from a seed. */
export function noise3(seed: number): Noise3 {
  const p = shuffle(Array.from({ length: 256 }, (_, i) => i), rng(seed));
  const perm = new Uint8Array(512);
  for (let i = 0; i < 512; i++) perm[i] = p[i & 255]!;
  const g = (h: number, x: number, y: number, z: number) => {
    const v = GRAD[h % 12]!;
    return v[0] * x + v[1] * y + v[2] * z;
  };
  return (x, y, z) => {
    const X = Math.floor(x), Y = Math.floor(y), Z = Math.floor(z);
    const xi = X & 255, yi = Y & 255, zi = Z & 255;
    x -= X; y -= Y; z -= Z;
    const u = fade(x), v = fade(y), w = fade(z);
    const A = perm[xi]! + yi, AA = perm[A]! + zi, AB = perm[A + 1]! + zi;
    const B = perm[xi + 1]! + yi, BA = perm[B]! + zi, BB = perm[B + 1]! + zi;
    const l = (a: number, b: number, t: number) => a + (b - a) * t;
    return l(
      l(l(g(perm[AA]!, x, y, z), g(perm[BA]!, x - 1, y, z), u), l(g(perm[AB]!, x, y - 1, z), g(perm[BB]!, x - 1, y - 1, z), u), v),
      l(l(g(perm[AA + 1]!, x, y, z - 1), g(perm[BA + 1]!, x - 1, y, z - 1), u), l(g(perm[AB + 1]!, x, y - 1, z - 1), g(perm[BB + 1]!, x - 1, y - 1, z - 1), u), v),
      w,
    );
  };
}

/** A fractal sum of octaves, normalised to about [−1, 1]. */
export function fbm3(n: Noise3, x: number, y: number, z: number, octaves = 4, lacunarity = 2, gain = 0.5): number {
  let sum = 0, amp = 1, norm = 0, f = 1;
  for (let o = 0; o < octaves; o++) {
    sum += amp * n(x * f + o * 17.3, y * f - o * 9.1, z * f + o * 4.7);
    norm += amp;
    amp *= gain;
    f *= lacunarity;
  }
  return sum / norm;
}

/** Ridged noise in [0, 1]: sharp crests where the noise crosses zero (veins, cracks, creeks). */
export function ridged3(n: Noise3, x: number, y: number, z: number, octaves = 4): number {
  let sum = 0, amp = 0.5, f = 1, norm = 0;
  for (let o = 0; o < octaves; o++) {
    const r = 1 - Math.abs(n(x * f + o * 31.7, y * f, z * f - o * 11.3));
    sum += amp * r * r;
    norm += amp;
    amp *= 0.5;
    f *= 2;
  }
  return sum / norm;
}

/**
 * A flow in the plane that neither gathers nor spreads (curl noise): the curl of the noise as a stream function,
 * (∂ψ/∂y, −∂ψ/∂x) with ψ = n(x, y, t), so particles carried on it swirl without bunching up (ink in water, smoke). `t`
 * moves the flow through time smoothly, the same at every call: a pure function of where and when. `e` is the
 * difference step, small against the noise's features.
 */
export function curl2(n: Noise3, x: number, y: number, t = 0, e = 1e-3): [number, number] {
  const dy = (n(x, y + e, t) - n(x, y - e, t)) / (2 * e);
  const dx = (n(x + e, y, t) - n(x - e, y, t)) / (2 * e);
  return [dy, -dx];
}
