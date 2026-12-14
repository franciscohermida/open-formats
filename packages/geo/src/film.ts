// A film laid on a world's own surfaces, the way a game lays a decal: a stain, moss, a scorch, a spill or a spore bloom
// on the triangles themselves, not on a skin standing off them. A film cut out of a skin standing off the walls
// (3.75 cm off them in 5 cm cells) lays back down as flat facets that break at every corner; the walls and floors
// themselves are exact, and a corner is two surfaces, each with its own film.
//
// How: each triangle is split finer only where the film can reach (to `maxEdge`), each point valued by how far inside
// the film it is from the true distance to its sources (discs with a reach, plus a core band the noise never takes
// away), each finished piece kept on the side of the surface the film lies on, and the whole cut along the value's
// contour (`clipBy`). Two lessons from building it, kept in the code: split across the longest edge only (a four-way
// split of a long strip, a pipe's 4 cm by 5.5 m, makes slivers), and cap a far corner's value at the search radius (a
// floor's two big triangles were thrown away by their far corners, film in their middle and all).

import { Geometry } from "./geometry.ts";
import { geometryFromMesh } from "./convert.ts";
import { triangleSoup } from "./growth.ts";
import { type Mesh, clipBy } from "./mesh.ts";
import { fbm3, noise3 } from "./noise.ts";
import { PointGrid } from "./scatter.ts";
import type { V3 } from "./vec.ts";

export interface FilmSource {
  /** On the surface. */
  at: V3;
  /** How far the film reaches round it (metres), before the noise. */
  r: number;
  /** A reach the noise never takes away (a band that keeps the film continuous), 0 for none. */
  core: number;
  /** What the film there carries as its age. */
  age: number;
}

/** Which side of a finished piece (its middle and a unit normal of its plane) the film lies on: 1 the normal's, −1 the other, 0 neither. */
export type FilmSide = (centre: V3, normal: V3) => -1 | 0 | 1;

export interface FilmOptions {
  /** The longest edge a triangle under the film keeps (metres). */
  maxEdge: number;
  /** How far off the surface the film is laid. */
  lift: number;
  /** A noise added to the reach (not to the core) at a point, about ±`noiseAmp`. Default none. */
  noise?: (x: number, y: number, z: number) => number;
  /** The noise's largest size, so a triangle that can't reach the film is left out early. Default 0. */
  noiseAmp?: number;
  /**
   * Which side a piece's film lies on. Asked per piece (once per 10 cm of a face), not per face: a world's triangles
   * are wound either way, a thin slab has a surface on both sides, and a big face can be partly under the film and
   * partly far from it. Default: the side the triangle's winding faces.
   */
  side?: FilmSide;
}

/** A piece's side is asked once per cell of this size on each face (it only changes past a thin wall's end). */
const SIDE_CELL = 0.1;

/**
 * The sources as a k-d tree of discs, each with its own reach, core and age. It answers the two things the film asks:
 * a point's value (the most over every source of `max(r − d + noise, core − d)`), searched branch and bound so it is
 * always the true one, however far the nearest source; and whether any source reaches within `r` of a point, whatever
 * `r` (a grid's search grows with (r / cell)³, and the film asks it of triangles metres long). Each node keeps its
 * sources' box and their largest reach and core; a leaf holds at most eight.
 */
class SourceTree {
  readonly #pos: Float32Array;
  readonly #r: Float32Array;
  readonly #core: Float32Array;
  readonly #age: Float32Array;
  readonly #order: Uint32Array;
  /** Per node: min x y z, max x y z, largest r, largest core. */
  readonly #box: number[] = [];
  /** Per node: its first and last-plus-one place in `#order`, and its two children (−1 for a leaf). */
  readonly #range: number[] = [];
  readonly #kids: number[] = [];
  // The search in progress (`value`).
  #best = -Infinity;
  #bestAt = -1;
  #noise = 0;

  constructor(sources: readonly FilmSource[]) {
    const n = sources.length;
    this.#pos = new Float32Array(n * 3);
    this.#r = new Float32Array(n);
    this.#core = new Float32Array(n);
    this.#age = new Float32Array(n);
    sources.forEach((s, i) => {
      this.#pos.set(s.at, i * 3);
      this.#r[i] = s.r;
      this.#core[i] = s.core;
      this.#age[i] = s.age;
    });
    this.#order = Uint32Array.from({ length: n }, (_, i) => i);
    if (n) this.#build(0, n);
  }

