// Rays against triangles: a bounding volume hierarchy built by binned surface-area splits (Wald, 2007: twelve bins
// along a node's widest axis, the split that costs least by area), and the queries it answers: does a ray hit anything
// before a distance (line of sight), and where does it first hit. What `visibleFrom` asks of the world's triangles, and
// what a World node or a placement on meshes needs.

import { Geometry, keptOf } from "./geometry.ts";
import { triangleSoup } from "./growth.ts";
import type { V3 } from "./vec.ts";

const LEAF = 4;
const BINS = 12;

export class TriangleBVH {
  /** The triangles, nine numbers each, in the order the leaves hold them. */
  readonly tris: Float32Array;
  /** Each triangle's place in the input. */
  readonly order: Uint32Array;
  /** Per node: min x y z, max x y z. */
  private box: Float32Array;
  /** Per node: for a leaf, its first triangle and count (count > 0); for an inner node, its right child (count 0; the left is the next node). */
  private first: Uint32Array;
  private count: Uint32Array;
  private nodes = 0;

  /** From a triangle soup (nine numbers a triangle) or a geometry's polygons. */
  constructor(input: ArrayLike<number> | Geometry) {
    const soup = input instanceof Geometry ? triangleSoup(input) : Float32Array.from(input);
    const n = Math.floor(soup.length / 9);
    const idx = new Uint32Array(n).map((_, i) => i);
    const cen = new Float32Array(n * 3);
    const lo = new Float32Array(n * 3);
    const hi = new Float32Array(n * 3);
    for (let t = 0; t < n; t++)
      for (let k = 0; k < 3; k++) {
        const a = soup[t * 9 + k]!, b = soup[t * 9 + 3 + k]!, c = soup[t * 9 + 6 + k]!;
        lo[t * 3 + k] = Math.min(a, b, c);
        hi[t * 3 + k] = Math.max(a, b, c);
        cen[t * 3 + k] = (a + b + c) / 3;
      }
    const cap = Math.max(1, 2 * n);
    this.box = new Float32Array(cap * 6);
    this.first = new Uint32Array(cap);
    this.count = new Uint32Array(cap);
    const build = (start: number, end: number): number => {
      const node = this.nodes++;
      const b = [Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity];
      const cb = [Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity];
      for (let i = start; i < end; i++) {
        const t = idx[i]!;
        for (let k = 0; k < 3; k++) {
          b[k] = Math.min(b[k]!, lo[t * 3 + k]!);
          b[k + 3] = Math.max(b[k + 3]!, hi[t * 3 + k]!);
          cb[k] = Math.min(cb[k]!, cen[t * 3 + k]!);
          cb[k + 3] = Math.max(cb[k + 3]!, cen[t * 3 + k]!);
        }
      }
      this.box.set(b, node * 6);
      const m = end - start;
      const axis = [0, 1, 2].reduce((best, k) => (cb[k + 3]! - cb[k]! > cb[best + 3]! - cb[best]! ? k : best), 0);
      const extent = cb[axis + 3]! - cb[axis]!;
      if (m <= LEAF || extent <= 0) {
        this.first[node] = start;
        this.count[node] = m;
        return node;
      }
      // Binned SAH: the cost of each of the eleven splits between twelve bins, by the areas of the boxes on each side.
      const binCount = new Uint32Array(BINS);
      const binBox = new Float32Array(BINS * 6);
      for (let i = 0; i < BINS; i++) binBox.set([Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity], i * 6);
      const binOf = (t: number) => Math.min(BINS - 1, Math.floor(((cen[t * 3 + axis]! - cb[axis]!) / extent) * BINS));
      for (let i = start; i < end; i++) {
        const t = idx[i]!;
        const k = binOf(t);
        binCount[k]!++;
        for (let a = 0; a < 3; a++) {
          binBox[k * 6 + a] = Math.min(binBox[k * 6 + a]!, lo[t * 3 + a]!);
          binBox[k * 6 + 3 + a] = Math.max(binBox[k * 6 + 3 + a]!, hi[t * 3 + a]!);
        }
      }
      const area = (bx: number[]) => {
        const [dx, dy, dz] = [bx[3]! - bx[0]!, bx[4]! - bx[1]!, bx[5]! - bx[2]!];
        return dx < 0 ? 0 : dx * dy + dy * dz + dz * dx;
      };
      const leftCost = new Float64Array(BINS);
      let acc = [Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity];
      let accN = 0;
      for (let i = 0; i < BINS - 1; i++) {
        accN += binCount[i]!;
        acc = acc.map((v, a) => (a < 3 ? Math.min(v, binBox[i * 6 + a]!) : Math.max(v, binBox[i * 6 + a]!)));
        leftCost[i] = accN * area(acc);
      }
      let best = -1;
      let bestCost = Infinity;
      acc = [Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity];
      accN = 0;
      for (let i = BINS - 1; i > 0; i--) {
        accN += binCount[i]!;
        acc = acc.map((v, a) => (a < 3 ? Math.min(v, binBox[i * 6 + a]!) : Math.max(v, binBox[i * 6 + a]!)));
        const c = leftCost[i - 1]! + accN * area(acc);
        if (c < bestCost) {
          bestCost = c;
          best = i;
        }
      }
      let mid = start;
      for (let i = start; i < end; i++) {
        if (binOf(idx[i]!) < best) {
          const s = idx[mid]!;
          idx[mid] = idx[i]!;
          idx[i] = s;
          mid++;
        }
      }
      if (mid === start || mid === end) mid = (start + end) >> 1;
      build(start, mid);
      this.first[node] = build(mid, end);
      this.count[node] = 0;
      return node;
    };
    if (n) build(0, n);
    this.order = idx;
    this.tris = new Float32Array(n * 9);
    idx.forEach((t, i) => this.tris.set(soup.subarray(t * 9, t * 9 + 9), i * 9));
  }

