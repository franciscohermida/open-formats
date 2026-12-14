// Points and attribute values: scatter over a surface, attribute noise, randomize, displace.

import { type Attribute, Geometry, blend, blendSkin } from "./geometry.ts";
import { fbm3, noise3 } from "./noise.ts";
import { hash, rng } from "./random.ts";
import { poissonPick } from "./scatter.ts";
import { withNormals } from "./connectivity.ts";

// --- Points and attributes (settings, defaults and random streams kept stable, so a saved graph gives the same
// result) --------------------------------------------------------------------------------------------------------------

/** The polygons' triangles, fanned from each polygon's first corner, with their vertices, areas and unit normals. */
function trianglesOf(g: Geometry) {
  const P = g.get("point", "position")?.data;
  const tris: { vertices: [number, number, number]; area: number; normal: [number, number, number] }[] = [];
  if (!P) return tris;
  for (let prim = 0; prim < g.primitiveCount; prim++) {
    if (g.kindOf(prim) !== "polygon") continue;
    const s = g.primStart[prim]!;
    for (let v = s + 1; v + 1 < g.primStart[prim + 1]!; v++) {
      const [a, b, c] = [g.pointOf[s]! * 3, g.pointOf[v]! * 3, g.pointOf[v + 1]! * 3];
      const u = [P[b]! - P[a]!, P[b + 1]! - P[a + 1]!, P[b + 2]! - P[a + 2]!];
      const w = [P[c]! - P[a]!, P[c + 1]! - P[a + 1]!, P[c + 2]! - P[a + 2]!];
      const n = [u[1]! * w[2]! - u[2]! * w[1]!, u[2]! * w[0]! - u[0]! * w[2]!, u[0]! * w[1]! - u[1]! * w[0]!];
      const l = Math.hypot(n[0]!, n[1]!, n[2]!);
      if (l > 0) tris.push({ vertices: [s, v, v + 1], area: l / 2, normal: [n[0]! / l, n[1]! / l, n[2]! / l] });
    }
  }
  return tris;
}

export interface ScatterOptions {
  /** How many points (at most 20,000). Default 200. */
  count?: number;
  /** No two points closer than this; 0 for no limit. Default 0.1. */
  spacing?: number;
  /** Default 1. */
  seed?: number;
}

/**
 * Points on the polygons, as many to an area as to another, none closer than `spacing` (Houdini's Scatter, Blender's
 * Distribute Points on Faces in Poisson disk mode). Each point takes its triangle's normal (`normal`), a number in
 * order (`id`), and the surface's point and vertex attributes blended at its spot by the model's rules, as point
 * attributes (so a scattered point has the `uv` of where it landed). Primitive attributes, groups and anonymous
 * attributes are left behind.
 */
export function scatterPoints(g: Geometry, options: ScatterOptions = {}): Geometry {
  const tris = trianglesOf(g);
  const count = Math.min(20000, Math.max(0, Math.round(options.count ?? 200)));
  if (!tris.length || !count) return new Geometry();
  const seed = Math.round(options.seed ?? 1);
  const spacing = options.spacing ?? 0.1;
  const cdf: number[] = [];
  let total = 0;
  for (const t of tris) cdf.push((total += t.area));
  const random = rng(seed * 7919 + 1);
  // More candidates than wanted when they will be thinned.
  const tries = spacing > 0 ? count * 4 : count;
  const spots: { tri: number; w: [number, number, number] }[] = [];
  for (let k = 0; k < tries; k++) {
    const x = random() * total;
    let lo = 0;
    let hi = cdf.length - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (cdf[mid]! < x) lo = mid + 1;
      else hi = mid;
    }
    let a = random();
    let b = random();
    if (a + b > 1) [a, b] = [1 - a, 1 - b];
    spots.push({ tri: lo, w: [1 - a - b, a, b] });
  }
  const P = g.get("point", "position")!.data;
  const pointsOf = (s: { tri: number }) => tris[s.tri]!.vertices.map((v) => g.pointOf[v]!);
  const at = (s: { tri: number; w: [number, number, number] }, k: number) => {
    const [a, b, c] = pointsOf(s);
    return s.w[0] * P[a! * 3 + k]! + s.w[1] * P[b! * 3 + k]! + s.w[2] * P[c! * 3 + k]!;
  };
  let kept = spots;
  if (spacing > 0) {
    const candidates = new Float32Array(spots.length * 3);
    spots.forEach((s, i) => {
      for (let k = 0; k < 3; k++) candidates[i * 3 + k] = at(s, k);
    });
    kept = poissonPick(candidates, spots.map((_, i) => i), { spacing, seed, max: count })
      .sort((x, y) => x - y)
      .map((i) => spots[i]!);
  }
  const out = new Geometry();
  const positions = new Float32Array(kept.length * 3);
  kept.forEach((s, i) => {
    for (let k = 0; k < 3; k++) positions[i * 3 + k] = at(s, k);
  });
  out.addPoints(positions);
  const skin = (name: string) => name === "skinIndex" || name === "skinWeight";
  for (const domain of ["point", "vertex"] as const) {
    for (const [name, a] of g.attributes[domain]) {
      if (name === "position" || name === "normal" || a.group || out.get("point", name)) continue;
      const into = out.add("point", name, { storage: a.storage, size: a.size, meaning: a.meaning, origin: a.origin, anonymous: a.anonymous });
      if (a.strings) into.strings = a.strings.slice();
      if (domain === "point" && skin(name)) continue; // blended per bone below
      kept.forEach((s, i) => blend(a, domain === "point" ? pointsOf(s) : tris[s.tri]!.vertices, s.w, i, into));
    }
  }
  const [si, sw] = [g.get("point", "skinIndex"), g.get("point", "skinWeight")];
  if (si && sw && si.size === sw.size) {
    const [oi, ow] = [out.get("point", "skinIndex")!, out.get("point", "skinWeight")!];
    kept.forEach((s, i) => blendSkin(si, sw, pointsOf(s), s.w, i, oi, ow));
  }
  const N = out.add("point", "normal");
  kept.forEach((s, i) => N.data.set(tris[s.tri]!.normal, i * 3));
  const id = out.add("point", "id");
  kept.forEach((_, i) => (id.data[i] = i));
  return out;
}

