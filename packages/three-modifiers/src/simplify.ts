// Fewer triangles for the same shape, keeping skin weights, colour and every other attribute: each vertex left is one
// of the input's, untouched, so skinIndex and skinWeight stay exact and a colour edge or UV seam keeps its line. Ours,
// in crates/geometry/src/simplify.rs (quadric edge collapses onto a neighbour); Max's ProOptimizer is not matched.
//
// Two ways in: `simplify` takes a three.js geometry, `simplifyArrays` plain arrays (the shape of @open-formats/geo's
// `Mesh`, what `surfaceNets` gives), so a cook in a worker needs no three.js. Both run the same `collapse`.
import { BufferAttribute, BufferGeometry, type TypedArray } from "three";
import { simplifyTriangles } from "../pkg/open_formats_geometry_wasm.js";

export interface SimplifyOptions {
  /** The share of triangles to keep (0.5 by default), unless `triangles` is given. */
  ratio?: number;
  /** How many triangles to come down to. */
  triangles?: number;
  /**
   * The most a collapse may move the surface, as a share of the mesh's largest extent (0.01 by default): it stops there
   * even short of the count. Attribute differences count against it too, scaled by `weights`, so an attribute that
   * changes from vertex to vertex (a speckle, noise baked into a colour) can stop it long before the count: weigh such
   * an attribute 0 (each vertex left keeps its own value all the same). A large error (1) reaches the count whatever it
   * costs, for a far level of detail.
   */
  error?: number;
  /** Keep open borders where they are, for a piece that meets another there (false by default). */
  lockBorder?: boolean;
  /**
   * How much a difference in each attribute counts, by name, against `error`: at 1, a difference of 0.01 costs as much
   * as moving the surface 1%. `skin` stands for the skin weights, compared bone by bone. Defaults: normal 0.02, uv 0.5,
   * color 1, alpha 1, skin 1, any other attribute 0 (an id, a phase or a random per feature differs from its neighbours
   * and would use the error up, silently: a body can stall at two thirds of its triangles on them; name one to

   * count it). 0 leaves an attribute out of the reckoning (each vertex left keeps its own value, and vertices that
   * differ in it at one position stay apart all the same). Normals count little by default: a coarse piece turns its normal by degrees from one vertex to
   * the next, and the vertices keep their normals; a collapse that would turn a face more than 75 degrees from a
   * corner's own normal is refused instead.
   */
  weights?: Record<string, number>;
}

const DEFAULT_WEIGHTS: Record<string, number> = { normal: 0.02, uv: 0.5, uv1: 0.5, uv2: 0.5, uv3: 0.5, color: 1, alpha: 1, skin: 1 };
// A weight of 0 still keeps the attribute in each vertex's row, too faint to cost anything, so vertices that differ in
// it are never taken for one.
const FAINT = 1e-6;

/** One attribute as the collapse reads it: `size` numbers a vertex, read by `get(vertex, component)`. */
interface Column {
  name: string;
  size: number;
  get(vertex: number, component: number): number;
}

interface Collapsed {
  /** The input vertices still used, in their first use's order. */
  used: number[];
  /** The triangles' corners over `used` (positions in it), each group's triangles one run. */
  corners: Uint32Array;
  /** Each triangle left, which input triangle it was. */
  triangleOf: Uint32Array;
  /** The runs of groups (1-based group, first triangle, count). */
  runs: [number, number, number][];
  error: number;
}

