// Growth over surfaces, as operators on `Geometry`: the stages of growing tendrils over a room (a skin over the world, a
// distance over it, picked ends, a branching network, its radii, a skin round the network), each one operator, so an
// editor can build a growth as a graph of them. The defaults are those of a growth at room scale.

import { geometryFromMesh } from "./convert.ts";
import { type Shape, type SparseField, capsule, carrying, flatCapsule, settle, shapesFields, signByFlood, sphere, trianglesField } from "./field.ts";
import { Geometry, group, select } from "./geometry.ts";
import { chainsOf, flowOf, growNetwork, shortestPaths } from "./graph.ts";
import { neighbourRings } from "./connectivity.ts";
import { hash } from "./random.ts";
import { poissonPick } from "./scatter.ts";
import { surfaceNets } from "./surface.ts";
import { type Box3, type V3, cross, norm } from "./vec.ts";

/** A geometry's polygons as a triangle soup (nine numbers a triangle), fanned from each polygon's first corner. */
export function triangleSoup(g: Geometry): Float32Array {
  const P = g.get("point", "position")?.data;
  const out: number[] = [];
  if (!P) return new Float32Array();
  for (let q = 0; q < g.primitiveCount; q++) {
    if (g.kindOf(q) !== "polygon") continue;
    const s = g.primStart[q]!;
    for (let v = s + 1; v + 1 < g.primStart[q + 1]!; v++)
      for (const w of [s, v, v + 1]) {
        const p = g.pointOf[w]! * 3;
        out.push(P[p]!, P[p + 1]!, P[p + 2]!);
      }
  }
  return Float32Array.from(out);
}

export interface SurfaceFromTrianglesOptions {
  /** The grid's spacing. Default 0.05 (5 cm). */
  voxel?: number;
  /** Voxels of exact distance either side. Default 4. */
  band?: number;
  /** How far off the triangles the skin stands. Default three quarters of a voxel. */
  iso?: number;
  /** Points known to be in the open (where a camera stands): the air floods from them and from the box's open faces. */
  air?: V3[];
  /** Only this box is read. Default the triangles' bounds grown by the band. */
  clip?: Box3;
  /**
   * Each point nudged sideways along the skin by up to this share of a voxel, then set back on it, so paths over it
   * stop running along the grid's rows (as Townscaper does). Default 0 (none); 0.66 hides the rows well.
   */
  jitter?: number;
  /** Seeds the jitter. Default 1. */
  seed?: number;
  /** How far out along the normal the crease is read, in voxels. Default 3. */
  creaseReach?: number;
}

/**
 * One even, closed skin over every mesh in `world` (Houdini's VDB from Polygons then Convert VDB, Blender's Mesh to
 * Volume then Volume to Mesh): the triangles' unsigned distance in a narrow band, signed by flooding the air (so the
 * insides of solids drop out), its surface at `iso` by Surface Nets. Small gaps are joined, thin parts closed. Each
 * point has its `normal` and a `crease`, 0 on a flat face to 1 deep in a concave corner or seam, read from the field a
 * little way out along the normal (what a growth seeks). The field comes with it as a volume primitive called
 * `field` (`volumeOf(g, "field")`), its surface at the volume's `iso`, for the operators that walk, settle
 * or scatter on it.
 */
