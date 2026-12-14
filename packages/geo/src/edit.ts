// Operators that keep, cut, join and move geometry: keepPrimitives (Blast), clip (along an attribute's contour), merge,
// transform (every attribute by its meaning). Each built through `Rebuild` and checked against its `Mesh` twin in
// mesh.ts.

import { type Attribute, Geometry } from "./geometry.ts";
import { type SparseField } from "./field.ts";
import { type Field, evaluateField } from "./fields.ts";
import { FILLED, Rebuild, verticesOf } from "./rebuild.ts";
import { type M4, IDENTITY3, MOVED, partsOf, transformValues, reversed } from "./matrix.ts";

/**
 * The primitives `keep` accepts (a mask, one number a primitive, or a test), every other one deleted, with the points
 * nothing uses any more (unless `keepPoints`; `freePoints` keeps those no primitive used). Houdini's Blast, Blender's Delete Geometry; `filterTriangles` on a mesh.
 */
export function keepPrimitives(g: Geometry, keep: ArrayLike<number> | ((prim: number) => boolean), options: { keepPoints?: boolean; freePoints?: boolean } = {}): Geometry {
  const test = typeof keep === "function" ? keep : (prim: number) => keep[prim]! !== 0;
  const r = new Rebuild(g);
  const map = new Int32Array(g.pointCount).fill(-1);
  if (options.keepPoints) for (let p = 0; p < g.pointCount; p++) map[p] = r.point(p);
  else if (options.freePoints) {
    // Points no primitive uses stay; the points of primitives dropped go.
    const used = new Uint8Array(g.pointCount);
    for (const p of g.pointOf) used[p] = 1;
    for (let p = 0; p < g.pointCount; p++) if (!used[p]) map[p] = r.point(p);
  }
  let all = true;
  for (let prim = 0; prim < g.primitiveCount; prim++) {
    if (!test(prim)) {
      all = false;
      continue;
    }
    for (const v of verticesOf(g, prim)) {
      const p = g.pointOf[v]!;
      if (map[p]! < 0) map[p] = r.point(p);
      r.vertex(map[p]!, v);
    }
    r.primitive(prim);
  }
  return r.finish({ topologyChanged: !all || r.pointCount !== g.pointCount });
}

/**
 * The part of a geometry where a value per point (a point attribute's name, or the values) is at least `threshold`,
 * cut along the value's contour, as `clipBy` cuts a mesh: an edge the contour crosses is split where the value, taken
 * as linear along it, equals the threshold, so the cut is a smooth line, not the polygons' staircase. Polygons keep
 * their inside corners and gain the crossings (a triangle cut once becomes a triangle or a quad, not two triangles);
 * a polyline is cut into the runs that are inside; a packed primitive or a volume stays when its points are all in.
 * A crossing is one point shared by the primitives on both sides of its edge, and its vertices are blended per
 * primitive, so a UV seam stays a seam. A concave polygon the contour crosses more than twice stays one polygon,
 * joining its pieces along the cut; triangulate it first when that matters.
 */
