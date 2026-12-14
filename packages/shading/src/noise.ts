// The noise in TSL: reference/noise.ts line for line, so a shader, a bake and
// geo draw the same pattern for the same seed. Seeds are u32, periods whole lattice cells (0: no tiling); a period
// passed as a number is built into the shader, a node may change at run time. Octaves are a number: the sum is
// unrolled, so changing it compiles a new shader.

import { Fn, If, Loop, clamp, float, floor, int, min, select, sqrt, uint, uvec3, vec3 } from "three/tsl";
import type { Node } from "three/webgpu";
import { SEED_CELL, SEED_GRADIENT, SEED_VALUE } from "./reference/noise.ts";
import type { NoiseKind } from "./reference/noise.ts";
import { type FloatIn, type IntIn, type Vec3In, asFloat, asInt, asUint, asVec3 } from "./nodes.ts";

type IntRange = { start: number; end: number; type: "int"; condition: string };
/**
 * Three nested ranges in one TSL `Loop`, counters `i`, `j`, `k` (outermost first), each -1 to 1. three r186 takes up to
 * three ranges at run time; its declarations (`@types/three` 0.186) list two, hence the one cast, kept here.
 */
const loop3 = (body: (i: Node<"int">, j: Node<"int">, k: Node<"int">) => void) => {
  const range: IntRange = { start: -1, end: 1, type: "int", condition: "<=" };
  (Loop as unknown as (a: IntRange, b: IntRange, c: IntRange, f: (v: { i: Node<"int">; j: Node<"int">; k: Node<"int"> }) => void) => void)(range, range, range, ({ i, j, k }) => body(i, j, k));
};

/** PCG3D (Jarzynski and Olano, 2020) over a uvec3, as one shader function. */
export const pcgHash3 = Fn(([v0]: [Node<"uvec3">]) => {
  const x = v0.x.mul(uint(1664525)).add(uint(1013904223)).toVar();
  const y = v0.y.mul(uint(1664525)).add(uint(1013904223)).toVar();
  const z = v0.z.mul(uint(1664525)).add(uint(1013904223)).toVar();
  x.addAssign(y.mul(z));
  y.addAssign(z.mul(x));
  z.addAssign(x.mul(y));
  x.assign(x.bitXor(x.shiftRight(uint(16))));
  y.assign(y.bitXor(y.shiftRight(uint(16))));
  z.assign(z.bitXor(z.shiftRight(uint(16))));
  x.addAssign(y.mul(z));
  y.addAssign(z.mul(x));
  z.addAssign(x.mul(y));
  return uvec3(x, y, z);
}).setLayout({ name: "of_pcg3d", type: "uvec3", inputs: [{ name: "v", type: "uvec3" }] });

/** A hash word as 0..1 (`h / u32::MAX`, as the reference divides). */
const unit = (h: Node<"uint">): Node<"float"> => float(h).div(float(4294967295));

/** A lattice coordinate (int) wrapped to the period (0: none), as a u32. */
const wrap = (i: Node<"int">, period: Node<"int">): Node<"uint"> => {
  // `i mod period` by a floor division in floats (exact for cells within 2²⁴ of the origin): GLSL ES leaves `%` with a
  // negative operand undefined, so the reference's ((i % p) + p) % p is not written with it.
  const p = float(select(period.greaterThan(int(1)), period, int(1)));
  const wrapped = i.sub(int(floor(float(i).div(p))).mul(period));
  return uint(select(period.greaterThan(int(0)), wrapped, i));
};

/**
 * `a + (b − a)·t`, as the reference writes it. Not TSL's chained `a.mix(b, t)`, which three r186 reads as
 * `mix(b, t, a)` (MathNode.js `mixElement`); and not `mix()`, which a GPU may compute as `a·(1 − t) + b·t`.
 */
const lerp = (a: Node<"float">, b: Node<"float">, t: Node<"float">): Node<"float"> => a.add(b.sub(a).mul(t));

