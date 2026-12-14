// The procedural core's geometry: points, vertices, primitives and detail, each with named attributes, and named
// groups. This is the attribute model's TypeScript reference, whose layout the Rust port
// (crates/geometry) keeps: flat typed arrays, strings as indices into a table, groups as u8 attributes.
//
// Copy-on-write: a geometry made from another (`derive`) shares every array with it; the first write to an attribute
// or to the topology copies that array, so an operator that only moves `position` leaves every other array shared.
// What is worked out from shared arrays (the edge table, the point graph, a triangle tree) is kept beside them
// (`keptOf`), so a chain of operators over one topology builds each once.

export type Domain = "point" | "vertex" | "primitive" | "detail";
export type Storage = "f32" | "i32" | "u8" | "string";
/** How a transform and an interpolation treat an attribute's values (Houdini's type info). */
export type Meaning = "point" | "vector" | "normal" | "quaternion" | "matrix" | "color" | "texcoord" | "value";
export type PrimitiveKind = "polygon" | "polyline" | "volume" | "packed";
export const PRIMITIVE_KINDS: readonly PrimitiveKind[] = ["polygon", "polyline", "volume", "packed"];
export const DOMAINS: readonly Domain[] = ["point", "vertex", "primitive", "detail"];

import type { SparseField } from "./field.ts";

type Data = Float32Array | Int32Array | Uint8Array;

export interface Attribute {
  storage: Storage;
  size: number;
  meaning: Meaning;
  /** Where a translator found it, when it isn't one of the standard names: `max:channel 7`, `blender:UVMap.001`. */
  origin?: string;
  /** A group: a `u8` attribute of one value an element, 0 or 1. */
  group?: boolean;
  /** Made by the graph for a field that outlives one operator; hidden, and dropped when nothing reads it. */
  anonymous?: boolean;
  /** `count × size` values; for `string`, indices into `strings`. */
  data: Data;
  strings?: string[];
}

export interface AttributeSpec {
  storage?: Storage;
  size?: number;
  meaning?: Meaning;
  origin?: string;
  group?: boolean;
  anonymous?: boolean;
}

const arrayOf = (storage: Storage, length: number): Data =>
  storage === "f32" ? new Float32Array(length) : storage === "u8" ? new Uint8Array(length) : new Int32Array(length);

/** The meaning each standard name has (words, as three.js and Blender write them; `uv2` to `uv99` as `uv`); others default to `value`. */
export const STANDARD: Readonly<Record<string, { size: number; meaning: Meaning; storage: Storage }>> = {
  position: { size: 3, meaning: "point", storage: "f32" },
  normal: { size: 3, meaning: "normal", storage: "f32" },
  velocity: { size: 3, meaning: "vector", storage: "f32" },
  up: { size: 3, meaning: "vector", storage: "f32" },
  uv: { size: 2, meaning: "texcoord", storage: "f32" },
  color: { size: 3, meaning: "color", storage: "f32" },
  alpha: { size: 1, meaning: "value", storage: "f32" },
  scale: { size: 1, meaning: "value", storage: "f32" },
  rotation: { size: 4, meaning: "quaternion", storage: "f32" },
  material: { size: 1, meaning: "value", storage: "i32" },
  smoothing: { size: 1, meaning: "value", storage: "i32" },
  id: { size: 1, meaning: "value", storage: "i32" },
  name: { size: 1, meaning: "value", storage: "string" },
  skinIndex: { size: 4, meaning: "value", storage: "i32" },
  skinWeight: { size: 4, meaning: "value", storage: "f32" },
  instance: { size: 1, meaning: "value", storage: "i32" },
  transform: { size: 9, meaning: "matrix", storage: "f32" },
  volume: { size: 1, meaning: "value", storage: "i32" },
};

export class Geometry {
  pointCount = 0;
  /** Each vertex's point. */
  pointOf: Int32Array = new Int32Array(0);
  /** Each primitive's first vertex; one more entry than primitives, the last the vertex count. */
  primStart: Int32Array = new Int32Array(1);
  /** Each primitive's kind, as an index into `PRIMITIVE_KINDS`. */
  primKind: Uint8Array = new Uint8Array(0);
  /** A polyline's closed flag (polygons are always closed). */
  primClosed: Uint8Array = new Uint8Array(0);
  readonly attributes: Record<Domain, Map<string, Attribute>> = { point: new Map(), vertex: new Map(), primitive: new Map(), detail: new Map() };
  /**
   * The geometries packed primitives place: a packed primitive's `instance`
   * attribute is an index here. Shared by derived geometries, so an operator that changes it makes a new array.
   */
  packed: readonly Geometry[] = [];
  /**
   * The fields volume primitives hold: a volume primitive's `volume` attribute is an index
   * here. Shared as `packed` is; a field is never written by an operator that didn't make it.
   */
  volumes: readonly SparseField[] = [];
  /** The arrays this geometry may write in place; any other is shared and copied on first write. */
  #owned = new Set<object>();