export function surfaceFromTriangles(world: Geometry, options: SurfaceFromTrianglesOptions = {}): Geometry {
  const vs = options.voxel ?? 0.05;
  const band = options.band ?? 4;
  const iso = options.iso ?? vs * 0.75;
  const tris = triangleSoup(world);
  let region = options.clip;
  if (!region) {
    const min: V3 = [Infinity, Infinity, Infinity];
    const max: V3 = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < tris.length; i += 3)
      for (let k = 0; k < 3; k++) (min[k] = Math.min(min[k]!, tris[i + k]!)), (max[k] = Math.max(max[k]!, tris[i + k]!));
    const m = band * vs;
    region = { min: [min[0] - m, min[1] - m, min[2] - m], max: [max[0] + m, max[1] + m, max[2] + m] };
  }
  const field = trianglesField(tris, { voxel: vs, band, clip: region });
  // Handed on with the skin; freed here only if the skin can't be made (most often for want of WebAssembly memory).
  try {
    signByFlood(field, iso, region, options.air ?? []);
    const surf = surfaceNets(field, { iso });
    const n = surf.positions.length / 3;
    const pos = surf.positions;
    const nrm = surf.normals!;
    const jitter = options.jitter ?? 0;
    if (jitter > 0) {
      const seed = Math.round(options.seed ?? 1);
      for (let v = 0; v < n; v++) {
        const nv: V3 = [nrm[v * 3]!, nrm[v * 3 + 1]!, nrm[v * 3 + 2]!];
        const a: V3 = Math.abs(nv[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0];
        const t1 = norm(cross(a, nv));
        const t2 = cross(nv, t1);
        const j1 = (hash(v, seed + 301) - 0.5) * jitter * vs;
        const j2 = (hash(v, seed + 303) - 0.5) * jitter * vs;
        const q = settle(field, [pos[v * 3]! + t1[0] * j1 + t2[0] * j2, pos[v * 3 + 1]! + t1[1] * j1 + t2[1] * j2, pos[v * 3 + 2]! + t1[2] * j1 + t2[2] * j2], iso, 3);
        pos.set(q, v * 3);
      }
    }
    const crease = new Float32Array(n);
    const d = (options.creaseReach ?? 3) * vs;
    for (let v = 0; v < n; v++) {
      const out = field.sample(pos[v * 3]! + nrm[v * 3]! * d, pos[v * 3 + 1]! + nrm[v * 3 + 1]! * d, pos[v * 3 + 2]! + nrm[v * 3 + 2]! * d);
      crease[v] = Math.max(0, Math.min(1, 1 - (out - iso) / d));
    }
    const g = geometryFromMesh({ positions: pos, indices: surf.indices, normals: nrm, attrs: { crease: { size: 1, data: crease } } });
    g.addVolume("field", field, iso);
    return g;
  } catch (error) {
    field.free();
    throw error;
  }
}

export type { SparseField };

export interface GeodesicOptions {
  /** Where distance is 0: a point group's pattern (`select`'s), or point numbers. */
  from: string | readonly number[];
  /** Stop past this distance: the first points reached beyond it hold distances over it, those further Infinity. Default no limit. */
  maxDist?: number;
  /**
   * How far each point sees: 1 its neighbours along the edges, 2 their neighbours too, so paths can head
   * almost any way instead of along the grid's few directions. Default 2.
   */
  rings?: number;
  /** A point attribute scaling each step (a cost: 2 costs twice as much to cross). Default none. */
  cost?: string;
  /** The attribute written. Default `distance`. */
  attribute?: string;
  /**
   * Where each source starts counting from (a head start when negative: a source's points started at minus their rim's
   * radius count from its rim): a point attribute read at each source, or numbers, one a source in the order of `from` (a
   * group's sources in point order). Default 0.
   */
  start?: string | readonly number[];
}

/**
 * Distance over the surface from the nearest of several sources, never through space (Houdini's Find Shortest Path or
 * geodesic distance, Blender's Shortest Edge Paths), by Dijkstra over the edges and, with `rings` 2, the second ring.
 * Writes point attributes `distance` (Infinity where unreached) and `nearest` (the source point each was reached from,
 * −1 if none; `<attribute>Nearest` when the distance is named otherwise).
 */
export function geodesicDistance(g: Geometry, options: GeodesicOptions): Geometry {
  const sources = typeof options.from === "string" ? [...select(g, "point", options.from).entries()].filter(([, m]) => m).map(([p]) => p) : [...options.from];
  const graph = neighbourRings(g, options.rings ?? 2);
  const P = g.get("point", "position")!.data as Float32Array;
  const cost = options.cost ? g.get("point", options.cost) : undefined;
  if (options.cost && !cost) throw new Error(`geodesicDistance: no point attribute "${options.cost}"`);
  let start: number[] | undefined;
  if (typeof options.start === "string") {
    const S = g.get("point", options.start);
    if (!S) throw new Error(`geodesicDistance: no point attribute "${options.start}"`);
    start = sources.map((p) => S.data[p * S.size]!);
  } else if (options.start) {
    if (options.start.length !== sources.length) throw new Error(`geodesicDistance: ${options.start.length} starts for ${sources.length} sources`);
    start = [...options.start];
  }
  const paths = shortestPaths(graph, P, sources, { maxDist: options.maxDist, cost: cost ? Float32Array.from(cost.data) : undefined, start });
  const out = g.derive();
  out.add("point", options.attribute ?? "distance").data.set(paths.dist);
  const name = options.attribute ?? "distance";
  out.add("point", name === "distance" ? "nearest" : `${name}Nearest`, { storage: "i32" }).data.set(paths.source);
  return out;
}