/** A point attribute of one `f32` number, kept (and copied when shared) when the geometry has one, else made. */
function numberAttribute(g: Geometry, name: string): Attribute {
  const had = g.get("point", name);
  return had?.size === 1 && had.storage === "f32" ? g.write("point", name) : g.add("point", name, { storage: "f32", size: 1 });
}

export interface NoiseOptions {
  /** The point attribute written. Default `noise`. */
  attribute?: string;
  /** Default 1. */
  amplitude?: number;
  /** Added after the amplitude. Default 0. */
  offset?: number;
  /** The noise's feature size, in the geometry's units. Default 1. */
  size?: number;
  /** 1 to 8. Default 3. */
  octaves?: number;
  /** Ridged (one less twice the absolute fractal noise) instead of plain fractal noise. Default false. */
  ridged?: boolean;
  /** Default 1. */
  seed?: number;
}

/** A point attribute from fractal noise at each point's position (Houdini's Attribute Noise). */
export function attributeNoise(g: Geometry, options: NoiseOptions = {}): Geometry {
  const out = g.derive();
  const P = out.get("point", "position")?.data;
  if (!P) return out;
  const a = numberAttribute(out, options.attribute || "noise");
  const n = noise3(Math.round(options.seed ?? 1));
  const f = 1 / Math.max(options.size ?? 1, 1e-3);
  const amp = options.amplitude ?? 1;
  const off = options.offset ?? 0;
  const oct = Math.min(8, Math.max(1, Math.round(options.octaves ?? 3)));
  for (let i = 0; i < out.pointCount; i++) {
    const v = fbm3(n, P[i * 3]! * f, P[i * 3 + 1]! * f, P[i * 3 + 2]! * f, oct);
    a.data[i] = off + amp * (options.ridged ? 1 - Math.abs(v) * 2 : v);
  }
  return out;
}

export interface RandomizeOptions {
  /** The point attribute written. Default `scale`. */
  attribute?: string;
  /** Default 0.5. */
  min?: number;
  /** Default 1. */
  max?: number;
  /** Default 1. */
  seed?: number;
}

/**
 * A point attribute of a random number between `min` and `max`, the same for a point each time: drawn from its `id`
 * when it has one, so it follows the point through changes of topology, else from its number (Houdini's Attribute
 * Randomize).
 */
export function attributeRandomize(g: Geometry, options: RandomizeOptions = {}): Geometry {
  const out = g.derive();
  const a = numberAttribute(out, options.attribute || "scale");
  const lo = options.min ?? 0.5;
  const hi = options.max ?? 1;
  const seed = Math.round(options.seed ?? 1);
  const id = out.get("point", "id");
  for (let i = 0; i < out.pointCount; i++) a.data[i] = lo + (hi - lo) * hash(id ? id.data[i]! : i, seed, 17);
  return out;
}

/**
 * Each point moved along its normal by an attribute (its first number) times `scale` (Houdini's Peak by an attribute,
 * Blender's Set Position along the normal). Point normals are made by area when there are none; the moved geometry's
 * are dropped, being the old shape's.

 */
export function displace(g: Geometry, options: { attribute?: string; scale?: number } = {}): Geometry {
  const name = options.attribute || "noise";
  const value = g.get("point", name);
  if (!value) throw new Error(`displace: no point attribute "${name}"`);
  const out = g.get("point", "normal") ? g.derive() : withNormals(g, { domain: "point" });
  const N = out.get("point", "normal")!.data;
  const P = out.write("point", "position").data;
  const s = options.scale ?? 0.2;
  for (let i = 0; i < out.pointCount; i++) {
    const d = value.data[i * value.size]! * s;
    for (let k = 0; k < 3; k++) P[i * 3 + k]! += N[i * 3 + k]! * d;
  }
  out.remove("point", "normal");
  return out;
}