  get vertexCount(): number {
    return this.pointOf.length;
  }
  get primitiveCount(): number {
    return this.primKind.length;
  }
  count(domain: Domain): number {
    return domain === "point" ? this.pointCount : domain === "vertex" ? this.vertexCount : domain === "primitive" ? this.primitiveCount : 1;
  }

  /** A new geometry sharing every array with this one, each copied when first written. */
  derive(): Geometry {
    const g = new Geometry();
    g.pointCount = this.pointCount;
    g.pointOf = this.pointOf;
    g.primStart = this.primStart;
    g.primKind = this.primKind;
    g.primClosed = this.primClosed;
    g.packed = this.packed;
    g.volumes = this.volumes;
    for (const d of DOMAINS) for (const [n, a] of this.attributes[d]) g.attributes[d].set(n, a);
    return g;
  }

  /** The attribute, or undefined. */
  get(domain: Domain, name: string): Attribute | undefined {
    return this.attributes[domain].get(name);
  }

  /** Makes (or replaces) an attribute, zeroed, owned by this geometry. */
  add(domain: Domain, name: string, spec: AttributeSpec = {}): Attribute {
    const standard = STANDARD[name] ?? (/^uv([2-9]|[1-9]\d)$/.test(name) ? STANDARD.uv : undefined);
    const storage = spec.storage ?? (spec.group ? "u8" : standard?.storage ?? "f32");
    const size = spec.size ?? (spec.group ? 1 : standard?.size ?? 1);
    const attribute: Attribute = {
      storage,
      size,
      meaning: spec.meaning ?? standard?.meaning ?? "value",
      data: arrayOf(storage, this.count(domain) * size),
      ...(spec.origin ? { origin: spec.origin } : {}),
      ...(spec.group ? { group: true } : {}),
      ...(spec.anonymous ? { anonymous: true } : {}),
      ...(storage === "string" ? { strings: [""] } : {}),
    };
    this.attributes[domain].set(name, attribute);
    this.#owned.add(attribute);
    return attribute;
  }

  /** The attribute ready to write in place: copied first when it is shared. */
  write(domain: Domain, name: string): Attribute {
    const shared = this.attributes[domain].get(name);
    if (!shared) throw new Error(`no ${domain} attribute "${name}"`);
    if (this.#owned.has(shared)) {
      // Written in place from here: what was kept from it (a triangle tree over the positions) no longer holds.
      forget(shared.data);
      return shared;
    }
    const own: Attribute = { ...shared, data: shared.data.slice(), ...(shared.strings ? { strings: shared.strings.slice() } : {}) };
    this.attributes[domain].set(name, own);
    this.#owned.add(own);
    return own;
  }