export function clip(g: Geometry, value: string | ArrayLike<number> | Exclude<Field, number | string | readonly number[]>, threshold = 0): Geometry {
  if (typeof value === "object" && "op" in value) {
    const v = evaluateField(g, "point", value);
    return clip(g, Float32Array.from({ length: g.pointCount }, (_, p) => v.data[p * v.size]!), threshold);
  }
  const attribute = typeof value === "string" ? g.get("point", value) : undefined;
  if (typeof value === "string" && !attribute) throw new Error(`clip: no point attribute "${value}"`);
  // An attribute's first number, whatever its size.
  const values: ArrayLike<number> = !attribute
    ? (value as ArrayLike<number>)
    : attribute.size === 1
      ? attribute.data
      : Float32Array.from({ length: g.pointCount }, (_, p) => attribute.data[p * attribute.size]!);
  const inside = (p: number) => values[p]! >= threshold;
  const r = new Rebuild(g);
  const map = new Int32Array(g.pointCount).fill(-1);
  const keepPoint = (p: number) => (map[p]! >= 0 ? map[p]! : (map[p] = r.point(p)));
  const crossings = new Map<number, number>();
  /** The crossing on edge p–q, and the weight it gives p. */
  const crossing = (p: number, q: number): [number, number] => {
    const [lo, hi] = p < q ? [p, q] : [q, p];
    const t = (values[lo]! - threshold) / (values[lo]! - values[hi]!);
    const key = lo * 4294967296 + hi;
    let c = crossings.get(key);
    if (c === undefined) {
      c = r.pointFrom([lo, hi], [1 - t, t]);
      crossings.set(key, c);
    }
    return [c, p === lo ? 1 - t : t];
  };
  let changed = false;
  for (let prim = 0; prim < g.primitiveCount; prim++) {
    const vs = verticesOf(g, prim);
    const isIn = vs.map((v) => inside(g.pointOf[v]!));
    const count = isIn.filter(Boolean).length;
    const kind = g.kindOf(prim);
    if (count === vs.length) {
      for (const v of vs) r.vertex(keepPoint(g.pointOf[v]!), v);
      r.primitive(prim);
      continue;
    }
    changed = true;
    if (count === 0 || kind === "packed" || kind === "volume") continue;
    const emitCrossing = (a: number, b: number) => {
      const [c, wa] = crossing(g.pointOf[a]!, g.pointOf[b]!);
      r.vertexFrom(c, [a, b], [wa, 1 - wa]);
    };
    if (kind === "polygon") {
      // A crossing on an edge whose inside end sits exactly at the threshold is that corner, already kept: it is not
      // added again (it would make a polygon of no area). A polygon left with fewer than three corners goes.
      const at = (v: number) => values[g.pointOf[v]!]! === threshold;
      const steps: (() => void)[] = [];
      for (let k = 0; k < vs.length; k++) {
        const a = vs[k]!;
        const b = vs[(k + 1) % vs.length]!;
        const bIn = isIn[(k + 1) % vs.length]!;
        if (isIn[k]) steps.push(() => r.vertex(keepPoint(g.pointOf[a]!), a));
        if (isIn[k] !== bIn && !(isIn[k] ? at(a) : at(b))) steps.push(() => emitCrossing(a, b));
      }
      if (steps.length < 3) continue;
      for (const step of steps) step();
      r.primitive(prim, { changed: true });
      continue;
    }
    // A polyline: the runs inside, each its own open polyline. A closed one is walked from an outside corner, round.
    const closed = g.primClosed[prim] === 1;
    const first = closed ? isIn.indexOf(false) : 0;
    const steps = closed ? vs.length : vs.length - 1;
    let open = false;
    let made = 0;
    const end = () => {
      if (open && made >= 2) r.primitive(prim, { closed: false, changed: true });
      else if (open) throw new Error("clip: a run of one vertex"); // cannot happen: a run starts and ends on a corner or a crossing
      open = false;
      made = 0;
    };
    for (let s = 0; s <= steps; s++) {
      const k = (first + s) % vs.length;
      if (s < steps || !closed) {
        if (isIn[k]) {
          r.vertex(keepPoint(g.pointOf[vs[k]!]!), vs[k]!);
          open = true;
          made++;
        }
      }
      if (s === steps) break;
      const k2 = (k + 1) % vs.length;
      if (isIn[k] !== isIn[k2]) {
        emitCrossing(vs[k]!, vs[k2]!);
        made++;
        if (isIn[k]) end();
        else open = true;
      }
    }
    end();
  }
  return r.finish({ topologyChanged: changed });
}

/**
 * Geometries joined into one, as `mergeMeshes` joins meshes: points, vertices and primitives one after another, the
 * attributes of each domain unioned. An attribute some lack is zero there (`""` for a string, −1 for `triangulation`,
 * so no polygon gains a triangulation); one held with two different storages or sizes is an error. String tables are
 * joined. Detail attributes come from the first geometry that has each; `edgeNumbering` is kept only for one geometry.
 * Packed geometries are joined into one table (each once), and `instance` renumbered into it; a packed primitive
 * without a `transform` keeps the identity. Fields are joined the same way, and `volume` renumbered.
 */
