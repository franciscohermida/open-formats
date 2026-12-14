// Copies and instances: copyToPoints (Houdini's orientation rules), pointsToSurface, and packed primitives
//: their placement, realize and the instanced draw list.

import { Geometry } from "./geometry.ts";
import { hash } from "./random.ts";
import { type Shape, type SparseField, shapesFields, sphere } from "./field.ts";
import { surfaceNets } from "./surface.ts";
import { geometryFromMesh } from "./convert.ts";
import { Rebuild } from "./rebuild.ts";
import { IDENTITY3, MOVED, partsOf, transformValues } from "./matrix.ts";
import { keepPrimitives, merge, transform } from "./edit.ts";

// --- Copies and surfaces from points ---------------------------------------------------------------------------------

type Q = [number, number, number, number];

/** The turn taking unit vector `from` onto `to` (three.js's `Quaternion.setFromUnitVectors`, number for number). */
function turnBetween(from: [number, number, number], to: [number, number, number]): Q {
  let r = from[0] * to[0] + from[1] * to[1] + from[2] * to[2] + 1;
  let q: Q;
  if (r < Number.EPSILON) {
    r = 0;
    q = Math.abs(from[0]) > Math.abs(from[2]) ? [-from[1], from[0], 0, r] : [0, -from[2], from[1], r];
  } else q = [from[1] * to[2] - from[2] * to[1], from[2] * to[0] - from[0] * to[2], from[0] * to[1] - from[1] * to[0], r];
  const l = Math.hypot(...q);
  return l === 0 ? [0, 0, 0, 1] : [q[0] / l, q[1] / l, q[2] / l, q[3] / l];
}

/** a then b (three.js's `multiplyQuaternions(a, b)`). */
function times(a: Q, b: Q): Q {
  return [
    a[0] * b[3] + a[3] * b[0] + a[1] * b[2] - a[2] * b[1],
    a[1] * b[3] + a[3] * b[1] + a[2] * b[0] - a[0] * b[2],
    a[2] * b[3] + a[3] * b[2] + a[0] * b[1] - a[1] * b[0],
    a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
  ];
}

/** Column-major 4×4 from a move, a turn and a scale along each of the copy's own axes (three.js's `Matrix4.compose`). */
function compose(t: [number, number, number], q: Q, s: [number, number, number]): number[] {
  const [x, y, z, w] = q;
  const [x2, y2, z2] = [x + x, y + y, z + z];
  const [xx, xy, xz, yy, yz, zz, wx, wy, wz] = [x * x2, x * y2, x * z2, y * y2, y * z2, z * z2, w * x2, w * y2, w * z2];
  return [
    (1 - (yy + zz)) * s[0], (xy + wz) * s[0], (xz - wy) * s[0], 0,
    (xy - wz) * s[1], (1 - (xx + zz)) * s[1], (yz + wx) * s[1], 0,
    (xz + wy) * s[2], (yz - wx) * s[2], (1 - (xx + yy)) * s[2], 0,
    t[0], t[1], t[2], 1,
  ];
}

/** Column-major 4×4 whose +Z is unit `n` and whose +Y leans toward `up` (Houdini's N and up), or null when they are parallel. */
function frameOf(t: [number, number, number], n: [number, number, number], up: [number, number, number], s: [number, number, number]): number[] | null {
  let x = [up[1] * n[2] - up[2] * n[1], up[2] * n[0] - up[0] * n[2], up[0] * n[1] - up[1] * n[0]];
  const l = Math.hypot(x[0]!, x[1]!, x[2]!);
  if (l < 1e-9) return null;
  x = x.map((c) => c / l);
  const y = [n[1] * x[2]! - n[2] * x[1]!, n[2] * x[0]! - n[0] * x[2]!, n[0] * x[1]! - n[1] * x[0]!];
  return [x[0]! * s[0], x[1]! * s[0], x[2]! * s[0], 0, y[0]! * s[1], y[1]! * s[1], y[2]! * s[1], 0, n[0] * s[2], n[1] * s[2], n[2] * s[2], 0, t[0], t[1], t[2], 1];
}