  /** The topology arrays ready to write in place (copied first when shared). */
  writeTopology(): void {
    const keys = ["pointOf", "primStart", "primKind", "primClosed"] as const;
    // An array this geometry owns is written in place from here, so what was kept from the topology no longer holds.
    // A shared one is copied below, and what was kept from it stays right for the geometries still sharing it.
    if (keys.some((key) => this.#owned.has(this[key]))) {
      forget(this.pointOf);
      const P = this.get("point", "position");
      if (P) forget(P.data);
    }
    for (const key of keys) {
      if (!this.#owned.has(this[key])) {
        (this as unknown as Record<string, Data>)[key] = this[key].slice();
        this.#owned.add(this[key]);
      }
    }
  }

  /** Whether this geometry shares an array with another (for tests of copy-on-write). */
  shares(domain: Domain, name: string, other: Geometry): boolean {
    const a = this.get(domain, name);
    return !!a && a.data === other.get(domain, name)?.data;
  }

  remove(domain: Domain, name: string): void {
    this.attributes[domain].delete(name);
  }

  /** A string attribute's value at an element. */
  string(domain: Domain, name: string, element: number): string {
    const a = this.get(domain, name);
    if (!a?.strings) throw new Error(`no string ${domain} attribute "${name}"`);
    return a.strings[a.data[element]!] ?? "";
  }

  /** Sets a string attribute's value at an element, adding the string to the table. */
  setString(domain: Domain, name: string, element: number, value: string): void {
    const a = this.write(domain, name);
    const strings = a.strings!;
    let k = strings.indexOf(value);
    if (k < 0) k = strings.push(value) - 1;
    a.data[element] = k;
  }

  /** The points a primitive's vertices use, in order. */
  primitivePoints(prim: number): Int32Array {
    return this.pointOf.subarray(this.primStart[prim]!, this.primStart[prim + 1]!);
  }

  kindOf(prim: number): PrimitiveKind {
    return PRIMITIVE_KINDS[this.primKind[prim]!]!;
  }

  /** Appends points (positions three numbers each); returns the first new point's number. Other point attributes grow, zeroed. */
  addPoints(positions: ArrayLike<number>): number {
    const first = this.pointCount;
    const n = positions.length / 3;
    this.#grow("point", n);
    this.pointCount += n;
    const P = this.get("point", "position") ? this.write("point", "position") : this.add("point", "position");
    (P.data as Float32Array).set(positions, first * 3);
    return first;
  }

  /** Appends a primitive over the given points (a vertex each); returns its number. Vertex and primitive attributes grow, zeroed. */
  addPrimitive(kind: PrimitiveKind, points: ArrayLike<number>, closed = kind === "polygon"): number {
    return this.addPrimitives(kind, [points], closed);
  }

  /**
   * Appends primitives of one kind, one a list of points, with every array grown once (adding them one at a time grows
   * every vertex and primitive attribute each time). Returns the first one's number.
   */
  addPrimitives(kind: PrimitiveKind, lists: readonly ArrayLike<number>[], closed = kind === "polygon"): number {
    this.writeTopology();
    const prim = this.primitiveCount;
    const n = lists.reduce((s, l) => s + l.length, 0);
    this.#grow("vertex", n);
    this.#grow("primitive", lists.length);
    const pointOf = new Int32Array(this.vertexCount + n);
    pointOf.set(this.pointOf);
    const start = new Int32Array(prim + lists.length + 1);
    start.set(this.primStart);
    let at = this.vertexCount;
    lists.forEach((l, i) => {
      pointOf.set(l, at);
      at += l.length;
      start[prim + i + 1] = at;
    });
    const kinds = new Uint8Array(prim + lists.length);
    kinds.set(this.primKind);
    kinds.fill(PRIMITIVE_KINDS.indexOf(kind), prim);
    const closedFlags = new Uint8Array(prim + lists.length);
    closedFlags.set(this.primClosed);
    closedFlags.fill(closed ? 1 : 0, prim);
    this.pointOf = pointOf;
    this.primStart = start;
    this.primKind = kinds;
    this.primClosed = closedFlags;
    this.#owned.add(pointOf).add(start).add(kinds).add(closedFlags);
    return prim;
  }

  /**
   * Adds a field as a volume primitive called `name` (its primitive attributes `volume` and `name`), in this
   * geometry's space, with the value its surface sits at as the primitive attribute `iso` when given; returns the
   * primitive's number. `volumeOf` finds it again.
   */
  addVolume(name: string, field: SparseField, iso?: number): number {
    this.volumes = [...this.volumes, field];
    const q = this.addPrimitive("volume", [], false);
    (this.get("primitive", "volume") ? this.write("primitive", "volume") : this.add("primitive", "volume")).data[q] = this.volumes.length - 1;
    if (!this.get("primitive", "name")) this.add("primitive", "name");
    this.setString("primitive", "name", q, name);
    if (iso !== undefined) (this.get("primitive", "iso") ? this.write("primitive", "iso") : this.add("primitive", "iso")).data[q] = iso;
    return q;
  }

  /** Every attribute of `domain` made `more` elements longer, the new ones zero. */
  #grow(domain: Domain, more: number): void {
    for (const [name, a] of this.attributes[domain]) {
      const bigger = arrayOf(a.storage, a.data.length + more * a.size);
      bigger.set(a.data);
      const own: Attribute = { ...a, data: bigger, ...(a.strings ? { strings: a.strings.slice() } : {}) };
      this.attributes[domain].set(name, own);
      this.#owned.add(own);
    }
  }
}

/**
 * A polygon's triangles, as corner positions within it (0 its first corner): its own triangulation when it carries one
 * that fits (the vertex attribute `triangulation`, Max's diagonals, split as the engine splits them), else a fan from
 * its first corner.
 */