export interface PickPointsOptions {
  /** The group written. */
  group: string;
  /** Which points may be picked: a pattern (`select`'s). Default every point. */
  from?: string;
  /** No two picked closer than this. */
  spacing: number;
  /** A point attribute (0–1) giving a candidate's chance of being tried early: likelier ones win the space. */
  weight?: string;
  /** At most this many. */
  max?: number;
  /** Default 1. */
  seed?: number;
}

/**
 * Points picked no closer than `spacing` (Poisson-disk thinning, `poissonPick`), as a point group: a growth's ends, the
 * lumps on its source, a scatter of blobs. Points already in a group of that name are replaced.
 */
export function pickPoints(g: Geometry, options: PickPointsOptions): Geometry {
  const mask = options.from ? select(g, "point", options.from) : new Uint8Array(g.pointCount).fill(1);
  const candidates: number[] = [];
  for (let p = 0; p < g.pointCount; p++) if (mask[p]) candidates.push(p);
  const W = options.weight ? g.get("point", options.weight) : undefined;
  if (options.weight && !W) throw new Error(`pickPoints: no point attribute "${options.weight}"`);
  const picked = poissonPick(g.get("point", "position")!.data, candidates, {
    spacing: options.spacing,
    seed: Math.round(options.seed ?? 1),
    max: options.max,
    weight: W ? (i) => W.data[i * W.size]! : undefined,
  });
  const out = g.derive();
  const o = out.add("point", options.group, { group: true });
  for (const p of picked) o.data[p] = 1;
  return out;
}

export interface GrowNetworkOptions {
  /** Where it grows from: a point group's pattern, or point numbers. */
  roots: string | readonly number[];
  /** What it grows to: a point group's pattern, or point numbers. */
  targets: string | readonly number[];
  /** A point attribute scaling each step's cost (Infinity: never crossed). Default none (length alone). */
  cost?: string;
  /** How freely a branch joins what has grown, 0–1 (`growNetwork`): 1 rides trunks, 0 fans out. Default 1. */
  share?: number;
  /** Neighbours seen: 1 the edges, 2 the second ring too. Default 2. */
  rings?: number;
  /**
   * Names for a second network beside a first (capillaries beside tendrils): attributes `${prefix}Flow` and so on, the
   * curves in group `${prefix}Network`. Default none: `flow`, `along`, `beyond`, `parent`, `order`, group `network`.
   */
  prefix?: string;
}

/**
 * A branching network grown over the surface from roots out to targets, each joining what has grown where cheapest
 * (`growNetwork`: trunks form and fork late), as polylines over the surface's own points, one a run between forks,
 * root-side first, in the primitive group `network`. Point attributes: `parent` (the point it hangs off, −1 a root, −2
 * not grown), `along` (its distance from its root along the network: its age; Infinity off it), `flow` (how many tips
 * lie beyond: the pipe model's thickness), `beyond` (the longest way on to a tip), `order` (when it joined, −1 off it);
 * detail `maxAlong`.
 */
export function growNetworkOn(g: Geometry, options: GrowNetworkOptions): Geometry {
  const name = (base: string) => (options.prefix ? options.prefix + base[0]!.toUpperCase() + base.slice(1) : base);
  const pointsOf = (from: string | readonly number[]) =>
    typeof from === "string" ? [...select(g, "point", from).entries()].filter(([, m]) => m).map(([p]) => p) : [...from];
  const graph = neighbourRings(g, options.rings ?? 2);
  const P = g.get("point", "position")!.data as Float32Array;
  const C = options.cost ? g.get("point", options.cost) : undefined;
  if (options.cost && !C) throw new Error(`growNetworkOn: no point attribute "${options.cost}"`);
  const n = g.pointCount;
  const net = growNetwork(graph, P, pointsOf(options.roots), pointsOf(options.targets), { cost: C ? Float32Array.from(C.data) : undefined, share: options.share ?? 1 });
  const flow = flowOf(net, n);
  const beyond = new Float32Array(n);
  for (let i = net.members.length - 1; i >= 0; i--) {
    const v = net.members[i]!;
    const par = net.parent[v]!;
    if (par >= 0) beyond[par] = Math.max(beyond[par]!, beyond[v]! + Math.max(0, net.along[v]! - net.along[par]!));
  }
  let maxAlong = 0;
  for (const v of net.members) maxAlong = Math.max(maxAlong, net.along[v]!);
  const out = g.derive();
  out.add("point", name("parent"), { storage: "i32" }).data.set(net.parent);
  out.add("point", name("along")).data.set(net.along);
  out.add("point", name("flow")).data.set(flow);
  out.add("point", name("beyond")).data.set(beyond);
  const order = out.add("point", name("order"), { storage: "i32" });
  order.data.fill(-1);
  net.members.forEach((v, i) => (order.data[v] = i));
  out.add("detail", name("maxAlong")).data[0] = maxAlong;
  const runs = chainsOf(net, n);
  const first = out.primitiveCount;
  if (runs.length) out.addPrimitives("polyline", runs, false);
  const grp = group(out, "primitive", name("network"));
  for (let q = first; q < out.primitiveCount; q++) grp.data[q] = 1;
  return out;
}