export interface CopyToPointsOptions {
  /** Every copy's scale, times the scale attribute. Default 1. */
  scale?: number;
  /**
   * The points' attribute scaling each copy: one number (uniform) or three (along the copy's own x, y and z, Houdini's
   * `scale` beside `pscale`). Default `scale`; none there means 1.
   */
  scaleAttribute?: string;
  /**
   * Turn each copy's +Z onto its point's `normal`: by the shortest arc, or, where the point has an `up` attribute, with
   * the copy's +Y leaning toward it (Houdini's N and up, Blender's Align Euler to Vector twice), so a flat copy faces
   * the way it is told. Default true.
   */
  align?: boolean;
  /** The points' up attribute. Default `up`. */
  upAttribute?: string;
  /**
   * The points' turn as a quaternion (x y z w). Where a point has one it decides the copy's turn alone, before
   * `normal`, `up` and `spin` (Houdini's `orient`, Blender's instance rotation). Default `rotation`.
   */
  rotationAttribute?: string;
  /**
   * Turn each copy about its own +Z by a random angle from its point's `id` (else its number). Default true. Skipped
   * where a point's turn is set by `rotation` or by `up`, which it would undo.
   */
  spin?: boolean;
  /** Default 1. */
  seed?: number;
  /**
   * One packed primitive per point placing `g`, instead of the copies (Houdini's Pack and Instance): nothing is
   * copied, the points keep their attributes, and `realize` gives the same copies back. Default false.
   */
  pack?: boolean;
}

/**
 * A copy of `g` at each point of `points` (Houdini's Copy to Points, Blender's Instance on Points then Realize
 * Instances): scaled by `scale` times the point's scale attribute (one number or three), turned by the point's
 * `rotation` where it has one, else its +Z turned onto the point's normal (its +Y toward `up` where the point has one,
 * else spun about it by the point's id), with every attribute following its meaning as `transform` moves it. The copies are written
 * straight into one geometry, as `merge` of each `transform` would give them, number for number. At most 4,000,000
 * points in all.
 */
export function copyToPoints(g: Geometry, points: Geometry, options: CopyToPointsOptions = {}): Geometry {
  const n = points.pointCount;
  if (!n) return new Geometry();
  if (!options.pack && g.primKind.includes(2)) throw new Error("copyToPoints: a geometry holding volumes can't be copied unpacked (a field stays where it was made); pack it to draw the copies instanced");
  if (!options.pack && n * Math.max(1, g.pointCount) > 4_000_000) throw new Error(`${n} copies of ${g.pointCount} points is too many`);
  const P = points.get("point", "position")!.data;
  const N = points.get("point", "normal")?.data;
  const S = points.get("point", options.scaleAttribute ?? "scale");
  const U = points.get("point", options.upAttribute ?? "up");
  const R = points.get("point", options.rotationAttribute ?? "rotation");
  const id = points.get("point", "id");
  const base = options.scale ?? 1;
  const seed = Math.round(options.seed ?? 1);
  const align = options.align ?? true;
  const spin = options.spin ?? true;
  const up: [number, number, number] = [0, 0, 1];
  const matrices: number[][] = [];
  for (let i = 0; i < n; i++) {
    const s: [number, number, number] =
      S && S.size >= 3 ? [base * S.data[i * S.size]!, base * S.data[i * S.size + 1]!, base * S.data[i * S.size + 2]!] : [0, 0, 0].map(() => base * (S ? S.data[i * S.size]! : 1)) as [number, number, number];
    const at: [number, number, number] = [P[i * 3]!, P[i * 3 + 1]!, P[i * 3 + 2]!];
    if (R && R.size === 4) {
      const r = [R.data[i * 4]!, R.data[i * 4 + 1]!, R.data[i * 4 + 2]!, R.data[i * 4 + 3]!];
      const l = Math.hypot(...r);
      matrices.push(compose(at, l > 0 ? (r.map((c) => c / l) as Q) : [0, 0, 0, 1], s));
      continue;
    }
    let q: Q = [0, 0, 0, 1];
    if (align && N) {
      const v: [number, number, number] = [N[i * 3]!, N[i * 3 + 1]!, N[i * 3 + 2]!];
      const l = Math.hypot(...v) || 1;
      const unit: [number, number, number] = [v[0] / l, v[1] / l, v[2] / l];
      const framed = U && U.size >= 3 ? frameOf(at, unit, [U.data[i * U.size]!, U.data[i * U.size + 1]!, U.data[i * U.size + 2]!], s) : null;
      if (framed) {
        matrices.push(framed);
        continue;
      }
      q = turnBetween(up, unit);
    }
    if (spin) {
      const half = (hash(id ? id.data[i]! : i, seed, 31) * Math.PI * 2) / 2;
      q = times(q, [0, 0, Math.sin(half), Math.cos(half)]);
    }
    matrices.push(compose(at, q, s));
  }
  if (options.pack) return packAtPoints(g, points, matrices);
  const parts = matrices.map(partsOf);
  // A mirroring copy has its winding reversed by `transform`; that rare case is left to it.
  if (parts.some((p) => p.det < 0)) return merge(matrices.map((m) => transform(g, m)));

  const out = new Geometry();
  out.packed = g.packed;
  const [np, nv, nq] = [g.pointCount, g.vertexCount, g.primitiveCount];
  out.pointCount = n * np;
  out.pointOf = new Int32Array(n * nv);
  out.primStart = new Int32Array(n * nq + 1);
  out.primKind = new Uint8Array(n * nq);
  out.primClosed = new Uint8Array(n * nq);
  for (let c = 0; c < n; c++) {
    for (let v = 0; v < nv; v++) out.pointOf[c * nv + v] = g.pointOf[v]! + c * np;
    for (let q = 0; q < nq; q++) out.primStart[c * nq + q + 1] = g.primStart[q + 1]! + c * nv;
    out.primKind.set(g.primKind, c * nq);
    out.primClosed.set(g.primClosed, c * nq);
  }
  for (const domain of ["point", "vertex", "primitive"] as const) {
    const count = g.count(domain);
    for (const [name, a] of g.attributes[domain]) {
      const o = out.add(domain, name, { storage: a.storage, size: a.size, meaning: a.meaning, origin: a.origin, group: a.group, anonymous: a.anonymous });
      let data: ArrayLike<number> = a.data;
      if (a.strings) {
        // As `merge` joins string tables: the empty string first, then the source's in order.
        const strings = o.strings!;
        const remap = a.strings.map((s) => {
          const k = strings.indexOf(s);
          return k >= 0 ? k : strings.push(s) - 1;
        });
        data = Array.from(a.data, (k) => remap[k]!);
      }
      const moved = a.storage === "f32" && MOVED.has(a.meaning);
      for (let c = 0; c < n; c++) {
        if (moved) transformValues(parts[c]!, a.meaning, a.size, a.data, o.data as Float32Array, c * count);
        else o.data.set(data, c * count * a.size);
      }
    }
  }
  // Detail attributes as `merge` takes them: the first copy's (moved by its matrix); a Max edge numbering only for one copy.
  for (const [name, a] of g.attributes.detail) {
    if (name === "edgeNumbering" && n > 1) continue;
    if (a.storage === "f32" && MOVED.has(a.meaning)) {
      const o = { ...a, data: new Float32Array(a.data.length) };
      transformValues(parts[0]!, a.meaning, a.size, a.data, o.data, 0);
      out.attributes.detail.set(name, o);
    } else out.attributes.detail.set(name, a);
  }
  return out;
}