/** The collapse both ways in share: each vertex's weighted row, the engine's simplification, its answer unpacked. */
function collapse(positions: Float32Array, count: number, columns: Column[], skin: { index: Column; weight: Column } | null, indices: Uint32Array, groupOf: Uint32Array | null, options: SimplifyOptions): Collapsed {
  const weightOf = (name: string) => options.weights?.[name] ?? DEFAULT_WEIGHTS[name] ?? 0;
  const rowColumns: ((i: number) => number)[] = [];
  let normalColumn = -1;
  for (const c of columns) {
    const w = weightOf(c.name) || FAINT;
    if (c.name === "normal" && c.size === 3) normalColumn = rowColumns.length;
    for (let j = 0; j < c.size; j++) rowColumns.push((i) => c.get(i, j) * w);
  }
  if (skin) {
    // Skin as one weight per bone.
    const w = weightOf("skin") || FAINT;
    const bones = new Map<number, Float32Array>();
    for (let i = 0; i < count; i++) {
      for (let j = 0; j < skin.index.size; j++) {
        const weight = skin.weight.get(i, j);
        if (weight <= 0) continue;
        const bone = skin.index.get(i, j);
        let field = bones.get(bone);
        if (!field) bones.set(bone, (field = new Float32Array(count)));
        field[i]! += weight;
      }
    }
    for (const field of bones.values()) rowColumns.push((i) => field[i]! * w);
  }
  const stride = rowColumns.length;
  const rows = new Float32Array(count * stride);
  rowColumns.forEach((column, c) => {
    for (let i = 0; i < count; i++) rows[i * stride + c] = column(i);
  });
  const triangles = (indices.length || count) / 3;
  const target = options.triangles ?? Math.floor(triangles * (options.ratio ?? 0.5));
  const list = simplifyTriangles(positions, rows, stride, indices, Math.max(0, target), options.error ?? 0.01, groupOf ?? new Uint32Array(), options.lockBorder ?? false, normalColumn);
  const error = new Float32Array(new Uint32Array([list[0]!]).buffer)[0]!;
  const left = list[1]!;
  // The triangles left, ordered by their group (in the input's order of groups) so each group is one run.
  const order = Array.from({ length: left }, (_, k) => k);
  const keptOf = (k: number) => list[2 + left * 3 + k]!;
  if (groupOf) order.sort((a, b) => groupOf[keptOf(a)]! - groupOf[keptOf(b)]! || a - b);
  const sourceCorners = new Uint32Array(left * 3);
  order.forEach((k, i) => sourceCorners.set(list.subarray(2 + k * 3, 5 + k * 3), i * 3));
  const remap = new Int32Array(count).fill(-1);
  const used: number[] = [];
  for (const v of sourceCorners) if (remap[v] === -1) remap[v] = used.push(v) - 1;
  const corners = Uint32Array.from(sourceCorners, (v) => remap[v]!);
  const triangleOf = Uint32Array.from(order, keptOf);
  const runs: [number, number, number][] = [];
  if (groupOf) {
    let run = 0;
    while (run < left) {
      const g = groupOf[triangleOf[run]!]!;
      let end = run;
      while (end < left && groupOf[triangleOf[end]!] === g) end++;
      runs.push([g, run, end - run]);
      run = end;
    }
  }
  return { used, corners, triangleOf, runs, error };
}

/**
 * A copy of `geometry` with fewer triangles. Every attribute is kept, from the vertices that are left; groups follow
 * their triangles, and a group's edge keeps its line. Normals are the input's (a vertex's own normal still faces the way the surface did), so a coarse
 * piece shades as the fine one did. `userData.simplified` says how far it got: `triangles`, and `error` as a share of
 * the largest extent. Call `loadModifiers()` first.
 */
export function simplify(geometry: BufferGeometry, options: SimplifyOptions = {}): BufferGeometry {
  const position = geometry.getAttribute("position");
  if (!position) throw new Error("simplify: the geometry has no position attribute");
  const count = position.count;
  const columns: Column[] = [];
  for (const [name, attribute] of Object.entries(geometry.attributes)) {
    if (name === "position" || name === "skinIndex" || name === "skinWeight" || attribute.count !== count) continue;
    columns.push({ name, size: attribute.itemSize, get: (i, j) => attribute.getComponent(i, j) });
  }
  const skinIndex = geometry.getAttribute("skinIndex");
  const skinWeight = geometry.getAttribute("skinWeight");
  const skin =
    skinIndex && skinWeight
      ? { index: { name: "skinIndex", size: skinIndex.itemSize, get: (i: number, j: number) => skinIndex.getComponent(i, j) }, weight: { name: "skinWeight", size: skinWeight.itemSize, get: (i: number, j: number) => skinWeight.getComponent(i, j) } }
      : null;
  const indexArray = geometry.index ? Uint32Array.from(geometry.index.array as ArrayLike<number>) : new Uint32Array();
  const triangles = (geometry.index ? geometry.index.count : count) / 3;
  // Each triangle's group, the first that holds it (0 for none, groups from 1), so a group's edge stays where it is.
  let groupOf: Uint32Array | null = null;
  if (geometry.groups.length > 0) {
    groupOf = new Uint32Array(triangles);
    geometry.groups.forEach((group, g) => {
      const first = Math.floor(group.start / 3);
      const end = Math.min(triangles, first + (Number.isFinite(group.count) ? Math.floor(group.count / 3) : triangles));
      for (let t = first; t < end; t++) if (groupOf![t] === 0) groupOf![t] = g + 1;
    });
  }
  const done = collapse(Float32Array.from(position.array as ArrayLike<number>), count, columns, skin, indexArray, groupOf, options);
  const out = new BufferGeometry();
  for (const [name, attribute] of Object.entries(geometry.attributes)) {
    // An attribute that is not one value a vertex can't follow the vertices.
    if (attribute.count !== count) continue;
    const size = attribute.itemSize;
    const copy = new BufferAttribute(new (attribute.array.constructor as new (n: number) => TypedArray)(done.used.length * size), size, attribute.normalized);
    // getComponent and setComponent both go through `normalized`, so an integer attribute keeps its raw values.
    done.used.forEach((v, i) => {
      for (let j = 0; j < size; j++) copy.setComponent(i, j, attribute.getComponent(v, j));
    });
    out.setAttribute(name, copy);
  }
  const index = done.used.length > 65535 ? new Uint32Array(done.corners) : Uint16Array.from(done.corners);
  out.setIndex(new BufferAttribute(index, 1));
  // Groups: each group's triangles are one run now.
  for (const [g, first, n] of done.runs) if (g > 0) out.addGroup(first * 3, n * 3, geometry.groups[g - 1]!.materialIndex);
  out.userData.simplified = { triangles: done.corners.length / 3, error: done.error };
  out.computeBoundingBox();
  out.computeBoundingSphere();
  return out;
}

