// Operators that read a volume (a field on a wire: `Geometry.volumes`): sampling it into
// attributes, settling points onto its surface, dropping points onto it along a direction, occlusion from it, and
// attributes carried from the nearest points of another geometry, optionally found through the field.

import { type SparseField, settle } from "./field.ts";
import { Geometry, volumeOf, volumesOf } from "./geometry.ts";
import { hash } from "./random.ts";
import { PointGrid } from "./scatter.ts";
import { type V3, cross, norm } from "./vec.ts";

/** A field from a geometry's volume of that name (default `field`), or the field itself. */
export function fieldOf(source: Geometry | SparseField, name = "field"): SparseField {
  if (!(source instanceof Geometry)) return source;
  const f = volumeOf(source, name);
  if (!f) throw new Error(`no volume "${name}"`);
  return f;
}

/** The iso the named volume's surface sits at (its primitive `iso`, as `surfaceFromTriangles` writes it), else `fallback`. */
const isoOf = (source: Geometry | SparseField, name: string, fallback: number) =>
  (source instanceof Geometry ? volumesOf(source).find((v) => v.name === name)?.iso : undefined) ?? fallback;

const positionsOf = (g: Geometry, what: string) => {
  const P = g.get("point", "position");
  if (!P) throw new Error(`${what}: no point positions`);
  return P.data as Float32Array;
};

export interface SampleVolumeOptions {
  /** The volume's name on a source geometry. Default `field`. */
  volume?: string;
  /** The point attribute written. Default the volume's name. */
  attribute?: string;
  /** Also write the field's gradient (its normal there) to this point attribute. */
  gradient?: string;
  /** Read this far out along each point's `normal`. Default 0. */
  offset?: number;
}

/** Each point's value in a field (Houdini's Volume Sample, Blender's Sample Grid), and optionally its gradient. */
export function sampleVolume(g: Geometry, source: Geometry | SparseField, options: SampleVolumeOptions = {}): Geometry {
  const f = fieldOf(source, options.volume);
  const P = positionsOf(g, "sampleVolume");
  const N = options.offset ? g.get("point", "normal")?.data : undefined;
  if (options.offset && !N) throw new Error("sampleVolume: an offset needs point normals");
  const o = options.offset ?? 0;
  const out = g.derive();
  const a = out.add("point", options.attribute ?? options.volume ?? "field");
  const grad = options.gradient ? out.add("point", options.gradient, { size: 3, meaning: "normal" }) : undefined;
  for (let p = 0; p < g.pointCount; p++) {
    const x = P[p * 3]! + (N ? N[p * 3]! * o : 0), y = P[p * 3 + 1]! + (N ? N[p * 3 + 1]! * o : 0), z = P[p * 3 + 2]! + (N ? N[p * 3 + 2]! * o : 0);
    a.data[p] = f.sample(x, y, z);
    if (grad) grad.data.set(f.gradient(x, y, z), p * 3);
  }
  return out;
}

export interface SettlePointsOptions {
  volume?: string;
  /** The surface settled onto. Default the volume's own `iso`, else 0. */
  iso?: number;
  /**
   * First nudge each point sideways (across its `normal`) by up to this share of a voxel, by chance, so paths over the
   * points stop running along the grid's rows (as Townscaper does). Default 0.
   */
  jitter?: number;
  seed?: number;
  /** Newton steps down the gradient. Default 3. */
  steps?: number;
}

/**
 * Points stepped onto a field's surface down its gradient (geo `settle`), first nudged sideways when `jitter` is given:
 * what `surfaceFromTriangles` does to its own skin, for any mesh made from a field (Surface Nets' rows show through
 * otherwise). Normals are kept as they were. A field can't hold two faces closer than about a voxel (a panel 2.4 cm in
 * front of a wall, at 5 cm, leaves a hollow behind the panel): to land on the faces themselves, follow with
 * `projectOntoSurface`.
 */
