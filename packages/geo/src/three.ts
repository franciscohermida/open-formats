// Between the core's `Geometry` and three.js's `BufferGeometry`, without importing three: what goes in is anything shaped
// like a BufferGeometry (attributes with `array` and `itemSize`, an optional index, groups), and what comes out is plain
// arrays for `new BufferGeometry()` (`ThreeData`). Names follow the model's standard names: three.js already writes the words
// the core uses, but for its second UV set (`uv1`, ours `uv2`) and a four-number `color` (ours `color` and `alpha`).

import { type Attribute, Geometry, polygonTriangles } from "./geometry.ts";
import { kernels } from "./kernels.ts";

type Numbers = ArrayLike<number> & { length: number };
interface ThreeAttributeLike {
  array: Numbers;
  itemSize: number;
  normalized?: boolean;
}
/** The parts of a three.js `BufferGeometry` read here. */
export interface ThreeGeometryLike {
  attributes: Record<string, ThreeAttributeLike>;
  index: { array: Numbers } | null;
  groups: readonly { start: number; count: number; materialIndex?: number }[];
}

/** What `new BufferGeometry()` takes: set each attribute (`new BufferAttribute(array, itemSize, normalized)`), the index and the groups. */
export interface ThreeData {
  attributes: Record<string, { array: Float32Array | Int32Array | Uint16Array; itemSize: number; normalized?: boolean }>;
  index: Uint32Array;
  groups: { start: number; count: number; materialIndex: number }[];
  /** Each three.js vertex, the geometry's vertex it came from. */
  sourceVertex: Uint32Array;
  /** Each triangle, the geometry's primitive it came from. */
  sourcePrimitive: Uint32Array;
}

const fromThreeName = (name: string) => (name === "uv1" ? "uv2" : name === "uv2" ? "uv3" : name === "uv3" ? "uv4" : name);
const toThreeName = (name: string) => (name === "uv2" ? "uv1" : name === "uv3" ? "uv2" : name === "uv4" ? "uv3" : name);

/**
 * A three.js geometry as a core geometry. Its vertices at the same position are welded into one point (three.js splits
 * them at every seam), its triangles become polygons, and every attribute but `position` becomes a vertex attribute
 * (each corner keeps what it had); `skinIndex` and `skinWeight` become point attributes, being the same at every
 * corner of a point. A four-number `color` is split into `color` and `alpha`. Groups become the primitive attribute
 * `material`. Attributes are read as plain arrays (`array`, `itemSize`): an interleaved attribute, a draw range or
 * quantised positions must be made plain first (three.js's `clone()` of an attribute does it).
 */