export interface PointsToSurfaceOptions {
  /** Each sphere's radius, times the radius attribute. Default 0.15. */
  radius?: number;
  /** The points' attribute scaling each radius (its first number). Default `scale`; none there means 1. */
  radiusAttribute?: string;
  /** How far neighbouring spheres melt into each other; 0 for a hard union. Default 0.05. */
  melt?: number;
  /** The field's voxel; never fewer than 1/160 of what the points cover. Default 0.03. */
  voxel?: number;
  /**
   * Carry the points' `f32` attributes onto the surface, blended as the spheres melt (a colour or an age reaches the
   * skin). Normals, turns, positions and matrices are not carried. Default true.
   */
  carry?: boolean;
}

/**
 * A sphere at each point, melted into its neighbours, and the skin around them all (Houdini's VDB from Particles then
 * Convert VDB, Blender's Points to Volume then Volume to Mesh): blobs, pebbles, foam. The points' attributes come
 * along.
 */
export function pointsToSurface(points: Geometry, options: PointsToSurfaceOptions = {}): Geometry {
  const P = points.get("point", "position")?.data;
  if (!P || !points.pointCount) return new Geometry();
  const R = points.get("point", options.radiusAttribute ?? "scale");
  const radius = options.radius ?? 0.15;
  const carried =
    options.carry === false
      ? []
      : [...points.attributes.point].filter(([name, a]) => name !== "position" && a.storage === "f32" && !a.group && !MOVED.has(a.meaning));
  const channels = carried.reduce((s, [, a]) => s + a.size, 0);
  const shapes: Shape[] = [];
  const lo = [Infinity, Infinity, Infinity];
  const hi = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < points.pointCount; i++) {
    const c: [number, number, number] = [P[i * 3]!, P[i * 3 + 1]!, P[i * 3 + 2]!];
    for (let k = 0; k < 3; k++) (lo[k] = Math.min(lo[k]!, c[k]!)), (hi[k] = Math.max(hi[k]!, c[k]!));
    const s = sphere(c, radius * (R ? Math.max(0, R.data[i * R.size]!) : 1));
    if (channels) s.values = carried.flatMap(([, a]) => Array.from(a.data.subarray(i * a.size, (i + 1) * a.size)));
    shapes.push(s);
  }
  // No more than 160 voxels across what it covers, however small the voxel asked for.
  const extent = Math.max(hi[0]! - lo[0]!, hi[1]! - lo[1]!, hi[2]! - lo[2]!) + 2 * radius * 2;
  const voxel = Math.max(options.voxel ?? 0.03, extent / 160, 1e-4);
  const fields = shapesFields(shapes, { voxel, smooth: Math.max(0, options.melt ?? 0.05), channels });
  const sample: Record<string, SparseField> = {};
  fields.channels.forEach((f, k) => (sample[`#${k}`] = f));
  let mesh: ReturnType<typeof surfaceNets>;
  try {
    mesh = surfaceNets(fields.sdf, { normals: false, sample });
  } finally {
    // Made for this call and not handed on: freed now, not when JavaScript collects them (`SparseField.free`).
    fields.sdf.free();
    for (const f of fields.channels) f.free();
  }
  const out = geometryFromMesh({ positions: mesh.positions, indices: mesh.indices, attrs: {} });
  let k = 0;
  for (const [name, a] of carried) {
    const o = out.add("point", name, { storage: "f32", size: a.size, meaning: a.meaning, origin: a.origin, anonymous: a.anonymous });
    for (let c = 0; c < a.size; c++, k++) {
      const values = mesh.attrs[`#${k}`]!.data;
      for (let p = 0; p < out.pointCount; p++) o.data[p * a.size + c] = values[p]!;
    }
  }
  return out;
}