export function settlePoints(g: Geometry, source: Geometry | SparseField, options: SettlePointsOptions = {}): Geometry {
  const f = fieldOf(source, options.volume);
  const iso = options.iso ?? isoOf(source, options.volume ?? "field", 0);
  const jitter = options.jitter ?? 0;
  const seed = Math.round(options.seed ?? 1);
  const steps = options.steps ?? 3;
  const vs = f.voxel;
  const out = g.derive();
  if (!out.get("point", "position")) return out;
  const pos = out.write("point", "position").data as Float32Array;
  const N = jitter > 0 ? out.get("point", "normal")?.data : undefined;
  if (jitter > 0 && !N) throw new Error("settlePoints: a jitter needs point normals");
  for (let v = 0; v < out.pointCount; v++) {
    let q: V3 = [pos[v * 3]!, pos[v * 3 + 1]!, pos[v * 3 + 2]!];
    if (N) {
      const nv: V3 = [N[v * 3]!, N[v * 3 + 1]!, N[v * 3 + 2]!];
      const a: V3 = Math.abs(nv[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0];
      const t1 = norm(cross(a, nv));
      const t2 = cross(nv, t1);
      const j1 = (hash(v, seed + 301) - 0.5) * jitter * vs;
      const j2 = (hash(v, seed + 303) - 0.5) * jitter * vs;
      q = [q[0] + t1[0] * j1 + t2[0] * j2, q[1] + t1[1] * j1 + t2[1] * j2, q[2] + t1[2] * j1 + t2[2] * j2];
    }
    pos.set(settle(f, q, iso, steps), v * 3);
  }
  return out;
}

export interface ProjectOntoVolumeOptions {
  volume?: string;
  /** The direction each point is dropped along, against it: a point attribute. Default `normal`. */
  direction?: string;
  /** The march starts this far out along the direction. Default 0.4. */
  from?: number;
  /** And ends this far (negative: past the point, inside). Default −0.02. */
  to?: number;
  /** Its step. Default 0.005. */
  step?: number;
  /** Where the field is below this, the point has met it. Default the volume's own `iso`, else 0. */
  iso?: number;
  /**
   * Where a point meets nothing on its march: settled onto this field instead (geo `settle`, at `iso`, default 0), and
   * offset all the same: nodules that miss a mass fall back to the world's own surface so. Default: left where it was.
   */
  miss?: { field: Geometry | SparseField; volume?: string; iso?: number; steps?: number };
  /** Then moved this far along the direction (negative: sunk in); a number, or a point attribute times `offsetScale`. */
  offset?: number | string;
  offsetScale?: number;
  /** The point group marking the points that met the field (`miss` says what becomes of the others). Default `hit`. */
  hitGroup?: string;
}

/**
 * Points dropped onto a field from above (Houdini's Ray onto a volume): each marched from `from` out along its direction
 * back toward itself and on to `to`, stopping at the first step inside the field, then offset. Nodules, for one: set
 * onto the mass's own skin from above and sunk by a third of their radius, a bag over marbles; those that miss the mass
 * settled onto the world (`miss`) and sunk the same.
 */
export function projectOntoVolume(points: Geometry, source: Geometry | SparseField, options: ProjectOntoVolumeOptions = {}): Geometry {
  const f = fieldOf(source, options.volume);
  const Dn = options.direction ?? "normal";
  const D = points.get("point", Dn);
  if (!D || D.size !== 3) throw new Error(`projectOntoVolume: no point attribute "${Dn}" of three numbers`);
  const from = options.from ?? 0.4, to = options.to ?? -0.02, step = options.step ?? 0.005, iso = options.iso ?? isoOf(source, options.volume ?? "field", 0);
  if (!(step > 0)) throw new Error("projectOntoVolume: the step must be above 0");
  const missField = options.miss ? fieldOf(options.miss.field, options.miss.volume) : undefined;
  const missIso = options.miss?.iso ?? 0;
  const O = typeof options.offset === "string" ? points.get("point", options.offset) : undefined;
  if (typeof options.offset === "string" && !O) throw new Error(`projectOntoVolume: no point attribute "${options.offset}"`);
  const k = options.offsetScale ?? 1;
  const out = points.derive();
  const pos = out.write("point", "position").data as Float32Array;
  const hit = out.add("point", options.hitGroup ?? "hit", { group: true });
  for (let p = 0; p < out.pointCount; p++) {
    const base: V3 = [pos[p * 3]!, pos[p * 3 + 1]!, pos[p * 3 + 2]!];
    const u: V3 = [D.data[p * 3]!, D.data[p * 3 + 1]!, D.data[p * 3 + 2]!];
    let top: V3 | null = null;
    for (let d = from; d >= to; d -= step) {
      const q: V3 = [base[0] + u[0] * d, base[1] + u[1] * d, base[2] + u[2] * d];
      if (f.sample(q[0], q[1], q[2]) < iso) {
        top = q;
        break;
      }
    }
    if (!top) {
      if (!missField) continue;
      top = settle(missField, base, missIso, options.miss!.steps ?? 4);
    } else hit.data[p] = 1;
    const o = O ? O.data[p * O.size]! * k : typeof options.offset === "number" ? options.offset : 0;
    pos.set([top[0] + u[0] * o, top[1] + u[1] * o, top[2] + u[2] * o], p * 3);
  }
  return out;
}

export interface VolumeOcclusionOptions {
  volume?: string;
  /** Where along the normal the field is read, and each reading's weight. Default 8, 16 and 30 mm. */
  samples?: readonly (readonly [distance: number, weight: number])[];
  /** The point attribute written. Default `occlusion`. */
  attribute?: string;
}

/**
 * How shut in each point is, from a distance field (distance-field ambient occlusion): the field read a little way out
 * along the normal, against how far out that is; 0 on a crest or a flat, more in a fold. A shading might use
 * `max(0.35, 1 − 1.4 × occlusion)`. The field is the surface's own (its distance from itself).
 */
export function volumeOcclusion(g: Geometry, source: Geometry | SparseField, options: VolumeOcclusionOptions = {}): Geometry {
  const f = fieldOf(source, options.volume);
  const samples = options.samples ?? [[0.008, 0.5], [0.016, 0.3], [0.03, 0.2]];
  const P = positionsOf(g, "volumeOcclusion");
  const N = g.get("point", "normal")?.data;
  if (!N) throw new Error("volumeOcclusion: no point normals");
  const out = g.derive();
  const a = out.add("point", options.attribute ?? "occlusion");
  for (let v = 0; v < g.pointCount; v++) {
    const x = P[v * 3]!, y = P[v * 3 + 1]!, z = P[v * 3 + 2]!, nx = N[v * 3]!, ny = N[v * 3 + 1]!, nz = N[v * 3 + 2]!;
    let occ = 0;
    for (const [d, w] of samples) occ += (w * Math.max(0, d - f.sample(x + nx * d, y + ny * d, z + nz * d))) / d;
    a.data[v] = occ;
  }
  return out;
}

export interface AttributeTransferOptions {
  /** The source's point attributes carried. Default all but `position`. */
  attributes?: readonly string[];
  /** The nearest source point within this distance. Default 0.05. */
  maxDistance?: number;
  /**
   * Where none is that near, the nearest within this distance of the point itself (before settling). Default none.
   */
  fallbackDistance?: number;
  /**
   * Blend the `k` nearest within `maxDistance`, each weighted by the inverse of its distance (numbers only, normals and
   * quaternions normalised; whole numbers, groups, strings and skin weights take the nearest's). Default 1.
   */
  k?: number;
  /**
   * First step each point onto this field's surface (geo `settle`), and look for the nearest from there: a point under a
   * thin wall finds the face it lies against, not the far face that happens to be closer. A field, or the source's own
   * volume by name (`true`: its `field`).
   */
  settle?: true | string | SparseField;
  /** The surface settled onto. Default the volume's own `iso`, else 0. */
  iso?: number;
  /** Settling steps. Default 3. */
  steps?: number;
  /** The value a point with no source point near takes in a number attribute, every component (whole numbers, groups and strings take 0). Default 0. */
  missing?: number;
  /**
   * Look up once per cell of this size: every target point in a cell takes what the first one there found (2 cm suits
   * a dense body over a sparse skin whose neighbouring points share their nearest). Default none.
   */
  cell?: number;
}

/**
 * Point attributes carried onto `target`'s points from the nearest points of `source` (Houdini's Attribute Transfer,
 * Blender's Sample Nearest), optionally through a field: each point first settled onto the source's surface, so it
 * takes its value from the side of a thin wall it lies on. A growth keeps its body on the side it grew on by carrying
 * the skin's distance from the growth onto the body and clipping where it passes a limit.

 */
export function attributeTransfer(target: Geometry, source: Geometry, options: AttributeTransferOptions = {}): Geometry {
  const SP = positionsOf(source, "attributeTransfer");
  const TP = positionsOf(target, "attributeTransfer");
  const names = options.attributes ?? [...source.attributes.point.keys()].filter((n) => n !== "position");
  const maxD = options.maxDistance ?? 0.05;
  const fallback = options.fallbackDistance ?? 0;
  const k = Math.max(1, Math.round(options.k ?? 1));
  const field = options.settle === undefined ? undefined : options.settle === true ? fieldOf(source) : typeof options.settle === "string" ? fieldOf(source, options.settle) : options.settle;
  const iso = options.iso ?? (typeof options.settle === "object" ? 0 : isoOf(source, options.settle === true ? "field" : options.settle ?? "field", 0));
  const steps = options.steps ?? 3;
  const missing = options.missing ?? 0;
  const grid = new PointGrid(SP, Math.max(maxD, fallback / 4, 1e-6), Array.from({ length: source.pointCount }, (_, i) => i));
  const out = target.derive();
  const attrs = names.map((n) => {
    const a = source.get("point", n);
    if (!a) throw new Error(`attributeTransfer: no point attribute "${n}" on the source`);
    const o = out.add("point", n, { storage: a.storage, size: a.size, meaning: a.meaning, origin: a.origin, group: a.group, anonymous: a.anonymous });
    if (a.strings) o.strings = a.strings.slice();
    return [a, o] as const;
  });
  // Skin weights stay with the bones of the point they come from (`skinIndex` takes the nearest's).
  const skinWeight = source.get("point", "skinIndex") ? source.get("point", "skinWeight") : undefined;
  let near: { i: number; d: number }[] = [];
  const cell = options.cell && options.cell > 0 ? options.cell : 0;
  const cache = new Map<string, { i: number; d: number }[]>();
  for (let p = 0; p < target.pointCount; p++) {
    const x = TP[p * 3]!, y = TP[p * 3 + 1]!, z = TP[p * 3 + 2]!;
    const key = cell ? `${Math.floor(x / cell)},${Math.floor(y / cell)},${Math.floor(z / cell)}` : "";
    const cached = cell ? cache.get(key) : undefined;
    near = [];
    if (cached) near = cached;
    else if (k === 1) {
      const q: V3 = field ? settle(field, [x, y, z], iso, steps) : [x, y, z];
      let s = grid.nearest(q[0], q[1], q[2], maxD);
      if (s < 0 && fallback > 0) s = grid.nearest(x, y, z, fallback);
      if (s >= 0) near.push({ i: s, d: 0 });
    } else {
      const q: V3 = field ? settle(field, [x, y, z], iso, steps) : [x, y, z];
      grid.near(q[0], q[1], q[2], maxD, (i, d) => void near.push({ i, d }));
      if (!near.length && fallback > 0) {
        const s = grid.nearest(x, y, z, fallback);
        if (s >= 0) near.push({ i: s, d: 0 });
      }
      near.sort((a, b) => a.d - b.d);
      near.length = Math.min(near.length, k);
    }
    if (cell && !cached) cache.set(key, near);
    for (const [a, o] of attrs) {
      const n = a.size;
      if (!near.length) {
        if (!a.strings) o.data.fill(a.storage === "f32" ? missing : 0, p * n, p * n + n);
        continue;
      }
      if (near.length === 1 || a.storage !== "f32" || a.group || a === skinWeight) {
        for (let c = 0; c < n; c++) o.data[p * n + c] = a.data[near[0]!.i * n + c]!;
        continue;
      }
      // A point on a source point takes it exactly; otherwise inverse-distance weights.
      if (near[0]!.d < 1e-9) {
        for (let c = 0; c < n; c++) o.data[p * n + c] = a.data[near[0]!.i * n + c]!;
        continue;
      }
      let wsum = 0;
      const acc = new Float64Array(n);
      const head = near[0]!.i;
      for (const { i, d } of near) {
        const w = 1 / d;
        wsum += w;
        // A quaternion and its negative are one turn: each taken on the nearest's side.
        let sg = 1;
        if (a.meaning === "quaternion") {
          let dq = 0;
          for (let c = 0; c < n; c++) dq += a.data[i * n + c]! * a.data[head * n + c]!;
          if (dq < 0) sg = -1;
        }
        for (let c = 0; c < n; c++) acc[c] = acc[c]! + a.data[i * n + c]! * w * sg;
      }
      for (let c = 0; c < n; c++) acc[c] = acc[c]! / wsum;
      if (a.meaning === "normal" || a.meaning === "quaternion") {
        const l = Math.hypot(...acc);
        // Normals that cancel out: the nearest's.
        for (let c = 0; c < n; c++) acc[c] = l > 1e-12 ? acc[c]! / l : a.data[head * n + c]!;
      }
      for (let c = 0; c < n; c++) o.data[p * n + c] = acc[c]!;
    }
  }
  return out;
}