export function geometryFromThree(three: ThreeGeometryLike): Geometry {
  const position = three.attributes.position;
  if (!position) throw new Error("geometryFromThree: no position attribute");
  const corners = position.array.length / 3;
  const index = three.index ? Array.from(three.index.array) : Array.from({ length: corners }, (_, i) => i);
  // Weld: one point per distinct position.
  const pointOf = new Int32Array(corners);
  const byPosition = new Map<string, number>();
  const points: number[] = [];
  for (let c = 0; c < corners; c++) {
    const k = `${position.array[c * 3]},${position.array[c * 3 + 1]},${position.array[c * 3 + 2]}`;
    let p = byPosition.get(k);
    if (p === undefined) {
      p = points.length / 3;
      byPosition.set(k, p);
      points.push(position.array[c * 3]!, position.array[c * 3 + 1]!, position.array[c * 3 + 2]!);
    }
    pointOf[c] = p;
  }
  const g = new Geometry();
  g.addPoints(points);
  const triangles = index.length / 3;
  g.pointOf = Int32Array.from(index, (c) => pointOf[c]!);
  g.primStart = Int32Array.from({ length: triangles + 1 }, (_, t) => t * 3);
  g.primKind = new Uint8Array(triangles);
  g.primClosed = new Uint8Array(triangles).fill(1);
  for (const [threeName, a] of Object.entries(three.attributes)) {
    if (threeName === "position") continue;
    const integer = !(a.array instanceof Float32Array) && !a.normalized;
    const perPoint = threeName === "skinIndex" || threeName === "skinWeight";
    const domain = perPoint ? "point" : "vertex";
    const name = fromThreeName(threeName);
    const size = threeName === "color" && a.itemSize === 4 ? 3 : a.itemSize;
    const target = g.add(domain, name, { storage: integer ? "i32" : "f32", size, ...(threeName === "color" ? { meaning: "color" as const } : {}) });
    const alpha = threeName === "color" && a.itemSize === 4 ? g.add(domain, "alpha") : null;
    // A normalised integer attribute is read as three.js reads it: scaled to 0..1 (or −1..1).
    const scale = a.normalized ? normalizedScale(a.array) : 1;
    const write = (into: number, corner: number) => {
      for (let k = 0; k < size; k++) target.data[into * size + k] = a.array[corner * a.itemSize + k]! * scale;
      if (alpha) alpha.data[into] = a.array[corner * a.itemSize + 3]! * scale;
    };
    if (perPoint) for (let c = 0; c < corners; c++) write(pointOf[c]!, c);
    else index.forEach((corner, v) => write(v, corner));
  }
  if (three.groups.length > 0) {
    const material = g.add("primitive", "material");
    for (const group of three.groups) {
      const first = Math.floor(group.start / 3);
      const end = Math.min(triangles, first + Math.floor(group.count / 3));
      for (let t = first; t < end; t++) material.data[t] = group.materialIndex ?? 0;
    }
  }
  return g;
}

function normalizedScale(array: Numbers): number {
  if (array instanceof Uint8Array) return 1 / 255;
  if (array instanceof Uint16Array) return 1 / 65535;
  if (array instanceof Int8Array) return 1 / 127;
  if (array instanceof Int16Array) return 1 / 32767;
  return 1;
}

/**
 * A core geometry's polygons as three.js data: one three.js vertex per distinct point and vertex-attribute values (a
 * UV seam splits a point, as three.js needs), polygons fanned into triangles, triangles ordered by `material` with a
 * group for each run. Point and vertex attributes both become three.js attributes; `color` and `alpha` join into a
 * four-number `color`. `i32` attributes stay integer arrays (`skinIndex` as `Uint16Array`). Strings, groups and
 * anonymous attributes are left out, as three.js has nowhere for them.
 */