// --- Packed primitives ---------------------------------------------------------

/** Packed primitive `q`'s placement as a column-major 4×4: its `transform` (identity when none), then its anchor point. */
export function packedMatrix(g: Geometry, q: number): number[] {
  const P = g.get("point", "position")!.data;
  const T = g.get("primitive", "transform");
  const t = T && T.size === 9 ? Array.from(T.data.subarray(q * 9, q * 9 + 9)) : IDENTITY3;
  const p = g.pointOf[g.primStart[q]!]! * 3;
  return [t[0]!, t[1]!, t[2]!, 0, t[3]!, t[4]!, t[5]!, 0, t[6]!, t[7]!, t[8]!, 0, P[p]!, P[p + 1]!, P[p + 2]!, 1];
}

/** a · b, both column-major 4×4. */
function times4(a: ArrayLike<number>, b: ArrayLike<number>): number[] {
  const out = new Array<number>(16);
  for (let c = 0; c < 4; c++)
    for (let r = 0; r < 4; r++) {
      let s = 0;
      for (let k = 0; k < 4; k++) s += a[k * 4 + r]! * b[c * 4 + k]!;
      out[c * 4 + r] = s;
    }
  return out;
}

const isPacked = (g: Geometry, q: number) => g.primKind[q] === 3;
const hasPacked = (g: Geometry) => g.primKind.includes(3);

/**
 * One packed primitive per point of `points`, each placing `source` (Houdini's Copy to Points with Pack and Instance,
 * Blender's Instance on Points): the points keep their attributes, each primitive gets `instance` 0 and the turn and
 * scale `transform` (the anchor point gives the move). Nothing is copied, so a million instances cost a million
 * points. `realize` gives the copies.
 */
function packAtPoints(source: Geometry, points: Geometry, matrices: number[][]): Geometry {
  const out = keepPrimitives(points, () => false, { keepPoints: true });
  for (const name of [...out.attributes.vertex.keys()]) out.remove("vertex", name);
  for (const name of [...out.attributes.primitive.keys()]) out.remove("primitive", name);
  const n = points.pointCount;
  out.pointOf = Int32Array.from({ length: n }, (_, i) => i);
  out.primStart = Int32Array.from({ length: n + 1 }, (_, i) => i);
  out.primKind = new Uint8Array(n).fill(3);
  out.primClosed = new Uint8Array(n);
  out.packed = [source];
  out.add("primitive", "instance");
  const T = out.add("primitive", "transform");
  matrices.forEach((m, i) => T.data.set([m[0]!, m[1]!, m[2]!, m[4]!, m[5]!, m[6]!, m[8]!, m[9]!, m[10]!], i * 9));
  return out;
}