export function merge(geometries: readonly Geometry[]): Geometry {
  const out = new Geometry();
  const table: Geometry[] = [];
  const tableOf = geometries.map((g) =>
    g.packed.map((p) => {
      const k = table.indexOf(p);
      return k >= 0 ? k : table.push(p) - 1;
    }),
  );
  out.packed = table;
  const fields: SparseField[] = [];
  const fieldOf = geometries.map((g) =>
    g.volumes.map((f) => {
      const k = fields.indexOf(f);
      return k >= 0 ? k : fields.push(f) - 1;
    }),
  );
  out.volumes = fields;
  out.pointCount = geometries.reduce((s, g) => s + g.pointCount, 0);
  const vertexCount = geometries.reduce((s, g) => s + g.vertexCount, 0);
  const primCount = geometries.reduce((s, g) => s + g.primitiveCount, 0);
  out.pointOf = new Int32Array(vertexCount);
  out.primStart = new Int32Array(primCount + 1);
  out.primKind = new Uint8Array(primCount);
  out.primClosed = new Uint8Array(primCount);
  let po = 0;
  let vo = 0;
  let qo = 0;
  for (const g of geometries) {
    for (let v = 0; v < g.vertexCount; v++) out.pointOf[vo + v] = g.pointOf[v]! + po;
    for (let q = 0; q < g.primitiveCount; q++) out.primStart[qo + q + 1] = g.primStart[q + 1]! + vo;
    out.primKind.set(g.primKind, qo);
    out.primClosed.set(g.primClosed, qo);
    po += g.pointCount;
    vo += g.vertexCount;
    qo += g.primitiveCount;
  }
  for (const domain of FILLED) {
    const specs = new Map<string, Attribute>();
    for (const g of geometries)
      for (const [name, a] of g.attributes[domain]) {
        const had = specs.get(name);
        if (!had) specs.set(name, a);
        else if (had.storage !== a.storage || had.size !== a.size) throw new Error(`merge: ${domain} attribute "${name}" is ${had.storage}×${had.size} in one geometry and ${a.storage}×${a.size} in another`);
      }
    for (const [name, spec] of specs) {
      const o = out.add(domain, name, { storage: spec.storage, size: spec.size, meaning: spec.meaning, origin: spec.origin, group: spec.group, anonymous: spec.anonymous });
      if (name === "triangulation") o.data.fill(-1);
      let at = 0;
      for (const [gi, g] of geometries.entries()) {
        const a = g.get(domain, name);
        if (domain === "primitive" && (name === "instance" || name === "volume") && a) {
          const into = name === "instance" ? tableOf[gi]! : fieldOf[gi]!;
          for (let i = 0; i < a.data.length; i++) o.data[at + i] = into[a.data[i]!] ?? -1;
          at += g.count(domain);
          continue;
        }
        if (domain === "primitive" && name === "transform" && !a && spec.size === 9) {
          for (let i = 0; i < g.count(domain); i++) o.data.set(IDENTITY3, (at + i) * 9);
          at += g.count(domain);
          continue;
        }
        if (a?.strings) {
          const strings = o.strings!;
          const remap = a.strings.map((s) => {
            const k = strings.indexOf(s);
            return k >= 0 ? k : strings.push(s) - 1;
          });
          for (let i = 0; i < a.data.length; i++) o.data[at * spec.size + i] = remap[a.data[i]!]!;
        } else if (a) o.data.set(a.data, at * spec.size);
        at += g.count(domain);
      }
    }
  }
  for (const g of geometries)
    for (const [name, a] of g.attributes.detail) {
      if (name === "edgeNumbering" && geometries.length > 1) continue;
      if (!out.attributes.detail.has(name)) out.attributes.detail.set(name, a);
    }
  return out;
}


/**
 * Moved, turned and scaled by a 4×4 matrix (column-major, as three.js keeps one), every attribute following its
 * meaning, as Houdini's Transform does by type info: `point` attributes (`position` and any rest position) by the
 * whole matrix, `vector`s by its 3×3 part, `normal`s by the inverse transpose and normalised, `quaternion`s turned by
 * its rotation (a scale taken out first; a mirroring matrix turns them by the rotation that is left after its mirror),
 * and `matrix` attributes (16 numbers, or 9) multiplied by it. Other attributes are shared with the input. A
 * mirroring matrix also reverses every polygon's winding, as Max's Mirror does, so the faces still face out; their
 * own triangulation is renumbered to match. A geometry holding volumes is refused unless the matrix is the identity: a
 * field stays in the space it was made in.
 */
export function transform(g: Geometry, m: M4, options: { keepWinding?: boolean } = {}): Geometry {
  if (g.primKind.includes(2) && Array.from(m).some((x, i) => x !== (i % 5 === 0 ? 1 : 0)))
    throw new Error("transform: a geometry holding volumes can't be moved yet (a field stays in the space it was made in)");
  const parts = partsOf(m);
  const out = parts.det < 0 && !options.keepWinding ? reversed(g) : g.derive();
  for (const domain of ["point", "vertex", "primitive", "detail"] as const) {
    for (const [name, attr] of [...out.attributes[domain]]) {
      if (attr.storage !== "f32" || !MOVED.has(attr.meaning)) continue;
      const w = out.write(domain, name);
      transformValues(parts, w.meaning, w.size, w.data, w.data as Float32Array, 0);
    }
  }
  return out;
}