/** A mesh as plain arrays: @open-formats/geo's `Mesh` (what `surfaceNets` gives), with optional groups. */
export interface ArrayMesh {
  positions: Float32Array;
  /** Three corners a triangle; empty for a triangle soup (every three vertices a triangle). */
  indices: Uint32Array;
  normals?: Float32Array;
  /** Per-vertex attributes; `skinIndex` and `skinWeight` are compared bone by bone. */
  attrs?: Record<string, { size: number; data: ArrayLike<number> }>;
  /** Each triangle's group (a material, a piece), kept apart along their edges; empty or absent for none. */
  groups?: Uint32Array;
}

/** What `simplifyArrays` gives: the mesh over the vertices left (attributes as the input's types), and how far it got. */
export interface SimplifiedArrays extends ArrayMesh {
  /** Each vertex left, which input vertex it is. */
  vertexOf: Uint32Array;
  /** Each triangle left, which input triangle it was. */
  triangleOf: Uint32Array;
  /** How far the surface moved, as a share of the largest extent. */
  error: number;
}

/**
 * `simplify` on plain arrays, with no three.js: for a cook in a worker (a growth grown off the main thread). The same
 * collapse, weights and guarantees; `groups` as a number a triangle, which comes back for the triangles left. Call
 * `loadModifiers()` (or initialise the WebAssembly in the worker) first.
 */
export function simplifyArrays(mesh: ArrayMesh, options: SimplifyOptions = {}): SimplifiedArrays {
  const count = mesh.positions.length / 3;
  const columns: Column[] = [];
  const attrs = mesh.attrs ?? {};
  if (mesh.normals && mesh.normals.length === mesh.positions.length) {
    const n = mesh.normals;
    columns.push({ name: "normal", size: 3, get: (i, j) => n[i * 3 + j]! });
  }
  for (const [name, a] of Object.entries(attrs)) {
    if (name === "skinIndex" || name === "skinWeight" || a.data.length !== count * a.size) continue;
    columns.push({ name, size: a.size, get: (i, j) => a.data[i * a.size + j]! });
  }
  const si = attrs.skinIndex;
  const sw = attrs.skinWeight;
  const skin =
    si && sw && si.size === sw.size
      ? { index: { name: "skinIndex", size: si.size, get: (i: number, j: number) => si.data[i * si.size + j]! }, weight: { name: "skinWeight", size: sw.size, get: (i: number, j: number) => sw.data[i * sw.size + j]! } }
      : null;
  // Groups numbered from 1 for the collapse (0 is "none"), in their first appearance's order.
  let groupOf: Uint32Array | null = null;
  if (mesh.groups && mesh.groups.length) groupOf = Uint32Array.from(mesh.groups, (g) => g + 1);
  const done = collapse(mesh.positions, count, columns, skin, mesh.indices, groupOf, options);
  const pick = <T extends ArrayLike<number>>(data: T, size: number): T => {
    const out = new (data.constructor as new (n: number) => T & { [i: number]: number })(done.used.length * size);
    done.used.forEach((v, i) => {
      for (let j = 0; j < size; j++) out[i * size + j] = data[v * size + j]!;
    });
    return out;
  };
  const out: SimplifiedArrays = {
    positions: pick(mesh.positions, 3),
    indices: done.corners,
    vertexOf: Uint32Array.from(done.used),
    triangleOf: done.triangleOf,
    error: done.error,
  };
  if (mesh.normals) out.normals = pick(mesh.normals, 3);
  if (mesh.attrs) {
    out.attrs = {};
    for (const [name, a] of Object.entries(mesh.attrs)) if (a.data.length === count * a.size) out.attrs[name] = { size: a.size, data: pick(a.data, a.size) };
  }
  if (mesh.groups && mesh.groups.length) out.groups = Uint32Array.from(done.triangleOf, (t) => mesh.groups![t]!);
  return out;
}