/**
 * Every packed primitive made into the geometry it places (Houdini's Unpack, Blender's Realize Instances), nested ones
 * too: the source moved by the primitive's placement (`transform`, attributes following their meaning), then joined
 * with the rest by `merge`. A packed primitive's own primitive attributes (other than `instance` and `transform`) go
 * onto every primitive it makes that has none of that name, so a colour or a name given to an instance reaches its
 * faces. The anchor points go; free points and volumes stay. A placed geometry holding volumes realizes only where it was made (an identity
 * placement): `transform` refuses to move a field.
 */
export function realize(g: Geometry): Geometry {
  if (!hasPacked(g)) return g;
  const parts: Geometry[] = [];
  // Everything but the packed primitives and their anchors: other primitives, volumes and free points.
  const anchorOnly = new Uint8Array(g.pointCount);
  for (let q = 0; q < g.primitiveCount; q++) if (isPacked(g, q)) for (const p of g.primitivePoints(q)) anchorOnly[p] = 1;
  for (let q = 0; q < g.primitiveCount; q++) if (!isPacked(g, q)) for (const p of g.primitivePoints(q)) anchorOnly[p] = 0;
  const rb = new Rebuild(g);
  const map = new Int32Array(g.pointCount).fill(-1);
  for (let p = 0; p < g.pointCount; p++) if (!anchorOnly[p]) map[p] = rb.point(p);
  for (let q = 0; q < g.primitiveCount; q++) {
    if (isPacked(g, q)) continue;
    for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) rb.vertex(map[g.pointOf[v]!]!, v);
    rb.primitive(q);
  }
  const rest = rb.finish();
  if (rest.pointCount > 0 || rest.primitiveCount > 0) parts.push(rest);
  const instance = g.get("primitive", "instance")!;
  const realized = new Map<number, Geometry>();
  const carried = [...g.attributes.primitive].filter(([name]) => name !== "instance" && name !== "transform");
  for (let q = 0; q < g.primitiveCount; q++) {
    if (!isPacked(g, q)) continue;
    const k = instance.data[q]!;
    let source = realized.get(k);
    if (!source) realized.set(k, (source = realize(g.packed[k]!)));
    const copy = transform(source, packedMatrix(g, q));
    for (const [name, a] of carried) {
      if (copy.get("primitive", name)) continue;
      const o = copy.add("primitive", name, { storage: a.storage, size: a.size, meaning: a.meaning, origin: a.origin, group: a.group, anonymous: a.anonymous });
      if (a.strings) o.strings = a.strings.slice();
      for (let p = 0; p < copy.primitiveCount; p++) for (let c = 0; c < a.size; c++) o.data[p * a.size + c] = a.data[q * a.size + c]!;
    }
    parts.push(copy);
  }
  return parts.length === 1 ? parts[0]! : merge(parts);
}

/** What to draw instanced: a geometry with no packed primitives, and where each of its instances stands. */
export interface InstanceGroup {
  /** Draw once (`threeFromGeometry`), then at each matrix. */
  geometry: Geometry;
  /** Column-major 4×4s, sixteen numbers an instance, in the geometry's own space (three.js's `InstancedMesh.setMatrixAt`). */
  matrices: Float32Array;
}

const drawable = new WeakMap<Geometry, Geometry>();

/**
 * The packed primitives as instanced draws, one group per geometry placed, nested packing flattened (an instance
 * of an instance is drawn at both placements composed). The geometry's own polygons are not here; draw them as usual
 * (`threeFromGeometry` leaves packed primitives out). An instance whose placement mirrors (a negative scale) can't have
 * its winding turned in one instanced draw, so it shows inside out there; `realize` turns it, as `transform` does.
 */
export function instancesOf(g: Geometry): InstanceGroup[] {
  const groups = new Map<Geometry, number[]>();
  const walk = (geo: Geometry, parent: number[] | null) => {
    const instance = geo.get("primitive", "instance");
    if (!instance) return;
    for (let q = 0; q < geo.primitiveCount; q++) {
      if (!isPacked(geo, q)) continue;
      const source = geo.packed[instance.data[q]!];
      if (!source) continue;
      const m = parent ? times4(parent, packedMatrix(geo, q)) : packedMatrix(geo, q);
      let own = drawable.get(source);
      if (!own) drawable.set(source, (own = hasPacked(source) ? keepPrimitives(source, (k) => !isPacked(source, k)) : source));
      if (own.primitiveCount > 0) {
        let list = groups.get(own);
        if (!list) groups.set(own, (list = []));
        list.push(...m);
      }
      if (hasPacked(source)) walk(source, m);
    }
  };
  walk(g, null);
  return [...groups].map(([geometry, list]) => ({ geometry, matrices: Float32Array.from(list) }));
}