export function threeFromGeometry(g: Geometry): ThreeData {
  const usable = (a: Attribute) => a.storage !== "string" && !a.group && !a.anonymous;
  // A polygon's own triangulation draws it (below) and is not an attribute three.js has a use for.
  const vertexAttributes = [...g.attributes.vertex].filter(([n, a]) => usable(a) && n !== "triangulation");
  const pointAttributes = [...g.attributes.point].filter(([n, a]) => usable(a) && n !== "position");
  const material = g.get("primitive", "material");
  const polygons: number[] = [];
  for (let prim = 0; prim < g.primitiveCount; prim++) if (g.kindOf(prim) === "polygon") polygons.push(prim);
  if (material) polygons.sort((x, y) => material.data[x]! - material.data[y]! || x - y);
  const key = (v: number) => {
    let k = String(g.pointOf[v]);
    for (const [, a] of vertexAttributes) for (let c = 0; c < a.size; c++) k += `,${a.data[v * a.size + c]}`;
    return k;
  };
  const corner = new Map<string, number>();
  const sourceOf: number[] = [];
  const index: number[] = [];
  const groups: ThreeData["groups"] = [];
  const triangleSource: number[] = [];
  for (const prim of polygons) {
    const start = g.primStart[prim]!;
    const end = g.primStart[prim + 1]!;
    const ids: number[] = [];
    for (let v = start; v < end; v++) {
      const k = key(v);
      let c = corner.get(k);
      if (c === undefined) {
        c = sourceOf.push(v) - 1;
        corner.set(k, c);
      }
      ids.push(c);
    }
    const id = material ? material.data[prim]! : 0;
    const last = groups[groups.length - 1];
    if (!last || last.materialIndex !== id) groups.push({ start: index.length, count: 0, materialIndex: id });
    for (const [a, b, c] of polygonTriangles(g, prim)) (index.push(ids[a]!, ids[b]!, ids[c]!), triangleSource.push(prim));
    groups[groups.length - 1]!.count = index.length - groups[groups.length - 1]!.start;
  }
  const n = sourceOf.length;
  const attributes: ThreeData["attributes"] = {};
  const take = (name: string, a: Attribute, at: (v: number) => number) => {
    const array = a.storage === "f32" ? new Float32Array(n * a.size) : name === "skinIndex" ? new Uint16Array(n * a.size) : new Int32Array(n * a.size);
    sourceOf.forEach((v, c) => {
      for (let k = 0; k < a.size; k++) array[c * a.size + k] = a.data[at(v) * a.size + k]!;
    });
    attributes[toThreeName(name)] = { array, itemSize: a.size };
  };
  const P = g.get("point", "position");
  if (P) take("position", P, (v) => g.pointOf[v]!);
  for (const [name, a] of pointAttributes) take(name, a, (v) => g.pointOf[v]!);
  for (const [name, a] of vertexAttributes) take(name, a, (v) => v);
  const color = attributes.color;
  const alpha = attributes.alpha;
  if (color && alpha && color.itemSize === 3) {
    const rgba = new Float32Array(n * 4);
    for (let c = 0; c < n; c++) rgba.set([color.array[c * 3]!, color.array[c * 3 + 1]!, color.array[c * 3 + 2]!, alpha.array[c]!], c * 4);
    attributes.color = { array: rgba, itemSize: 4 };
    delete attributes.alpha;
  }
  return { attributes, index: Uint32Array.from(index), groups: material ? groups : [], sourceVertex: Uint32Array.from(sourceOf), sourcePrimitive: Uint32Array.from(triangleSource) };
}

/**
 * Fewer triangles for the same shape (the engine's QEM simplification, crates/geometry/src/simplify.rs): needs the
 * engine's kernels (`useKernels(fieldKernels())`, three-modifiers). The polygons are triangulated, simplified with every
 * attribute kept from the vertices left (a UV seam or a material's edge keeps its line, skin stays exact), and welded
 * back into points; polylines, packed primitives and volumes are left out. Attributes three.js can't carry (groups,
 * strings) come back from the points, vertices and polygons each piece was. `ratio` (0.5) or `triangles` say how far,
 * `error` (0.01 of the largest extent) where to stop; `weights` as three-modifiers' `simplify` (from 0.6.6 any attribute
 * it doesn't know weighs nothing unless given), and an integer attribute (an `id`, a region) weighs nothing unless given
 * with any three-modifiers: its values are labels, not amounts to keep close.
 */