  get triangleCount(): number {
    return this.order.length;
  }

  /**
   * The nearest hit along a ray (unit `dir`) no further than `maxDistance`: its distance, its triangle (its input
   * number) and that triangle's unit normal as it is wound, or null.
   */
  closest(from: V3, dir: V3, maxDistance = Infinity): { distance: number; triangle: number; normal: V3 } | null {
    const hit = this.#trace(from, dir, maxDistance, false);
    return hit ? { distance: hit.distance, triangle: this.order[hit.leaf]!, normal: this.#normal(hit.leaf) } : null;
  }

  /** The unit normal, as wound, of the triangle at place `i` in the leaves. */
  #normal(i: number): V3 {
    const T = this.tris, p = i * 9;
    const ux = T[p + 3]! - T[p]!, uy = T[p + 4]! - T[p + 1]!, uz = T[p + 5]! - T[p + 2]!;
    const vx = T[p + 6]! - T[p]!, vy = T[p + 7]! - T[p + 1]!, vz = T[p + 8]! - T[p + 2]!;
    const n: V3 = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    const l = Math.hypot(n[0], n[1], n[2]) || 1;
    return [n[0] / l, n[1] / l, n[2] / l];
  }

  /** Whether the ray hits anything before `maxDistance` (stops at the first hit: line of sight). */
  hits(from: V3, dir: V3, maxDistance = Infinity): boolean {
    return this.#trace(from, dir, maxDistance, true) !== null;
  }

  #trace(o: V3, d: V3, maxT: number, any: boolean): { distance: number; leaf: number } | null {
    if (!this.nodes) return null;
    const inv = [1 / d[0], 1 / d[1], 1 / d[2]];
    let bestT = maxT;
    let bestTri = -1;
    const stack = [0];
    const T = this.tris;
    while (stack.length) {
      const node = stack.pop()!;
      const b = node * 6;
      // Slab test. Along an axis the ray doesn't move on, it is in the slab or it isn't: dividing by that 0 gives
      // 0 × ∞ for an origin on the box's own plane, and a ray down a wall's seam missed the wall (points on a tree's
      // split plane cast along an exact axis).
      let t0 = 0;
      let t1 = bestT;
      for (let k = 0; k < 3; k++) {
        if (d[k] === 0) {
          if (o[k]! < this.box[b + k]! || o[k]! > this.box[b + 3 + k]!) t1 = -1;
          if (t0 > t1) break;
          continue;
        }
        let a = (this.box[b + k]! - o[k]!) * inv[k]!;
        let c = (this.box[b + 3 + k]! - o[k]!) * inv[k]!;
        if (a > c) [a, c] = [c, a];
        if (a > t0) t0 = a;
        if (c < t1) t1 = c;
        if (t0 > t1) break;
      }
      if (t0 > t1) continue;
      const cnt = this.count[node]!;
      if (cnt === 0) {
        stack.push(this.first[node]!, node + 1);
        continue;
      }
      const s = this.first[node]!;
      for (let i = s; i < s + cnt; i++) {
        // Möller–Trumbore.
        const p = i * 9;
        const e1 = [T[p + 3]! - T[p]!, T[p + 4]! - T[p + 1]!, T[p + 5]! - T[p + 2]!];
        const e2 = [T[p + 6]! - T[p]!, T[p + 7]! - T[p + 1]!, T[p + 8]! - T[p + 2]!];
        const h = [d[1] * e2[2]! - d[2] * e2[1]!, d[2] * e2[0]! - d[0] * e2[2]!, d[0] * e2[1]! - d[1] * e2[0]!];
        const det = e1[0]! * h[0]! + e1[1]! * h[1]! + e1[2]! * h[2]!;
        if (Math.abs(det) < 1e-12) continue;
        const f = 1 / det;
        const sv = [o[0] - T[p]!, o[1] - T[p + 1]!, o[2] - T[p + 2]!];
        const u = f * (sv[0]! * h[0]! + sv[1]! * h[1]! + sv[2]! * h[2]!);
        if (u < 0 || u > 1) continue;
        const q = [sv[1]! * e1[2]! - sv[2]! * e1[1]!, sv[2]! * e1[0]! - sv[0]! * e1[2]!, sv[0]! * e1[1]! - sv[1]! * e1[0]!];
        const v = f * (d[0] * q[0]! + d[1] * q[1]! + d[2] * q[2]!);
        if (v < 0 || u + v > 1) continue;
        const t = f * (e2[0]! * q[0]! + e2[1]! * q[1]! + e2[2]! * q[2]!);
        if (t > 1e-9 && t < bestT) {
          bestT = t;
          bestTri = i;
          if (any) return { distance: t, leaf: i };
        }
      }
    }
    return bestTri >= 0 ? { distance: bestT, leaf: bestTri } : null;
  }
}