export function polygonTriangles(g: Geometry, prim: number): [number, number, number][] {
  const start = g.primStart[prim]!;
  const n = g.primStart[prim + 1]! - start;
  const t = g.get("vertex", "triangulation");
  if (t && t.size === 2 && n > 3) {
    const diagonals: [number, number][] = [];
    for (let k = 0; k < n - 3; k++) diagonals.push([t.data[(start + k) * 2]!, t.data[(start + k) * 2 + 1]!]);
    if (diagonals.every(([a, b]) => a >= 0 && b >= 0 && a < n && b < n)) {
      const split = splitByDiagonals(Array.from({ length: n }, (_, i) => i), diagonals);
      if (split) return split;
    }
  }
  const out: [number, number, number][] = [];
  for (let k = 1; k + 1 < n; k++) out.push([0, k, k + 1]);
  return out;
}

/** A polygon (corner numbers) cut along diagonals into triangles; null when they don't cut it cleanly (crates/geometry's split_by_diagonals). */
function splitByDiagonals(corners: number[], diagonals: [number, number][]): [number, number, number][] | null {
  if (corners.length === 3) return [[corners[0]!, corners[1]!, corners[2]!]];
  const [first, ...rest] = diagonals;
  if (!first) return null;
  let a = corners.indexOf(first[0]);
  let b = corners.indexOf(first[1]);
  if (a < 0 || b < 0) return null;
  [a, b] = [Math.min(a, b), Math.max(a, b)];
  if (b - a < 2 || a + corners.length - b < 2) return null;
  const inner = corners.slice(a, b + 1);
  const outer = [...corners.slice(b), ...corners.slice(0, a + 1)];
  const inSide = (side: number[], d: [number, number]) => side.includes(d[0]) && side.includes(d[1]);
  const innerD = rest.filter((d) => inSide(inner, d));
  const outerD = rest.filter((d) => !inSide(inner, d));
  if (outerD.some((d) => !inSide(outer, d))) return null;
  const x = splitByDiagonals(inner, innerD);
  const y = x && splitByDiagonals(outer, outerD);
  return x && y ? [...x, ...y] : null;
}

// --- Components: Blender's mesh, curves, points, instances and volumes, as views of the one storage ---------------------

export type Component = "mesh" | "curves" | "points" | "instances" | "volumes";
const COMPONENT_KIND: Record<Exclude<Component, "points">, PrimitiveKind> = { mesh: "polygon", curves: "polyline", instances: "packed", volumes: "volume" };

/** The primitives of a component, in order (empty for `points`). The view selects elements and copies nothing. */
export function componentPrimitives(g: Geometry, component: Component): Int32Array {
  if (component === "points") return new Int32Array(0);
  const kind = PRIMITIVE_KINDS.indexOf(COMPONENT_KIND[component]);
  const out: number[] = [];
  for (let p = 0; p < g.primitiveCount; p++) if (g.primKind[p] === kind) out.push(p);
  return Int32Array.from(out);
}

/** The points a component uses, in order; for `points`, the free points (used by no vertex). */
export function componentPoints(g: Geometry, component: Component): Int32Array {
  const used = new Uint8Array(g.pointCount);
  if (component === "points") {
    for (const p of g.pointOf) used[p] = 1;
    const free: number[] = [];
    for (let p = 0; p < g.pointCount; p++) if (!used[p]) free.push(p);
    return Int32Array.from(free);
  }
  for (const prim of componentPrimitives(g, component)) for (const p of g.primitivePoints(prim)) used[p] = 1;
  const out: number[] = [];
  for (let p = 0; p < g.pointCount; p++) if (used[p]) out.push(p);
  return Int32Array.from(out);
}

// --- Kept: what is worked out from a topology, built once down a chain -----------------------------------------------------

/** One kept result, and the arrays it was worked out from (checked by identity before it is handed back). */
interface Kept {
  pointCount: number;
  pointOf: Int32Array;
  primStart: Int32Array;
  primKind: Uint8Array;
  primClosed: Uint8Array;
  value: unknown;
}
/**
 * Keyed by the array a result came from: `pointOf` for the topology's, the position data for those that need positions
 * too. Several a name, the newest first: geometries that share one array but not the rest (a skin, and a copy of it with
 * a curve added, both fed from one world) each keep theirs instead of evicting the other's.
 */
const kept = new WeakMap<object, Map<string, Kept[]>>();
/** How many results a name keeps for one array. */
const SLOTS = 4;