export interface NetworkRadiusOptions {
  /** Scales the tip and the most a branch reaches. Default 1. */
  thickness?: number;
  /** As `growNetworkOn`'s, to read a second network. */
  prefix?: string;
  /** The attribute written. Default `radius`. */
  attribute?: string;
}

/**
 * Each network point's radius, sized as tendrils are: at least as thick as the tips it carries (the pipe
 * model, flow^(1/2.1)) and as the length it still feeds, swollen where it leaves its root, between a tip of 8.5 mm and
 * at most 4.5 cm (times `thickness`). 0 off the network.
 */
export function networkRadius(g: Geometry, options: NetworkRadiusOptions = {}): Geometry {
  const name = (base: string) => (options.prefix ? options.prefix + base[0]!.toUpperCase() + base.slice(1) : base);
  const [flow, along, beyond, parent] = ["flow", "along", "beyond", "parent"].map((a) => {
    const at = g.get("point", name(a));
    if (!at) throw new Error(`networkRadius: no point attribute "${name(a)}" (grow the network first)`);
    return at.data;
  });
  const thick = options.thickness ?? 1;
  const rTip = 0.0085 * thick;
  const rMax = 0.045 * thick;
  const out = g.derive();
  const r = out.add("point", options.attribute ?? "radius");
  for (let v = 0; v < g.pointCount; v++) {
    if (parent![v]! === -2) continue;
    const ahead = beyond![v]!;
    const byLength = rTip + 0.038 * thick * (ahead / (ahead + 0.6));
    const byFlow = rTip * Math.pow(Math.max(1, flow![v]!), 1 / 2.1);
    r.data[v] = Math.min(rMax, Math.max(byLength, byFlow) * (1 + 0.45 * Math.exp(-along![v]! / 0.35)));
  }
  return out;
}

export interface CurvesToSurfaceOptions {
  /** The polylines drawn: a primitive group's pattern. Default every polyline. */
  curves?: string;
  /** Each point's radius: a point attribute's name, or one number for all. Default `radius`. */
  radius?: string | number;
  /** Every radius times this. Default 1. */
  radiusScale?: number;
  /**
   * Press each capsule flat against the surface it lies on, `flatten` times wider than thick, across the points'
   * `normal` (tendrils on a wall). Default 1 (round).
   */
  flatten?: number;
  /** Lift each point off along its normal by this share of its radius, so a flattened strand lies on its surface. Default 0. */
  lift?: number;
  /** Spheres at a point group's points too, in the same field (a heart's lumps, blobs), sized by `radius`. */
  spheres?: string;
  /** The field's spacing. Default 0.015 (1.5 cm). */
  voxel?: number;
  /** How far shapes melt together. Default 1.3 voxels. */
  melt?: number;
  /** Point attributes (one number each) carried onto the skin, blended where shapes melt (`age`, `blob`…). */
  carry?: string[];
  /**
   * Hands the skin's signed distance field on, as a volume of this name on the result (`true`: `field`), at iso 0, as
   * `surfaceFromTriangles` hands its own on: an occlusion or a settle over the skin then reads it, where rebuilding
   * it from the triangles cost 235 ms on a room-sized skin. The caller frees it (`SparseField.free`)
   * when the geometry is dropped. Default: freed once the skin is cut. The carried channels are freed either way. With
   * no shapes to melt the result is empty and holds no volume. A geometry holding a volume can't be moved by `transform`
   * (a field stays in the space it was made in), so move the curves before, not the skin after.
   */
  keepField?: boolean | string;
}