/**
 * The tree over a geometry's polygons, kept per topology and positions (`keptOf`): a world passed to several
 * operators, or to one operator cooked again, is built over once. Shared, so read only (its queries never write).
 */
export function bvhOf(g: Geometry): TriangleBVH {
  return keptOf(g, "bvh", () => new TriangleBVH(g), { positions: true });
}

export interface VisibleFromOptions {
  /** Where it is seen from (a camera, say). */
  from: V3;
  /** What can stand in the way: a geometry's polygons (its tree kept, `bvhOf`), or a BVH already built over them. */
  against: Geometry | TriangleBVH;
  /** The group written. Default `seen`. */
  group?: string;
  /** The points' normal. Default `normal`. */
  normal?: string;
  /** A point must face the viewpoint at least this much (the cosine). Default 0.05. */
  facing?: number;
  /** The ray starts this far off the surface, along the normal. Default 0.04. */
  offset?: number;
  /** And may stop this far short of the viewpoint (a hit that near is the viewpoint's own surroundings). Default 0.08. */
  margin?: number;
}

/**
 * Which points are seen from a place: those facing it, whose ray to it meets nothing on the way (a ray from a little
 * off the surface, stopping a little short), as a point group.
 */
export function visibleFrom(g: Geometry, options: VisibleFromOptions): Geometry {
  const P = g.get("point", "position")!.data;
  const N = g.get("point", options.normal ?? "normal");
  if (!N) throw new Error(`visibleFrom: no point attribute "${options.normal ?? "normal"}"`);
  const bvh = options.against instanceof TriangleBVH ? options.against : bvhOf(options.against);
  const facing = options.facing ?? 0.05;
  const offset = options.offset ?? 0.04;
  const margin = options.margin ?? 0.08;
  const view = options.from;
  const out = g.derive();
  const seen = out.add("point", options.group ?? "seen", { group: true });
  for (let p = 0; p < g.pointCount; p++) {
    const at: V3 = [P[p * 3]!, P[p * 3 + 1]!, P[p * 3 + 2]!];
    const nv: V3 = [N.data[p * 3]!, N.data[p * 3 + 1]!, N.data[p * 3 + 2]!];
    const to: V3 = [view[0] - at[0], view[1] - at[1], view[2] - at[2]];
    const dist = Math.hypot(to[0], to[1], to[2]);
    const dir: V3 = dist > 0 ? [to[0] / dist, to[1] / dist, to[2] / dist] : [0, 0, 1];
    if (nv[0] * dir[0] + nv[1] * dir[1] + nv[2] * dir[2] < facing) continue;
    const start: V3 = [at[0] + nv[0] * offset, at[1] + nv[1] * offset, at[2] + nv[2] * offset];
    if (!bvh.hits(start, dir, dist - margin)) seen.data[p] = 1;
  }
  return out;
}