/**
 * What is worked out from a geometry's topology (its edge table, its point graph), or from its topology and positions
 * (`options.positions`: a triangle tree), kept beside the arrays it came from and handed back while they are unchanged.
 * A derived geometry shares those arrays until it writes them (copy-on-write), so every operator down a chain that
 * leaves the topology alone finds the same graph, built once: two geodesic distances and a network grown after them
 * read one. The arrays are the key (a WeakMap), so a result goes when no geometry holds them, or now with `forgetKept`.
 *
 * Forgetting happens when `writeTopology` or `write` is called on an array this geometry already owns, not when its
 * values change: code that keeps an array from `write` and goes on writing it after asking for a kept result (a tree
 * over its positions) calls `write` again first, or `forgetKept`. Every geo operator writes before it asks.
 *
 * What comes back is shared between every geometry that shares the arrays: read it, never write it.
 */
export function keptOf<T>(g: Geometry, name: string, make: () => T, options: { positions?: boolean } = {}): T {
  const key: object | undefined = options.positions ? g.get("point", "position")?.data : g.pointOf;
  if (!key) return make();
  let row = kept.get(key);
  const slots = row?.get(name);
  const hit = slots?.find((k) => k.pointCount === g.pointCount && k.pointOf === g.pointOf && k.primStart === g.primStart && k.primKind === g.primKind && k.primClosed === g.primClosed);
  if (hit) return hit.value as T;
  const value = make();
  if (!row) kept.set(key, (row = new Map()));
  const entry = { pointCount: g.pointCount, pointOf: g.pointOf, primStart: g.primStart, primKind: g.primKind, primClosed: g.primClosed, value };
  row.set(name, [entry, ...(slots ?? [])].slice(0, SLOTS));
  return value;
}

/**
 * Lets go of everything kept from `g`'s topology and positions (its graphs, its second ring, its triangle tree) for
 * every geometry sharing those arrays: a cache that drops a large world or skin frees them now rather than when the
 * last geometry holding the arrays goes. The next operator to ask builds them again.
 */
export function forgetKept(g: Geometry): void {
  forget(g.pointOf);
  const P = g.get("point", "position");
  if (P) forget(P.data);
}

/** Drops what was kept from an array about to be written in place. */
const forget = (array: object) => kept.delete(array);

// --- Edges: kept per topology, in a fixed order ------------------------------------------------------------------------------

export interface Edges {
  /** Each edge's two points, the lower first. */
  a: Int32Array;
  b: Int32Array;
  /** Each primitive vertex's edge to the next vertex (−1 for an open polyline's last), indexed by vertex. */
  ofVertex: Int32Array;
}

/**
 * The edge table, numbered where each edge first appears walking the primitives in order and each one's vertices
 * (the engine's `polyEdges`). The same topology always gives the same
 * numbers, so edge selections and recorded edits survive a rebuild that leaves the topology alone. Kept per topology
 * (`keptOf`): shared, read only.
 */
export function edgesOf(g: Geometry): Edges {
  return keptOf(g, "edges", () => buildEdges(g));
}

function buildEdges(g: Geometry): Edges {
  const index = new Map<number, number>();
  const a: number[] = [];
  const b: number[] = [];
  const ofVertex = new Int32Array(g.vertexCount).fill(-1);
  const key = (p: number, q: number) => (p < q ? p * 4294967296 + q : q * 4294967296 + p);
  for (let prim = 0; prim < g.primitiveCount; prim++) {
    const kind = g.primKind[prim]!;
    if (kind > 1) continue; // volumes and packed primitives have no edges
    const start = g.primStart[prim]!;
    const end = g.primStart[prim + 1]!;
    const closed = kind === 0 || g.primClosed[prim] === 1;
    for (let v = start; v < end; v++) {
      if (v === end - 1 && !closed) break;
      const next = v === end - 1 ? start : v + 1;
      const p = g.pointOf[v]!;
      const q = g.pointOf[next]!;
      if (p === q) continue;
      const k = key(p, q);
      let e = index.get(k);
      if (e === undefined) {
        e = a.length;
        index.set(k, e);
        a.push(Math.min(p, q));
        b.push(Math.max(p, q));
      }
      ofVertex[v] = e;
    }
  }
  return { a: Int32Array.from(a), b: Int32Array.from(b), ofVertex };
}

// --- Groups and patterns -----------------------------------------------------------------------------------------------------

/** A group's attribute, made when missing. */
export function group(g: Geometry, domain: Domain, name: string): Attribute {
  // Copied first when shared, so writing to it never changes a geometry this one was derived from.
  return g.get(domain, name) ? g.write(domain, name) : g.add(domain, name, { group: true });
}