/**
 * A skin round curves: capsules along each polyline's segments, tapering as its points' radii do, and spheres at a
 * group's points, melted into one smooth field (`shapesFields`) and its surface extracted (`surfaceNets`); the carried
 * attributes ride the field's channels onto the skin's points. Houdini's PolyWire into a VDB, Blender's Curve to Mesh
 * through a volume: tendrils, roots, veins, goo.

 * Runs on the engine's kernels when they are installed.
 */
export function curvesToSurface(g: Geometry, options: CurvesToSurfaceOptions = {}): Geometry {
  const P = g.get("point", "position")!.data;
  const N = g.get("point", "normal")?.data;
  const radiusOf = (() => {
    const scale = options.radiusScale ?? 1;
    if (typeof options.radius === "number") return () => options.radius as number * scale;
    const name = options.radius ?? "radius";
    const R = g.get("point", name);
    if (!R) throw new Error(`curvesToSurface: no point attribute "${name}"`);
    return (p: number) => R.data[p * R.size]! * scale;
  })();
  const carry = (options.carry ?? []).map((name) => {
    const a = g.get("point", name);
    if (!a) throw new Error(`curvesToSurface: no point attribute "${name}"`);
    return a;
  });
  const flat = options.flatten ?? 1;
  const lift = options.lift ?? 0;
  const at = (p: number): V3 => {
    const q: V3 = [P[p * 3]!, P[p * 3 + 1]!, P[p * 3 + 2]!];
    if (!lift || !N) return q;
    const d = radiusOf(p) * lift;
    return [q[0] + N[p * 3]! * d, q[1] + N[p * 3 + 1]! * d, q[2] + N[p * 3 + 2]! * d];
  };
  const values = (p: number, q: number) => carry.map((a) => 0.5 * (a.data[p]! + a.data[q]!));
  const shapes: Shape[] = [];
  const picked = options.curves ? select(g, "primitive", options.curves) : null;
  for (let prim = 0; prim < g.primitiveCount; prim++) {
    if (g.kindOf(prim) !== "polyline" || (picked && !picked[prim])) continue;
    const pts = g.primitivePoints(prim);
    const count = g.primClosed[prim] ? pts.length : pts.length - 1;
    for (let s = 0; s < count; s++) {
      const a = pts[s]!;
      const b = pts[(s + 1) % pts.length]!;
      const n: V3 | null = N && flat > 1 ? norm([N[a * 3]! + N[b * 3]!, N[a * 3 + 1]! + N[b * 3 + 1]!, N[a * 3 + 2]! + N[b * 3 + 2]!]) : null;
      const shape = n ? flatCapsule(at(a), at(b), radiusOf(a), radiusOf(b), n, flat) : capsule(at(a), at(b), radiusOf(a), radiusOf(b));
      shapes.push(carry.length ? carrying(shape, values(a, b)) : shape);
    }
  }
  if (options.spheres) {
    const mask = select(g, "point", options.spheres);
    for (let p = 0; p < g.pointCount; p++) if (mask[p]) shapes.push(carry.length ? carrying(sphere(at(p), radiusOf(p)), values(p, p)) : sphere(at(p), radiusOf(p)));
  }
  if (!shapes.length) return new Geometry();
  const voxel = options.voxel ?? 0.015;
  const fields = shapesFields(shapes, { voxel, band: 2, smooth: options.melt ?? voxel * 1.3, channels: (options.carry ?? []).slice() });
  const keep = options.keepField ? (typeof options.keepField === "string" ? options.keepField : "field") : null;
  // Made for this call: the channels are always freed when it ends, the field too unless it is handed on (and it is
  // freed even then if the call fails), so none waits for JavaScript's collector (`SparseField.free`).
  let handedOn = false;
  try {
    const body = surfaceNets(fields.sdf, { sample: fields.named });
    const out = geometryFromMesh({ positions: body.positions, indices: body.indices, normals: body.normals, attrs: body.attrs });
    for (const a of carry) {
      const name = (options.carry ?? [])[carry.indexOf(a)]!;
      const o = out.get("point", name);
      if (o) Object.assign(o, { meaning: a.meaning });
    }
    if (keep) {
      out.addVolume(keep, fields.sdf, 0);
      handedOn = true;
    }
    return out;
  } finally {
    if (!handedOn) fields.sdf.free();
    for (const f of fields.channels) f.free();
  }
}