const fade = (t: Node<"float">): Node<"float"> => t.mul(t).mul(t).mul(t.mul(t.mul(6).sub(15)).add(10));

/** The cell a point falls in (ints) and where in it (0..1). */
const cellOf = (p: Node<"vec3">) => {
  const fl = floor(p);
  return { i: fl.x.toInt(), j: fl.y.toInt(), k: fl.z.toInt(), f: p.sub(fl) };
};

const valueFn = Fn(([p, s, per]: [Node<"vec3">, Node<"uint">, Node<"int">]) => {
  const { i, j, k, f } = cellOf(p);
  const sx = fade(f.x), sy = fade(f.y), sz = fade(f.z);
  const h = (dx: number, dy: number, dz: number) =>
    unit(pcgHash3(uvec3(wrap(i.add(dx), per).bitXor(s.mul(uint(SEED_VALUE))), wrap(j.add(dy), per), wrap(k.add(dz), per))).x);
  return lerp(lerp(lerp(h(0, 0, 0), h(1, 0, 0), sx), lerp(h(0, 1, 0), h(1, 1, 0), sx), sy), lerp(lerp(h(0, 0, 1), h(1, 0, 1), sx), lerp(h(0, 1, 1), h(1, 1, 1), sx), sy), sz);
}).setLayout({ name: "of_value_noise3d", type: "float", inputs: [{ name: "p", type: "vec3" }, { name: "seed", type: "uint" }, { name: "period", type: "int" }] });

/** Value noise, 0 to 1. MaterialX has none by this name (its `noise3d` is gradient noise). */
export const valueNoise3d = (position: Vec3In, seed: IntIn = 0, period: IntIn = 0): Node<"float"> => valueFn(asVec3(position), asUint(seed), asInt(period));

/**
 * One of Perlin's twelve edge gradients, picked by the hash, dotted with the offset: bit 0 of `h % 12` negates the first
 * component, bit 1 the second, and `h / 4` picks the pair (x y, x z, y z), which is the reference's table.
 */
const gradient = (x: Node<"uint">, y: Node<"uint">, z: Node<"uint">, seed: Node<"uint">, d: Node<"vec3">): Node<"float"> => {
  const h = pcgHash3(uvec3(x.bitXor(seed.mul(uint(SEED_GRADIENT))), y, z)).y.mod(uint(12));
  const pair = h.shiftRight(uint(2));
  const a = select(pair.lessThan(uint(2)), d.x, d.y);
  const b = select(pair.equal(uint(0)), d.y, d.z);
  const sa = select(h.bitAnd(uint(1)).equal(uint(0)), a, a.negate());
  const sb = select(h.bitAnd(uint(2)).equal(uint(0)), b, b.negate());
  return sa.add(sb);
};

const perlinFn = Fn(([p, s, per]: [Node<"vec3">, Node<"uint">, Node<"int">]) => {
  const { i, j, k, f } = cellOf(p);
  const sx = fade(f.x), sy = fade(f.y), sz = fade(f.z);
  const g = (dx: number, dy: number, dz: number) => gradient(wrap(i.add(dx), per), wrap(j.add(dy), per), wrap(k.add(dz), per), s, f.sub(vec3(dx, dy, dz)));
  const v = lerp(lerp(lerp(g(0, 0, 0), g(1, 0, 0), sx), lerp(g(0, 1, 0), g(1, 1, 0), sx), sy), lerp(lerp(g(0, 0, 1), g(1, 0, 1), sx), lerp(g(0, 1, 1), g(1, 1, 1), sx), sy), sz);
  return clamp(v.mul(0.5).add(0.5), 0, 1);
}).setLayout({ name: "of_perlin_noise3d", type: "float", inputs: [{ name: "p", type: "vec3" }, { name: "seed", type: "uint" }, { name: "period", type: "int" }] });