export function simplifyGeometry(
  g: Geometry,
  options: { ratio?: number; triangles?: number; error?: number; lockBorder?: boolean; weights?: Record<string, number> } = {},
): Geometry {
  const k = kernels();
  if (!k?.simplifyArrays) throw new Error("simplifyGeometry needs the engine's kernels: useKernels(fieldKernels()) from @open-formats/three-modifiers");
  const three = threeFromGeometry(g);
  const triangles = three.index.length / 3;
  const groups = new Uint32Array(triangles);
  for (const run of three.groups) groups.fill(run.materialIndex, run.start / 3, (run.start + run.count) / 3);
  const attrs: Record<string, { size: number; data: ArrayLike<number> }> = {};
  for (const [name, a] of Object.entries(three.attributes)) if (name !== "position" && !(name === "normal" && a.itemSize === 3)) attrs[name] = { size: a.itemSize, data: a.array };
  const normal = three.attributes.normal?.itemSize === 3 ? (three.attributes.normal.array as Float32Array) : undefined;
  const weights: Record<string, number> = { ...options.weights };
  for (const domain of ["point", "vertex"] as const)
    for (const [name, a] of g.attributes[domain]) if (a.storage === "i32" && name !== "skinIndex" && weights[name] === undefined) weights[name] = 0;
  const out = k.simplifyArrays(
    { positions: three.attributes.position!.array as Float32Array, indices: three.index, normals: normal, attrs, groups: three.groups.length ? groups : undefined },
    { ...options, weights },
  );
  const outGroups: { start: number; count: number; materialIndex: number }[] = [];
  if (out.groups && three.groups.length) {
    let start = 0;
    for (let t = 1; t <= out.groups.length; t++)
      if (t === out.groups.length || out.groups[t] !== out.groups[start]) {
        outGroups.push({ start: start * 3, count: (t - start) * 3, materialIndex: out.groups[start]! });
        start = t;
      }
  }
  const attributes: ThreeGeometryLike["attributes"] = { position: { array: out.positions, itemSize: 3 } };
  if (out.normals) attributes.normal = { array: out.normals, itemSize: 3 };
  for (const [name, a] of Object.entries(out.attrs ?? {})) attributes[name] = { array: a.data as Float32Array, itemSize: a.size, normalized: three.attributes[name]?.normalized };
  const result = geometryFromThree({ attributes, index: { array: out.indices }, groups: outGroups });
  // Attributes back on the domain they had (three.js keeps every one per vertex; a point attribute is the same at each
  // of a point's vertices), with the meanings and origins three.js has nowhere to keep.
  for (const [name, v] of [...result.attributes.vertex]) {
    if (!g.get("point", name)) continue;
    const p = result.add("point", name, { storage: v.storage, size: v.size, meaning: v.meaning });
    for (let i = 0; i < result.vertexCount; i++) for (let c = 0; c < v.size; c++) p.data[result.pointOf[i]! * v.size + c] = v.data[i * v.size + c]!;
    result.remove("vertex", name);
  }
  for (const domain of ["point", "vertex"] as const)
    for (const [name, a] of result.attributes[domain]) {
      const was = g.get(domain, name);
      if (was) Object.assign(a, { meaning: was.meaning, ...(was.origin ? { origin: was.origin } : {}) });
    }
  // What three.js could not carry, from the vertex and polygon each piece was: point and vertex attributes left out
  // (groups, strings), every primitive attribute but `material`, and the detail.
  const sourceOfCorner = (i: number) => three.sourceVertex[out.vertexOf[out.indices[i]!]!]!;
  const copy = (domain: "point" | "vertex" | "primitive", name: string, from: (e: number) => number) => {
    const a = g.get(domain, name)!;
    const o = result.add(domain, name, { storage: a.storage, size: a.size, meaning: a.meaning, origin: a.origin, group: a.group, anonymous: a.anonymous });
    if (a.strings) o.strings = a.strings.slice();
    for (let e = 0; e < result.count(domain); e++) o.data.set(a.data.subarray(from(e) * a.size, (from(e) + 1) * a.size), e * a.size);
  };
  const pointOfSource = new Int32Array(result.pointCount).fill(-1);
  for (let i = 0; i < result.vertexCount; i++) pointOfSource[result.pointOf[i]!] = g.pointOf[sourceOfCorner(i)]!;
  for (const name of g.attributes.point.keys()) if (!result.get("point", name)) copy("point", name, (p) => Math.max(0, pointOfSource[p]!));
  for (const name of g.attributes.vertex.keys()) if (!result.get("vertex", name) && name !== "triangulation") copy("vertex", name, sourceOfCorner);
  for (const name of g.attributes.primitive.keys()) if (name !== "material") copy("primitive", name, (t) => three.sourcePrimitive[out.triangleOf[t]!]!);
  for (const [name, a] of g.attributes.detail) result.attributes.detail.set(name, a);
  result.add("detail", "simplifyError").data[0] = out.error;
  return result;
}