/**
 * Elements of `domain` a pattern picks, as a mask of 0 and 1: space-separated terms, each a group name (with `*`
 * wildcards), an element number or a range (`3`, `0-9`, `0-9:2` every second), `*` for all; a term starting with `^`
 * takes those away. Terms apply left to right. An empty pattern picks every element.
 */
export function select(g: Geometry, domain: Domain, pattern: string): Uint8Array {
  const n = g.count(domain);
  const mask = new Uint8Array(n);
  const terms = pattern.trim().split(/\s+/).filter(Boolean);
  if (terms.length === 0) return mask.fill(1);
  for (const raw of terms) {
    const off = raw.startsWith("^");
    const term = off ? raw.slice(1) : raw;
    const value = off ? 0 : 1;
    const range = /^(\d+)(?:-(\d+))?(?::(\d+))?$/.exec(term);
    if (range) {
      const from = Number(range[1]);
      const to = range[2] === undefined ? from : Number(range[2]);
      const step = Math.max(1, Number(range[3] ?? 1));
      for (let i = from; i <= Math.min(to, n - 1); i += step) mask[i] = value;
      continue;
    }
    const wildcard = new RegExp(`^${term.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replaceAll("*", ".*")}$`);
    for (const [name, a] of g.attributes[domain]) {
      if (!a.group || !wildcard.test(name)) continue;
      for (let i = 0; i < n; i++) if (a.data[i]) mask[i] = value;
    }
    if (term === "*") mask.fill(value);
  }
  return mask;
}

// --- Interpolation: an element made from others takes every attribute by the model's rules -----------------------------------

/**
 * Writes element `into` of attribute `a` from `sources` with `weights`: floats blend,
 * normals and quaternions blend then normalise (quaternions sign-aligned to the first), integers, groups and strings take
 * the largest weight's source. Skin (`skinIndex` with `skinWeight`) is blended by `blendSkin`, not here. With `to`, the sources are read
 * from `a` and the result written into `to` (an operator's output, of the same storage, size and meaning).
 */
export function blend(a: Attribute, sources: ArrayLike<number>, weights: ArrayLike<number>, into: number, to: Attribute = a): void {
  const s = a.size;
  if (a.storage !== "f32") {
    let best = 0;
    for (let k = 1; k < sources.length; k++) if (weights[k]! > weights[best]!) best = k;
    const from = sources[best]!;
    for (let c = 0; c < s; c++) to.data[into * s + c] = a.data[from * s + c]!;
    return;
  }
  const out = new Float32Array(s);
  for (let k = 0; k < sources.length; k++) {
    const w = weights[k]!;
    let sign = 1;
    if (a.meaning === "quaternion" && k > 0) {
      let d = 0;
      for (let c = 0; c < s; c++) d += a.data[sources[0]! * s + c]! * a.data[sources[k]! * s + c]!;
      if (d < 0) sign = -1;
    }
    for (let c = 0; c < s; c++) out[c]! += w * sign * a.data[sources[k]! * s + c]!;
  }
  if (a.meaning === "normal" || a.meaning === "quaternion") {
    const l = Math.hypot(...out);
    if (l > 0) for (let c = 0; c < s; c++) out[c]! /= l;
  }
  (to.data as Float32Array).set(out, into * s);
}

/** Skin on point `into`, blended per bone from `sources`, the four strongest kept and made to add up to 1; written into `toIndex` and `toWeight` when given. */
export function blendSkin(
  index: Attribute,
  weight: Attribute,
  sources: ArrayLike<number>,
  weights: ArrayLike<number>,
  into: number,
  toIndex: Attribute = index,
  toWeight: Attribute = weight,
): void {
  const per = new Map<number, number>();
  for (let k = 0; k < sources.length; k++)
    for (let c = 0; c < index.size; c++) {
      const w = weight.data[sources[k]! * weight.size + c]! * weights[k]!;
      if (w > 0) per.set(index.data[sources[k]! * index.size + c]!, (per.get(index.data[sources[k]! * index.size + c]!) ?? 0) + w);
    }
  const top = [...per].sort((x, y) => y[1] - x[1]).slice(0, index.size);
  const total = top.reduce((t, [, w]) => t + w, 0) || 1;
  for (let c = 0; c < index.size; c++) {
    toIndex.data[into * index.size + c] = top[c]?.[0] ?? 0;
    toWeight.data[into * weight.size + c] = (top[c]?.[1] ?? 0) / total;
  }
}

// --- Promotion between domains ---------------------------------------------------------------------------------------------