  #build(s: number, e: number): number {
    const id = this.#range.length / 2;
    this.#range.push(s, e);
    this.#kids.push(-1, -1);
    const P = this.#pos;
    const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
    let r = -Infinity, core = -Infinity;
    for (let i = s; i < e; i++) {
      const q = this.#order[i]!;
      r = Math.max(r, this.#r[q]!);
      core = Math.max(core, this.#core[q]!);
      for (let k = 0; k < 3; k++) {
        const v = P[q * 3 + k]!;
        if (v < lo[k]!) lo[k] = v;
        if (v > hi[k]!) hi[k] = v;
      }
    }
    this.#box.push(...lo, ...hi, r, core);
    if (e - s > 8) {
      const axis = [0, 1, 2].reduce((best, k) => (hi[k]! - lo[k]! > hi[best]! - lo[best]! ? k : best), 0);
      this.#order.subarray(s, e).sort((a, b) => P[a * 3 + axis]! - P[b * 3 + axis]!);
      const m = (s + e) >> 1;
      const left = this.#build(s, m);
      const right = this.#build(m, e);
      this.#kids[id * 2] = left;
      this.#kids[id * 2 + 1] = right;
    }
    return id;
  }

  /** How far (x, y, z) is from node `id`'s box. */
  #gap(id: number, x: number, y: number, z: number): number {
    const b = this.#box, o = id * 8;
    const dx = Math.max(b[o]! - x, 0, x - b[o + 3]!), dy = Math.max(b[o + 1]! - y, 0, y - b[o + 4]!), dz = Math.max(b[o + 2]! - z, 0, z - b[o + 5]!);
    return Math.sqrt(dx * dx + dy * dy + dz * dz);
  }