export interface ProjectOntoSurfaceOptions {
  /**
   * The direction each point is cast along, against it: a point attribute of three numbers, pointing out of the surface
   * the point should land on. Default `normal`. Take it from something smooth (a skin's normals, by `attributeTransfer`),
   * not from a coarse field's gradient, which can point into a wall in a gap thinner than a voxel.
   */
  direction?: string;
  /** The ray starts this far out along the direction (no further than `maxMove`). Default 0.06. */
  from?: number;
  /** And ends this far (negative: past the point, inside; no further than `maxMove`). Default −0.02. */
  to?: number;
  /** Then moved this far off the face it hit, along the face's normal; a number, or a point attribute times `offsetScale`. Default 0. */
  offset?: number | string;
  offsetScale?: number;
  /**
   * A point attribute written with the normal of the face each point landed on, turned to face where the ray came from,
   * leaned toward the direction by `lean` (0 the face's own, 1 the direction). A point that doesn't land keeps what
   * the attribute held, or takes its direction when the attribute is new. Default none written.
   */
  up?: string;
  lean?: number;
  /** The point group marking the points that landed; the others stay where they were. Default `hit`. */
  hitGroup?: string;
  /**
   * No point moves further than this (before the offset): the ray is cast only from this far out to this far in, so
   * a face further off is not seen, and the first face within it is taken. A guard for a concave corner, where a
   * normal leaning across it sends the ray onto the other face first (a room, 2026-11-16: 99.9 % landed,
   * median move 0, the largest 6 cm, at such a corner): the point then lands on its own wall when that is within
   * reach, and stays put when nothing is. The ray takes the first face from outside, not the one nearest the point,
   * since that is how a panel in front of a wall is found; this limits how far out it looks. Default none.
   */
  maxMove?: number;
}

/**
 * Points moved onto a real face along their direction, the first the ray meets (Houdini's Ray, Blender's Raycast): each cast from
 * `from` out along its direction back toward itself and on to `to`, landed where it first meets a polygon of
 * `against`, then set `offset` off that face. For placing on the world's own faces what a coarse field can't place:
 * tendrils settled on a 5 cm field in a flat whose wall panels stand 2.4 cm in front of the bare wall, where the
 * field never reaches the panel and its hollow lay behind it (30 to 80 % of the
 * wall tendrils' points behind a face). Settle on the field for the shape, then this for the face.
 */
export function projectOntoSurface(points: Geometry, against: Geometry | TriangleBVH, options: ProjectOntoSurfaceOptions = {}): Geometry {
  const Dn = options.direction ?? "normal";
  const D = points.get("point", Dn);
  if (!D || D.size !== 3) throw new Error(`projectOntoSurface: no point attribute "${Dn}" of three numbers`);
  const maxMove = Math.max(0, options.maxMove ?? Infinity);
  const from = Math.min(options.from ?? 0.06, maxMove), to = Math.max(options.to ?? -0.02, -maxMove);
  if (!(from > to)) throw new Error("projectOntoSurface: the ray must start further out than it ends (from > to)");
  const O = typeof options.offset === "string" ? points.get("point", options.offset) : undefined;
  if (typeof options.offset === "string" && !O) throw new Error(`projectOntoSurface: no point attribute "${options.offset}"`);
  const k = options.offsetScale ?? 1;
  const lean = Math.max(0, Math.min(1, options.lean ?? 0));
  const bvh = against instanceof TriangleBVH ? against : bvhOf(against);
  const out = points.derive();
  const pos = out.write("point", "position").data as Float32Array;
  const hit = out.add("point", options.hitGroup ?? "hit", { group: true });
  // `up` starts as what the attribute of that name held (it may be the direction itself, read above), else as the
  // direction: a point that doesn't land is left with that, not with nothing.
  const before = options.up ? points.get("point", options.up) : undefined;
  const seed = before && before.size === 3 && before.storage === "f32" ? before.data : D.data;
  const up = options.up ? out.add("point", options.up, { size: 3, meaning: "normal" }) : undefined;
  up?.data.set(seed);
  for (let p = 0; p < out.pointCount; p++) {
    let ux = D.data[p * 3]!, uy = D.data[p * 3 + 1]!, uz = D.data[p * 3 + 2]!;
    const l = Math.hypot(ux, uy, uz);
    if (!(l > 0)) continue;
    (ux /= l), (uy /= l), (uz /= l);
    const start: V3 = [pos[p * 3]! + ux * from, pos[p * 3 + 1]! + uy * from, pos[p * 3 + 2]! + uz * from];
    const h = bvh.closest(start, [-ux, -uy, -uz], from - to);
    if (!h) continue;
    // The face's normal, turned toward where the ray came from (a world's faces are wound either way).
    let [nx, ny, nz] = h.normal;
    if (nx * ux + ny * uy + nz * uz < 0) (nx = -nx), (ny = -ny), (nz = -nz);
    const o = O ? O.data[p * O.size]! * k : typeof options.offset === "number" ? options.offset : 0;
    const t = h.distance;
    pos[p * 3] = start[0] - ux * t + nx * o;
    pos[p * 3 + 1] = start[1] - uy * t + ny * o;
    pos[p * 3 + 2] = start[2] - uz * t + nz * o;
    hit.data[p] = 1;
    if (up) {
      const ax = nx + (ux - nx) * lean, ay = ny + (uy - ny) * lean, az = nz + (uz - nz) * lean;
      const al = Math.hypot(ax, ay, az) || 1;
      up.data.set([ax / al, ay / al, az / al], p * 3);
    }
  }
  return out;
}