export type Reduce = "mean" | "sum" | "min" | "max" | "first";

/**
 * Attribute `name` of `from` as a new attribute of `to`: point to vertex copies; vertex or
 * primitive to point, or point or vertex to primitive, gathers what touches it and reduces it by `reduce` (default: numbers
 * averaged, integers the first); detail broadcasts; anything to detail reduces by `reduce` (default the mean). A string
 * always takes the first; an integer's mean is rounded.
 * The source is kept; the result is named `as`, or the same name.
 */
export function promote(g: Geometry, name: string, from: Domain, to: Domain, options: { reduce?: Reduce; as?: string } = {}): Attribute {
  const src = g.get(from, name);
  if (!src) throw new Error(`no ${from} attribute "${name}"`);
  const target = options.as ?? name;
  const { storage, size, meaning, origin, group: isGroup, anonymous, strings } = src;
  const out = g.add(to, target, { storage, size, meaning, ...(origin ? { origin } : {}), ...(isGroup ? { group: true } : {}), ...(anonymous ? { anonymous: true } : {}) });
  if (strings) out.strings = strings.slice();
  const n = g.count(to);
  const s = size;
  const copy = (into: number, fromIndex: number) => {
    for (let c = 0; c < s; c++) out.data[into * s + c] = src.data[fromIndex * s + c]!;
  };
  if (from === to) {
    out.data.set(src.data);
    return out;
  }
  if (from === "detail") {
    for (let i = 0; i < n; i++) copy(i, 0);
    return out;
  }
  // How several values become one: as asked; unasked, numbers are averaged, and integers (ids, groups) take the first
  // between points, vertices and primitives but are averaged on the way to the detail, as they always were there. A
  // string's indices are not numbers to add or compare: it always takes the first. An integer's mean is rounded.
  const reduce: Reduce = src.strings ? "first" : (options.reduce ?? (to === "detail" || storage === "f32" ? "mean" : "first"));
  const integer = storage !== "f32";
  // Each element of `to`, the elements of `from` it gathers, reduced by `reduce` (it was averaged or the first whatever
  // `reduce` said, until a min over a film's runs came back as their mean).
  const gather = (each: (into: number, add: (fromIndex: number) => void) => void) => {
    for (let i = 0; i < n; i++) {
      const acc = new Float64Array(s).fill(reduce === "min" ? Infinity : reduce === "max" ? -Infinity : 0);
      let count = 0;
      let first = -1;
      each(i, (f) => {
        if (first < 0) first = f;
        count++;
        if (reduce === "first") return;
        for (let c = 0; c < s; c++) {
          const x = src.data[f * s + c]!;
          acc[c] = reduce === "min" ? Math.min(acc[c]!, x) : reduce === "max" ? Math.max(acc[c]!, x) : acc[c]! + x;
        }
      });
      if (count === 0) continue;
      if (reduce === "first") copy(i, first);
      else
        for (let c = 0; c < s; c++) {
          const v = reduce === "mean" ? acc[c]! / count : acc[c]!;
          out.data[i * s + c] = integer && reduce === "mean" ? Math.round(v) : v;
        }
    }
  };
  if (to === "detail") {
    const m = g.count(from);
    for (let c = 0; c < s; c++) {
      let v = reduce === "min" ? Infinity : reduce === "max" ? -Infinity : 0;
      for (let i = 0; i < m; i++) {
        const x = src.data[i * s + c]!;
        if (reduce === "first") {
          v = x;
          break;
        }
        v = reduce === "min" ? Math.min(v, x) : reduce === "max" ? Math.max(v, x) : v + x;
      }
      out.data[c] = reduce === "mean" && m > 0 ? (integer ? Math.round(v / m) : v / m) : m === 0 ? 0 : v;
    }
    return out;
  }
  if (from === "point" && to === "vertex") {
    for (let v = 0; v < g.vertexCount; v++) copy(v, g.pointOf[v]!);
    return out;
  }
  if (from === "vertex" && to === "point") {
    const byPoint: number[][] = Array.from({ length: g.pointCount }, () => []);
    for (let v = 0; v < g.vertexCount; v++) byPoint[g.pointOf[v]!]!.push(v);
    gather((p, add) => byPoint[p]!.forEach(add));
    return out;
  }
  if (from === "primitive" && to === "point") {
    const byPoint: number[][] = Array.from({ length: g.pointCount }, () => []);
    for (let prim = 0; prim < g.primitiveCount; prim++) for (const p of new Set(g.primitivePoints(prim))) byPoint[p]!.push(prim);
    gather((p, add) => byPoint[p]!.forEach(add));
    return out;
  }
  if (from === "primitive" && to === "vertex") {
    for (let prim = 0; prim < g.primitiveCount; prim++) for (let v = g.primStart[prim]!; v < g.primStart[prim + 1]!; v++) copy(v, prim);
    return out;
  }
  if ((from === "point" || from === "vertex") && to === "primitive") {
    gather((prim, add) => {
      for (let v = g.primStart[prim]!; v < g.primStart[prim + 1]!; v++) add(from === "point" ? g.pointOf[v]! : v);
    });
    return out;
  }
  throw new Error(`promoting from ${from} to ${to} is not built`);
}