  /**
   * The value at (x, y, z) with the noise there, and the age of the source that gives it (the lowest-numbered among
   * equals). Past every source's reach it is negative, as far below 0 as the nearest reach is away.
   */
  value(x: number, y: number, z: number, noise: number): [number, number] {
    this.#best = -Infinity;
    this.#bestAt = -1;
    this.#noise = noise;
    if (this.#order.length) this.#value(0, x, y, z);
    return [this.#best, this.#bestAt >= 0 ? this.#age[this.#bestAt]! : 0];
  }

  #value(id: number, x: number, y: number, z: number): void {
    const b = this.#box, o = id * 8;
    // No source here can beat the best found, by its largest reach or core from the nearest point of the box (with a
    // hair to spare for rounding, so an equal one with a lower number is still met).
    const bound = Math.max(b[o + 6]! + this.#noise, b[o + 7]!) - this.#gap(id, x, y, z);
    if (bound + 1e-7 < this.#best) return;
    const left = this.#kids[id * 2]!;
    if (left < 0) {
      const P = this.#pos;
      for (let i = this.#range[id * 2]!; i < this.#range[id * 2 + 1]!; i++) {
        const q = this.#order[i]!, p = q * 3;
        const d = Math.hypot(P[p]! - x, P[p + 1]! - y, P[p + 2]! - z);
        const k = Math.max(this.#r[q]! - d + this.#noise, this.#core[q]! - d);
        if (k > this.#best || (k === this.#best && q < this.#bestAt)) {
          this.#best = k;
          this.#bestAt = q;
        }
      }
      return;
    }
    // The nearer child first, so the best is found early and more is passed over.
    const right = this.#kids[id * 2 + 1]!;
    if (this.#gap(left, x, y, z) <= this.#gap(right, x, y, z)) {
      this.#value(left, x, y, z);
      this.#value(right, x, y, z);
    } else {
      this.#value(right, x, y, z);
      this.#value(left, x, y, z);
    }
  }

  /** Whether any source's centre lies within its own reach (the larger of its `r` and `core`) plus `r` of (x, y, z). */
  any(x: number, y: number, z: number, r: number): boolean {
    return this.#order.length > 0 && this.#any(0, x, y, z, r);
  }

  #any(id: number, x: number, y: number, z: number, r: number): boolean {
    const b = this.#box, o = id * 8;
    if (this.#gap(id, x, y, z) > Math.max(b[o + 6]!, b[o + 7]!) + r) return false;
    const left = this.#kids[id * 2]!;
    if (left < 0) {
      const P = this.#pos;
      for (let i = this.#range[id * 2]!; i < this.#range[id * 2 + 1]!; i++) {
        const q = this.#order[i]!, p = q * 3;
        if (Math.hypot(P[p]! - x, P[p + 1]! - y, P[p + 2]! - z) <= Math.max(this.#r[q]!, this.#core[q]!) + r) return true;
      }
      return false;
    }
    return this.#any(left, x, y, z, r) || this.#any(this.#kids[id * 2 + 1]!, x, y, z, r);
  }
}

/**
 * The film over `tris` (nine numbers a triangle, world space), from `sources`, as a mesh with vertex normals and the
 * attributes `age` (the deciding source's) and `edge` (how far inside the film, 0 along its line); null where nothing
 * is covered. Every point's value is its true one (not searched within a fixed radius and capped past it), so its
 * outline is not notched where corners fall just outside a big source's reach.
 */
export function filmOnTriangles(tris: ArrayLike<number>, sources: readonly FilmSource[], o: FilmOptions): Mesh | null {
  if (!sources.length) return null;
  const noiseAt = o.noise ?? (() => 0);
  const noiseAmp = o.noiseAmp ?? 0;
  const side: FilmSide = o.side ?? (() => 1);
  const tree = new SourceTree(sources);
  type Val = [number, number];
  const valueAt = (x: number, y: number, z: number): Val => tree.value(x, y, z, noiseAt(x, y, z));
  // Whether any of a triangle could be under the film: some source within its own reach (and the noise's) of a point of
  // it, every one of which lies within two thirds of the longest edge of its centroid (a median is at most that edge
  // long). Asked of the sources, so a triangle whose corners all lie outside the film while its middle is inside (a
  // 30 cm one by a big source's outline) is still split.
  const reachable = (a: V3, b: V3, c: V3, L: number) =>
    tree.any((a[0] + b[0] + c[0]) / 3, (a[1] + b[1] + c[1]) / 3, (a[2] + b[2] + c[2]) / 3, noiseAmp + (2 / 3) * L * (1 + 1e-9) + 1e-7);
  const pos: number[] = [],
    nrm: number[] = [],
    idx: number[] = [],
    edge: number[] = [],
    ages: number[] = [];
  // Points shared between triangles by place (to a twentieth of a millimetre) and side, so the film has no cracks.
  const at = new Map<string, number>();
  const sign = (x: number) => (x > 0.5 ? 1 : x < -0.5 ? -1 : 0);
  const vertex = (p: V3, n: V3, val: Val) => {
    const key = `${Math.round(p[0] * 2e4)},${Math.round(p[1] * 2e4)},${Math.round(p[2] * 2e4)},${sign(n[0])}${sign(n[1])}${sign(n[2])}`;
    let i = at.get(key);
    if (i === undefined) {
      i = pos.length / 3;
      pos.push(p[0] + n[0] * o.lift, p[1] + n[1] * o.lift, p[2] + n[2] * o.lift);
      nrm.push(n[0], n[1], n[2]);
      edge.push(val[0]);
      ages.push(val[1]);
      at.set(key, i);
    }
    return i;
  };
  const seen = new Set<string>();
  const sides = new Map<string, -1 | 0 | 1>();
  let face = 0;
  const mid = (a: V3, b: V3): V3 => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2, (a[2] + b[2]) / 2];
  const dist = (a: V3, b: V3) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
  // Each corner's value travels down with it: only a split's new point is looked up.
  const refine = (a: V3, b: V3, c: V3, A: Val, B: Val, C: Val, n: V3, depth: number) => {
    const ab = dist(a, b),
      bc = dist(b, c),
      ca = dist(c, a);
    const L = Math.max(ab, bc, ca);
    const hi = Math.max(A[0], B[0], C[0]);
    // Nothing of the film can lie inside: every corner is outside it by more than the triangle is long (a corner's value
    // is its true one, and a point inside is within `L` of it, the noise at most twice its amplitude apart), or no source
    // reaches into the triangle at all.
    if (hi < 0 && (hi + L + 2 * noiseAmp < 0 || !reachable(a, b, c, L))) return;
    // Fine enough, or wholly inside the film (nothing to cut there, and a flat face needs no more points). A point inside
    // is at most `L` from a corner, and the noise there may be `noiseAmp` below the corner's where the corner's was as
    // far above: twice the amplitude.
    if (L <= o.maxEdge || depth > 40 || Math.min(A[0], B[0], C[0]) > L + 2 * noiseAmp) {
      // Wholly outside: the cut would drop it anyway.
      if (hi < 0) return;
      const cx = (a[0] + b[0] + c[0]) / 3,
        cy = (a[1] + b[1] + c[1]) / 3,
        cz = (a[2] + b[2] + c[2]) / 3;
      const sk = `${face},${Math.floor(cx / SIDE_CELL)},${Math.floor(cy / SIDE_CELL)},${Math.floor(cz / SIDE_CELL)}`;
      let sd = sides.get(sk);
      if (sd === undefined) sides.set(sk, (sd = side([cx, cy, cz], n)));
      if (!sd) return;
      const nn: V3 = sd > 0 ? n : [-n[0], -n[1], -n[2]];
      const ia = vertex(a, nn, A),
        ib = vertex(b, nn, B),
        ic = vertex(c, nn, C);
      // Once: the two faces of a two-sided surface turn to the same side.
      const key = [ia, ib, ic].sort((p, q) => p - q).join(",");
      if (seen.has(key)) return;
      seen.add(key);
      if (sd > 0) idx.push(ia, ib, ic);
      else idx.push(ia, ic, ib);
      return;
    }
    // Split across the longest edge, in two: a long thin triangle keeps its shape (cut in four, a pipe's strip was a
    // sliver a fraction of a millimetre wide by the time its long edge was short enough).
    if (ab >= bc && ab >= ca) {
      const m = mid(a, b),
        M = valueAt(m[0], m[1], m[2]);
      refine(a, m, c, A, M, C, n, depth + 1);
      refine(m, b, c, M, B, C, n, depth + 1);
    } else if (bc >= ca) {
      const m = mid(b, c),
        M = valueAt(m[0], m[1], m[2]);
      refine(a, b, m, A, B, M, n, depth + 1);
      refine(a, m, c, A, M, C, n, depth + 1);
    } else {
      const m = mid(c, a),
        M = valueAt(m[0], m[1], m[2]);
      refine(a, b, m, A, B, M, n, depth + 1);
      refine(m, b, c, M, B, C, n, depth + 1);
    }
  };
  for (let t = 0; t + 8 < tris.length; t += 9) {
    const a: V3 = [tris[t]!, tris[t + 1]!, tris[t + 2]!],
      b: V3 = [tris[t + 3]!, tris[t + 4]!, tris[t + 5]!],
      c: V3 = [tris[t + 6]!, tris[t + 7]!, tris[t + 8]!];
    const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
    const vx = c[0] - a[0], vy = c[1] - a[1], vz = c[2] - a[2];
    const n: V3 = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    const len = Math.hypot(n[0], n[1], n[2]);
    if (len < 1e-9) continue;
    face = t;
    refine(a, b, c, valueAt(...a), valueAt(...b), valueAt(...c), [n[0] / len, n[1] / len, n[2] / len], 0);
  }
  if (!idx.length) return null;
  const m: Mesh = {
    positions: Float32Array.from(pos),
    normals: Float32Array.from(nrm),
    indices: Uint32Array.from(idx),
    attrs: { age: { size: 1, data: Float32Array.from(ages) }, edge: { size: 1, data: Float32Array.from(edge) } },
  };
  const out = clipBy(m, m.attrs.edge!.data, 0);
  return out.indices.length ? out : null;
}

/** Which side the film lies on, as data (a graph's setting), or as code. */
export type FilmSideSetting =
  /** The side each triangle's winding faces (the default). */
  | "normal"
  /** The other. */
  | "flipped"
  /**
   * The side where a guide geometry's nearest point, `offset` off the surface that way and within `radius`, holds a
   * finite `attribute` (a growth's skin, say, 3.75 cm off the walls, with the distance the growth reached along
   * it, Infinity where it didn't; so a thin wall's far side, reached only past the film's reach, gets none). The
   * normal's side is asked first. A wall thinner than `offset` plus `radius` lets the probe on one side find the guide
   * on the other.
   */
  | {
      guide: Geometry;
      attribute: string;
      /** How far off the surface each side is probed (3.75 cm for a skin floating that far off). */
      offset: number;
      /** How near the probe a guide point must be. Default the larger of 5 cm and 1.5 × `offset`. */
      radius?: number;
    }
  | FilmSide;

export interface FilmOnSurfaceOptions {
  /** The sources' point attributes: how far each reaches (required), its core band, its age. Defaults `reach`, `core`, `age`; a missing core or age is 0. */
  reach?: string;
  core?: string;
  age?: string;
  /** The longest edge under the film. Default 0.035. */
  maxEdge?: number;
  /** How far off the surface it is laid. Default 0.003. */
  lift?: number;
  /** A noise on the reach (never on the core): fractal gradient noise (`fbm3`) about ±`amplitude`. Default none. */
  noise?: {
    amplitude: number;
    /** Default 14 (a feature every 7 cm or so). */
    frequency?: number;
    /** Default 2. */
    octaves?: number;
    /** Default 1. */
    seed?: number;
  };
  /** Default "normal". */
  side?: FilmSideSetting;
}

/**
 * A film over `world`'s polygons from the points of `sources` (`filmOnTriangles`, with its settings as data): a
 * geometry of triangles, lifted off the surface along their side's normal, with point attributes `normal`, `age` and
 * `edge` (how far inside the film, 0 along its line: a tide line, a fade). Empty where nothing is covered. A stain, moss,
 * a scorch or a decal from any set of discs; a growth's film, from discs every 2 cm along each tendril's centre line
 * (as wide as it is old) and its painted mass's points.

 */
export function filmOnSurface(world: Geometry, sources: Geometry, options: FilmOnSurfaceOptions = {}): Geometry {
  const P = sources.get("point", "position")?.data;
  const R = sources.get("point", options.reach ?? "reach");
  if (sources.pointCount && !R) throw new Error(`filmOnSurface: the sources have no point attribute "${options.reach ?? "reach"}"`);
  const C = sources.get("point", options.core ?? "core");
  const A = sources.get("point", options.age ?? "age");
  const list: FilmSource[] = [];
  for (let p = 0; p < sources.pointCount; p++)
    list.push({
      at: [P![p * 3]!, P![p * 3 + 1]!, P![p * 3 + 2]!],
      r: R!.data[p * R!.size]!,
      core: C ? C.data[p * C.size]! : 0,
      age: A ? A.data[p * A.size]! : 0,
    });
  const nz = options.noise;
  const field = nz ? noise3(Math.round(nz.seed ?? 1)) : undefined;
  const freq = nz?.frequency ?? 14;
  const mesh = filmOnTriangles(triangleSoup(world), list, {
    maxEdge: options.maxEdge ?? 0.035,
    lift: options.lift ?? 0.003,
    ...(nz && field ? { noise: (x: number, y: number, z: number) => nz.amplitude * fbm3(field, x * freq, y * freq, z * freq, nz.octaves ?? 2), noiseAmp: Math.abs(nz.amplitude) } : {}),
    side: sideOf(options.side ?? "normal"),
  });
  return mesh ? geometryFromMesh(mesh) : new Geometry();
}

function sideOf(setting: FilmSideSetting): FilmSide {
  if (typeof setting === "function") return setting;
  if (setting === "normal") return () => 1;
  if (setting === "flipped") return () => -1;
  const { guide, attribute, offset } = setting;
  const G = guide.get("point", "position")?.data;
  const V = guide.get("point", attribute);
  if (!G || !V) throw new Error(`filmOnSurface: the side's guide has no point attribute "${attribute}"`);
  const radius = setting.radius ?? Math.max(0.05, offset * 1.5);
  const grid = new PointGrid(G, Math.max(0.05, radius), Array.from({ length: guide.pointCount }, (_, i) => i));
  const reached = (c: V3, n: V3, k: number) => {
    const p = grid.nearest(c[0] + n[0] * offset * k, c[1] + n[1] * offset * k, c[2] + n[2] * offset * k, radius);
    return p >= 0 && Number.isFinite(V.data[p * V.size]!);
  };
  return (c, n) => (reached(c, n, 1) ? 1 : reached(c, n, -1) ? -1 : 0);
}