/** Gradient (Perlin) noise, about 0 to 1, 0.5 on average. MaterialX: `noise3d` (its character; another hash). */
export const perlinNoise3d = (position: Vec3In, seed: IntIn = 0, period: IntIn = 0): Node<"float"> => perlinFn(asVec3(position), asUint(seed), asInt(period));

const cellularFn = Fn(([p, s, per]: [Node<"vec3">, Node<"uint">, Node<"int">]) => {
  const { i, j, k, f } = cellOf(p);
  const f1 = float(3.4028234663852886e38).toVar();
  const f2 = float(3.4028234663852886e38).toVar();
  const id = uint(0).toVar();
  // The 27 cells round it, in the reference's order (z, then y, then x): one loop of three ranges, so each counter has
  // a name of its own (nested loops would all be `i` and shadow one another).
  loop3((dz, dy, dx) => {
    const h = pcgHash3(uvec3(wrap(i.add(dx), per).bitXor(s.mul(uint(SEED_CELL))), wrap(j.add(dy), per), wrap(k.add(dz), per))).toVar();
    const d = vec3(float(dx).add(unit(h.x)).sub(f.x), float(dy).add(unit(h.y)).sub(f.y), float(dz).add(unit(h.z)).sub(f.z));
    const dd = d.x.mul(d.x).add(d.y.mul(d.y)).add(d.z.mul(d.z));
    If(dd.lessThan(f1), () => {
      f2.assign(f1);
      f1.assign(dd);
      id.assign(h.x.bitXor(h.y));
    }).ElseIf(dd.lessThan(f2), () => {
      f2.assign(dd);
    });
  });
  return vec3(min(sqrt(f1), 1), min(sqrt(f2), 1), unit(id));
}).setLayout({ name: "of_cellular_noise3d", type: "vec3", inputs: [{ name: "p", type: "vec3" }, { name: "seed", type: "uint" }, { name: "period", type: "int" }] });

/**
 * Cellular noise: a vec3 of the nearest and second-nearest feature distances (each at most 1) and the nearest's cell
 * id, 0..1. MaterialX: `worleynoise3d` gives the first (its character; another hash).
 */
export const cellularNoise3d = (position: Vec3In, seed: IntIn = 0, period: IntIn = 0): Node<"vec3"> => cellularFn(asVec3(position), asUint(seed), asInt(period));

/** One octave of a kind, as a float. */
export function noise3d(kind: NoiseKind, position: Vec3In, seed: IntIn = 0, period: IntIn = 0) {
  switch (kind) {
    case "value":
      return valueNoise3d(position, seed, period);
    case "perlin":
      return perlinNoise3d(position, seed, period);
    case "worley":
      return cellularNoise3d(position, seed, period).x;
    case "worleyEdge": {
      const c = cellularNoise3d(position, seed, period);
      return c.y.sub(c.x);
    }
    case "cell":
      return cellularNoise3d(position, seed, period).z;
  }
}

/**
 * A fractal sum of `octaves` of a kind, normalised to its range: each octave twice the frequency and the period, `gain`
 * times the amplitude, its own seed (`seed + 31·o`). MaterialX: `fractal3d` (its character; another hash).
 */
export function fractalNoise3d(kind: NoiseKind, position: Vec3In, octaves = 3, gain: FloatIn = 0.5, seed: IntIn = 0, period: IntIn = 0) {
  const p = asVec3(position);
  const g = asFloat(gain);
  const s = asUint(seed);
  const per = asInt(period);
  let sum: Node<"float"> = float(0);
  let amp: Node<"float"> = float(1);
  let norm: Node<"float"> = float(0);
  const n = Math.min(12, Math.max(1, Math.round(octaves)));
  for (let o = 0; o < n; o++) {
    const scale = 2 ** o;
    sum = sum.add(amp.mul(noise3d(kind, p.mul(scale), s.add(uint(31 * o)), per.mul(scale))));
    norm = norm.add(amp);
    amp = amp.mul(g);
  }
  return sum.div(norm);
}