/** The field of the volume primitive called `name` (the first, when several are), or undefined. */
export function volumeOf(g: Geometry, name: string): SparseField | undefined {
  const k = volumesOf(g).find((v) => v.name === name);
  return k?.field;
}

/** Every volume primitive: its number, `name` (`""` when it has none), field and `iso` (undefined when it has none). */
export function volumesOf(g: Geometry): { primitive: number; name: string; field: SparseField; iso?: number }[] {
  const volume = g.get("primitive", "volume");
  const name = g.get("primitive", "name");
  const iso = g.get("primitive", "iso");
  const out: { primitive: number; name: string; field: SparseField; iso?: number }[] = [];
  if (!volume) return out;
  for (let q = 0; q < g.primitiveCount; q++) {
    if (g.primKind[q] !== 2) continue;
    const field = g.volumes[volume.data[q]!];
    if (field) out.push({ primitive: q, name: name?.strings ? name.strings[name.data[q]!] ?? "" : "", field, ...(iso ? { iso: iso.data[q * iso.size]! } : {}) });
  }
  return out;
}

// --- Checks ------------------------------------------------------------------------------------------------------------------

/** What is wrong with a geometry, or an empty list: array lengths, indices in range, packed and volume primitives, finite positions. */
export function problems(g: Geometry): string[] {
  const out: string[] = [];
  if (g.primStart.length !== g.primitiveCount + 1) out.push("primStart is not one longer than the primitives");
  if (g.primStart[g.primitiveCount] !== g.vertexCount) out.push("primStart does not end at the vertex count");
  if (g.primClosed.length !== g.primitiveCount) out.push("primClosed does not match the primitives");
  for (const p of g.pointOf) if (p < 0 || p >= g.pointCount) {
    out.push(`a vertex uses point ${p}, past ${g.pointCount}`);
    break;
  }
  for (const d of DOMAINS)
    for (const [name, a] of g.attributes[d]) {
      if (a.data.length !== g.count(d) * a.size) out.push(`${d} attribute "${name}" has ${a.data.length} values for ${g.count(d)} × ${a.size}`);
      if (a.strings) for (const k of a.data) if (k < 0 || k >= a.strings.length) {
        out.push(`${d} attribute "${name}" points past its strings`);
        break;
      }
    }
  const instance = g.get("primitive", "instance");
  for (let q = 0; q < g.primitiveCount; q++) {
    if (g.primKind[q] !== 3) continue;
    if (g.primStart[q + 1]! - g.primStart[q]! !== 1) {
      out.push(`packed primitive ${q} has ${g.primStart[q + 1]! - g.primStart[q]!} vertices, not one`);
      break;
    }
    const k = instance?.data[q];
    if (k === undefined || k < 0 || k >= g.packed.length) {
      out.push(`packed primitive ${q} places geometry ${k ?? "(no instance attribute)"}, past the ${g.packed.length} packed`);
      break;
    }
  }
  if (g.packed.includes(g)) out.push("a geometry packs itself");
  const volume = g.get("primitive", "volume");
  for (let q = 0; q < g.primitiveCount; q++) {
    if (g.primKind[q] !== 2) continue;
    if (g.primStart[q + 1] !== g.primStart[q]) {
      out.push(`volume primitive ${q} has ${g.primStart[q + 1]! - g.primStart[q]!} vertices, not none`);
      break;
    }
    const k = volume?.data[q];
    if (k === undefined || k < 0 || k >= g.volumes.length) {
      out.push(`volume primitive ${q} holds field ${k ?? "(no volume attribute)"}, past the ${g.volumes.length} volumes`);
      break;
    }
  }
  const P = g.get("point", "position");
  if (P) for (const x of P.data) if (!Number.isFinite(x)) {
    out.push("a position is not finite");
    break;
  }
  return out;
}
