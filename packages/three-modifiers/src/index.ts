// 3ds Max's modifiers for three.js geometry.
//
//   await loadModifiers();
//   const bent = applyModifiers(new BoxGeometry(2, 6, 2, 4, 16, 4), [
//     { type: "bend", angle: 60, axis: "y" },
//     { type: "turbosmooth", iterations: 1 },
//   ]);
//
// Each modifier is the one the open-formats .max reader evaluates, checked vertex by vertex
// against what 3ds Max itself produces: Bend, Twist, Taper,
// TurboSmooth and MeshSmooth (Catmull–Clark), Symmetry, Shell, UVW Map, Mirror, Push, FFD, XForm
// and Cap Holes. The work runs in WebAssembly (crates/geometry-wasm); the input geometry is left
// untouched.
//
// For an editor, ModifierStack keeps every level of a stack, so changing one modifier runs the
// stack again from there up; modifierParameters describes each modifier's settings as data.
import { BufferAttribute, BufferGeometry, type Matrix4 } from "three";

import { modifierParameters } from "./modifier-parameters.ts";
import init, { noiseVolume as wasmNoiseVolume, takePanic, ConformSurface, ConformTargets, editSpline as editSplineJson, evaluate, PolyMesh, polyOperations as operationList, SdfField, SdfFields, sdfShapesFields, sdfSurfaceNets, sdfTrianglesField, shapeFromSettings, shapePoints as shapePointsJson, type Evaluated } from "../pkg/open_formats_geometry_wasm.js";

export { modifierParameters, primitiveParameters, shapeParameters, type ModifierSpec, type ParameterSpec } from "./parameters.ts";
export { arrayAlongPath, framesAlongPath, type AlongPathOptions } from "./path.ts";
export { simplify, simplifyArrays, type ArrayMesh, type SimplifiedArrays, type SimplifyOptions } from "./simplify.ts";
import { simplifyArrays } from "./simplify.ts";
import { carry, type Carried } from "./carry.ts";

// In Node, where fetch cannot read a local file, the WebAssembly is read from disk instead; in
// browsers, init() fetches it beside this module. A runtime that offers node:fs without the file
// (a Worker with Node compatibility) falls back to fetching. Workers are not a supported target.
function nodeWasm(path: string): { module_or_path: Uint8Array } | undefined {
  const process = (globalThis as { process?: { getBuiltinModule?: (id: string) => unknown } }).process;
  const fs = process?.getBuiltinModule?.("node:fs") as { readFileSync(path: URL): Uint8Array } | undefined;
  if (!fs) return undefined;
  try {
    return { module_or_path: fs.readFileSync(new URL(path, import.meta.url)) };
  } catch {
    return undefined;
  }
}

import type { Axis, BooleanOperand, Extent, Matrix, ModContext, Modifier, PolyEditStep, PolyLevel, Primitive, ShapeSettings, SplineEditStep, SplineKnot, SplineLevel, SplineShape, SubSelectionSpec, SweepSection, Vec3 } from "./types.ts";

export type { Axis, BooleanOperand, ModContext, Modifier, PolyEditStep, PolyLevel, Primitive, ShapeSettings, SplineEditStep, SplineKnot, SplineLevel, SplineShape, SubSelectionSpec, SweepSection, LoftShape, LoftCurve } from "./types.ts";

/**
 * What a call into the engine died of: a WebAssembly trap ("unreachable") after a Rust panic, as the panic's own message and
 * place, named for `what` ("Chamfer: internal error (no entry found for key, chamfer.rs:755)"); any other error, its
 * message. 2026-12-13: a Chamfer's panic reached its panel as "unreachable".
 */
function failure(error: unknown, what?: string): string {
  const panic = takePanic();
  if (panic) return `${what ? `${what}: ` : ""}internal error (${panic})`;
  return error instanceof Error ? error.message : String(error);
}

/** A shape's splines from its settings, as Max's Create panel builds them. */
export function shapeFrom(settings: ShapeSettings): SplineShape {
  return JSON.parse(shapeFromSettings(JSON.stringify(settings))) as SplineShape;
}

export interface SplineEditResult {
  shape: SplineShape;
  /** For `smartExtrude`: whether the sweep crossed the outline, so a Boolean made the result. */
  boolean?: boolean;
  /** For `smartExtrude`: why it did less than it might have (the splines it met overlap, so only the dragged one was used). */
  note?: string;
  /** What `detach` took away. */
  detached?: SplineShape;
}

/**
 * One Editable Spline operation; the shape given is left as it was. `request` holds `{ op, level, selection,
 * ...settings }`, the selection `[spline, knot or segment]` pairs at vertex and segment level and spline
 * numbers at spline level. A move is `offset: [x, y, z]`, or `matrix` (rows, as `gizmo`) for Rotate and Scale.
 *
 * - refine `{ t }` (segment), divide `{ count }` (segment), break (vertex), makeFirst (vertex), setType `{ kind }` (vertex), setHandles `{ in, out }` (one knot), move (vertex, segment);
 * - delete (any level), reverse, close, open (spline), outline `{ amount }` (spline; positive to the left of its direction), detach (spline), attach `{ shape }`;
 * - weld `{ threshold }` and fuse (vertex), fillet `{ amount }` and chamfer `{ amount }` (vertex);
 * - boolean `{ operation: "union" | "subtract" | "intersect" }` (the first two splines of the selection; curves come back as straight pieces at the shape's steps);
 * - extrude (Shift+drag: segment or vertex; a segment run moves and straight segments join it to where it was), cloneSegments (Ctrl+Shift+drag);
 * - smartExtrude `{ offset }` (segment, on a closed spline): as extrude until the moved segments cross the outline, then the area they swept is joined to it (dragged out) or cut from it (dragged in), so a cut right through leaves two outlines. The shape's other closed splines that the sweep meets join in, holes and islands by nesting: each segment cuts where the area lies just past it on the drag's side, else joins, and those splines come back as the result's outlines and holes, straight pieces at the shape's steps. When two of them cross, only the dragged spline is used and `note` says so. Max's own Shift+drag has no such Boolean: this follows its polygon-level Smart Extrude.
 */
export function editSpline(shape: SplineShape, request: SplineEditStep): SplineEditResult {
  return JSON.parse(editSplineJson(JSON.stringify(shape), JSON.stringify(request))) as SplineEditResult;
}

/** Each spline stepped into points, as Max steps it: `points` is x y z, one after another; a closed spline does not repeat its first. */
export function shapePoints(shape: SplineShape): { closed: boolean; points: number[] }[] {
  return JSON.parse(shapePointsJson(JSON.stringify(shape))) as { closed: boolean; points: number[] }[];
}

/** An operand's mesh, as the stack holds it. */
interface Operand {
  bytes: Uint8Array;
  mesh: PolyMesh;
  matrix: Float32Array;
  /** Changes whenever the mesh or the matrix does, so a step made with an older one is known stale. */
  version: number;
}

/** One operand's step of a Boolean, kept so that a change to a later operand starts from here. */
interface BooleanStep {
  id: string;
  op: BooleanOperand["op"];
  /** The operand's version it was made with; -1 for an operand not set. */
  version: number;
  /** What the step left; null when the operand was passed over (the step before's stands). */
  /** How it was made: `clean` and `selectSeam` as they were, so changing either makes it again. */
  mode: string;
  mesh: PolyMesh | null;
  problem: string | null;
}

/** The selection as it leaves a row of the stack. */
export interface StackSelection {
  level: PolyLevel;
  /** What is picked at the level, after expanding border and element. */
  indices: Uint32Array;
  /** Per vertex: 1 where picked, soft selection's falloff around, 0 elsewhere. */
  weights: Float32Array;
}

export interface ConformOptions {
  /** The way the points move to meet the target; left out, each goes to the nearest point of it. */
  along?: readonly [number, number, number];
  /** How far each point stands off the surface it lands on, along that surface's normal (0 by default). */
  standOff?: number;
  /**
   * How far to look: along `along`, this far either side of the point, so a point already below the surface comes
   * back up to it; for the nearest point, no further than this. Unlimited by default.
   */
  reach?: number;
  /**
   * The target's attributes to take where each point lands, blended across the triangle's three corners by where it
   * landed. `skinIndex` and `skinWeight` go together: the four strongest bones of the three corners, weights summed
   * and made to add up to 1.
   */
  carry?: readonly string[];
}

/**
 * A target made ready for `conform` once, for every piece laid on it: its search structure is built here. `dispose()`
 * frees it. `search: "sah"` builds the structure by surface area: two to three times as long to build, up to twice as
 * fast to search on an uneven scene (a room of furniture), so worth it when many points land on one target.
 */
export class ConformTarget {
  readonly geometry: BufferGeometry;
  readonly corners: Uint32Array;
  #positions: Float32Array;
  #surface: ConformSurface | null = null;
  /** As a Conform modifier's target, in its own space: made ready once, placed by a matrix each time it is used. */
  #prepared: ConformTargets | null = null;
  #disposed = false;
  /** Searches over part of the body, by key (`subset`). */
  #subsets = new Map<string, { surface: ConformSurface; triangles: Uint32Array } | null>();
  #all: Uint32Array | null = null;
  #grids = new Map<number, Map<string, number[]>>();
  #sah: boolean;
  constructor(geometry: BufferGeometry, options: { search?: "median" | "sah" } = {}) {
    this.#sah = options.search === "sah";
    const position = geometry.getAttribute("position");
    if (!position) throw new Error("ConformTarget: the geometry has no position attribute");
    this.geometry = geometry;
    this.corners = geometry.index ? Uint32Array.from(geometry.index.array as ArrayLike<number>) : new Uint32Array();
    this.#positions = Float32Array.from(position.array as ArrayLike<number>);
  }
  #surfaceOf(corners: Uint32Array): ConformSurface {
    return this.#sah ? ConformSurface.withSah(this.#positions, corners) : new ConformSurface(this.#positions, corners);
  }
  /** Ten numbers a point (see the WebAssembly's `conformLandings`). */
  landings(points: Float32Array, along: Float32Array, reach: number): Float32Array {
    if (this.#disposed) throw new Error("ConformTarget: used after dispose()");
    this.#surface ??= this.#surfaceOf(this.corners);
    return this.#surface.landings(points, along, reach);
  }
  /**
   * This target as a Conform modifier's, in its own space: one search structure however it is placed (a stack passes
   * its matrix each time). Owned by the target: `dispose()` frees it.
   */
  prepared(): ConformTargets {
    if (this.#disposed) throw new Error("ConformTarget: used after dispose()");
    if (!this.#prepared) {
      this.#prepared = new ConformTargets();
      if (this.#sah) this.#prepared.useSah();
      this.#prepared.addTriangles(this.#positions, this.corners, Float32Array.from([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]));
    }
    return this.#prepared;
  }
  /**
   * A search over only the triangles `keep` passes (by triangle number), made once per `key` and kept: its
   * `landings` number triangles in its own list, `triangles` maps them back. `null` when it keeps none.
   */
  subset(key: string, keep: (triangle: number) => boolean, count: number): { landings: (points: Float32Array, along: Float32Array, reach: number) => Float32Array; triangles: Uint32Array } | null {
    if (this.#disposed) throw new Error("ConformTarget: used after dispose()");
    if (key === "") {
      const all = this.#all ??= Uint32Array.from({ length: count }, (_, t) => t);
      return { landings: (p, a, r) => this.landings(p, a, r), triangles: all };
    }
    let known = this.#subsets.get(key);
    if (known === undefined) {
      const kept: number[] = [];
      for (let t = 0; t < count; t++) if (keep(t)) kept.push(t);
      if (kept.length === 0) known = null;
      else {
        const corners = new Uint32Array(kept.length * 3);
        kept.forEach((t, n) => {
          for (let k = 0; k < 3; k++) corners[n * 3 + k] = this.corners.length > 0 ? this.corners[t * 3 + k]! : t * 3 + k;
        });
        known = { surface: this.#surfaceOf(corners), triangles: Uint32Array.from(kept) };
      }
      this.#subsets.set(key, known);
    }
    if (!known) return null;
    const surface = known.surface;
    return { landings: (p, a, r) => surface.landings(p, a, r), triangles: known.triangles };
  }

  /** The body's vertices in cells `size` wide, made once per size and kept: those within `size` of a point. */
  vertexGrid(size: number): { near: (x: number, y: number, z: number) => number[]; x: (v: number) => number; y: (v: number) => number; z: (v: number) => number } {
    const p = this.#positions;
    let cells = this.#grids.get(size);
    if (!cells) {
      cells = new Map();
      for (let v = 0; v < p.length / 3; v++) {
        const key = `${Math.floor(p[v * 3]! / size)},${Math.floor(p[v * 3 + 1]! / size)},${Math.floor(p[v * 3 + 2]! / size)}`;
        let list = cells.get(key);
        if (!list) cells.set(key, (list = []));
        list.push(v);
      }
      this.#grids.set(size, cells);
    }
    const grid = cells;
    return {
      near: (x, y, z) => {
        const out: number[] = [];
        const [cx, cy, cz] = [Math.floor(x / size), Math.floor(y / size), Math.floor(z / size)];
        for (let i = -1; i <= 1; i++) for (let j = -1; j <= 1; j++) for (let k = -1; k <= 1; k++) out.push(...(grid.get(`${cx + i},${cy + j},${cz + k}`) ?? []));
        return out;
      },
      x: (v) => p[v * 3]!,
      y: (v) => p[v * 3 + 1]!,
      z: (v) => p[v * 3 + 2]!,
    };
  }

  dispose(): void {
    this.#surface?.free();
    this.#surface = null;
    this.#prepared?.free();
    this.#prepared = null;
    for (const s of this.#subsets.values()) s?.surface.free();
    this.#subsets.clear();
    this.#grids.clear();
    this.#disposed = true;
  }
}

/**
 * A copy of `geometry` laid onto `target` (both in the same space): every point moved to where it lands, standing
 * `standOff` off, with the target's attributes named in `carry` taken there. A point that lands nowhere stays where it
 * was and keeps its own attributes (or zeros). Normals are worked out again when the geometry has them. For tarps,
 * drapes, decals, and pieces worn on a body (`carry: ["skinIndex", "skinWeight"]`). Call `loadModifiers()` first; for
 * many pieces on one target, pass a `ConformTarget` made once.
 */
export function conform(geometry: BufferGeometry, onto: BufferGeometry | ConformTarget, options: ConformOptions = {}): BufferGeometry {
  const position = geometry.getAttribute("position");
  if (!position) throw new Error("conform: the geometry has no position attribute");
  // A plain geometry is made ready for this call only; a ConformTarget is reused.
  const prepared = onto instanceof ConformTarget ? onto : new ConformTarget(onto);
  const target = prepared.geometry;
  const corners = prepared.corners;
  let landings: Float32Array;
  try {
    landings = prepared.landings(
      Float32Array.from(position.array as ArrayLike<number>),
      options.along ? Float32Array.from(options.along) : new Float32Array(),
      options.reach ?? Number.MAX_VALUE,
    );
  } finally {
    if (prepared !== onto) prepared.dispose();
  }
  const corner = (triangle: number, k: number) => (corners.length > 0 ? corners[triangle * 3 + k]! : triangle * 3 + k);
  const out = geometry.clone();
  const count = position.count;
  const moved = new Float32Array(count * 3);
  const standOff = options.standOff ?? 0;
  for (let i = 0; i < count; i++) {
    const at = i * 10;
    if (landings[at]! < 0) {
      moved.set([position.getX(i), position.getY(i), position.getZ(i)], i * 3);
      continue;
    }
    for (let k = 0; k < 3; k++) moved[i * 3 + k] = landings[at + 4 + k]! + landings[at + 7 + k]! * standOff;
  }
  out.setAttribute("position", new BufferAttribute(moved, 3));
  const carry = new Set(options.carry ?? []);
  const skinIndex = target.getAttribute("skinIndex");
  const skinWeight = target.getAttribute("skinWeight");
  if ((carry.has("skinIndex") || carry.has("skinWeight")) && skinIndex && skinWeight) {
    const indices = new Uint16Array(count * 4);
    const weights = new Float32Array(count * 4);
    const own = [geometry.getAttribute("skinIndex"), geometry.getAttribute("skinWeight")];
    for (let i = 0; i < count; i++) {
      const at = i * 10;
      const triangle = landings[at]!;
      if (triangle < 0) {
        for (let j = 0; j < 4; j++) {
          indices[i * 4 + j] = own[0] ? own[0].getComponent(i, j) : 0;
          weights[i * 4 + j] = own[1] ? own[1].getComponent(i, j) : 0;
        }
        continue;
      }
      const sum = new Map<number, number>();
      for (let k = 0; k < 3; k++) {
        const c = corner(triangle, k);
        for (let j = 0; j < 4; j++) {
          const w = skinWeight.getComponent(c, j) * landings[at + 1 + k]!;
          if (w > 0) sum.set(skinIndex.getComponent(c, j), (sum.get(skinIndex.getComponent(c, j)) ?? 0) + w);
        }
      }
      const strongest = [...sum].sort((a, b) => b[1] - a[1]).slice(0, 4);
      const total = strongest.reduce((t, [, w]) => t + w, 0) || 1;
      strongest.forEach(([bone, w], j) => {
        indices[i * 4 + j] = bone;
        weights[i * 4 + j] = w / total;
      });
    }
    out.setAttribute("skinIndex", new BufferAttribute(indices, 4));
    out.setAttribute("skinWeight", new BufferAttribute(weights, 4));
  }
  for (const name of carry) {
    if (name === "skinIndex" || name === "skinWeight") continue;
    const source = target.getAttribute(name);
    if (!source) continue;
    const size = source.itemSize;
    const own = geometry.getAttribute(name);
    const values = new Float32Array(count * size);
    for (let i = 0; i < count; i++) {
      const at = i * 10;
      const triangle = landings[at]!;
      for (let j = 0; j < size; j++) {
        if (triangle < 0) {
          values[i * size + j] = own && own.itemSize === size ? own.getComponent(i, j) : 0;
          continue;
        }
        let v = 0;
        for (let k = 0; k < 3; k++) v += source.getComponent(corner(triangle, k), j) * landings[at + 1 + k]!;
        values[i * size + j] = v;
      }
    }
    out.setAttribute(name, new BufferAttribute(values, size, source.normalized));
  }
  if (out.getAttribute("normal")) out.computeVertexNormals();
  out.computeBoundingBox();
  out.computeBoundingSphere();
  return out;
}

/** A primitive as three.js geometry, built as 3ds Max builds it (Z up, as Max's own axes). */
export function primitiveGeometry(primitive: Primitive): BufferGeometry {
  const mesh = PolyMesh.primitive(JSON.stringify(primitive));
  try {
    const result = mesh.buffers(30);
    try {
      return toGeometry(result);
    } finally {
      result.free();
    }
  } finally {
    mesh.free();
  }
}

/** One Editable Poly operation the engine does, the levels it works at, and whether its result is checked against 3ds Max's own (the same vertices, polygons and edges in the same order). */
export interface PolyOperation {
  op: string;
  levels: PolyLevel[];
  checked: boolean;
}

/** The Editable Poly operations `editPoly` takes, with their levels. */
export function polyOperationList(): PolyOperation[] {
  return JSON.parse(operationList()) as PolyOperation[];
}

/** The names of the Editable Poly operations `editPoly` takes. */
export function polyOperations(): string[] {
  return polyOperationList().map((o) => o.op);
}

export interface PolyEditResult {
  /** The new mesh as bytes, with its edges in Max's numbering (`ModifierStack.fromMesh` and `editPoly` take them). */
  mesh: Uint8Array;
  level: PolyLevel;
  /** What is selected after it, as 3ds Max leaves it: the polygons an Extrude lifted, the edges a Cap closed. */
  selection: number[];
  /** Whether this operation is checked against 3ds Max's own result. */
  checked: boolean;
  /** Detach's part, as mesh bytes for a new object (in the same object space). */
  detached?: Uint8Array;
}

/**
 * One Editable Poly operation on a mesh given as bytes. `request` is JSON: `{ op, level, selection, ...settings }`, the selection as indices at the level (edges in `polyEdges`' numbering). Settings, Edit Poly's defaults when left out:
 *
 * - remove (edge) `{ clean }`: with clean (Ctrl), the chosen edges' vertices left with two edges go too;
 * - setSmoothing (polygon, element; `set` and `clear` as bit masks), autoSmooth (polygon, element; `threshold` degrees)
 * - delete (any level; `isolated` true at polygon level), flip (polygon, element), cap (border), remove (edge), clone (border edges, as shift-dragging them), setMaterial `{ id }` (0-based);
 * - extrude: at polygon level `{ type: "group" | "local" | "polygon", height }`, at vertex and edge level `{ height, width }`;
 * - bevel `{ type, height, outline }`, inset `{ type: "group" | "polygon", amount }`, outline `{ amount }` (polygon);
 * - connect: at vertex level, at edge level `{ segments, pinch, slide }` (pinch and slide in Max's whole-number units);
 * - move (vertex) `{ offsets: [dx, dy, dz, …] }`, one offset per listed vertex, in object space; the selection comes back as given;
 * - chamfer (edge) `{ type: "standard" | "quad", amount, segments, open }` (open: Standard only): `amount` is how far each new point goes along the edges beside the chamfered one, as in Max (a cube's edge chamfered 0.1 loses 0.1 from each face); one segment is Max's item for item, more go through the Chamfer modifier's code (its points, numbered our way); edges may meet; one on an open border is refused;
 * - weld (vertex) `{ threshold }`, targetWeld (vertex) `{ target }` (the selection's first vertex onto it), collapse (any level), remove (vertex, as well as edge);
 * - insertVertex: at edge level `{ t }` along the selection's first edge from its first vertex, at polygon level `{ point: [x, y, z] }` or `{ weights }` per corner;
 * - makePlanar (any level) `{ axis?: "x" | "y" | "z" }`, tessellate (polygon) `{ by: "edge" | "face" }`;
 * - slice `{ plane: { point, normal }, split }`, the selected polygons at polygon level, else the whole mesh;
 * - bridge `{ segments, threshold }` (degrees, 45): two polygons, the borders holding the selected edges, or two open edges `[first, second]` as Max's BridgeEdges takes them;
 * - hinge (one polygon) `{ hinge: edge, angle, segments }`, angle in degrees, positive toward the polygon's normal;
 * - meshSmooth (any level): one iteration on the polygons using the selection's vertices;
 * - detach `{ asClone }`: the selected polygons (at vertex and edge level, the polygons all of whose corners are selected) come back as `detached`, and go unless `asClone`;
 * - attach `{ mesh }`: another mesh's bytes (as `toBytes` writes them, in this object's space) as base64, appended;
 * - cut `{ points: [{ polygon, point: [x, y, z] }, …] }`: point to point across the polygons; a point on a corner or side snaps to it;
 * - smartExtrude (polygon) `{ height }` along the polygons' average normal, negative inward: the plain extrude unless the sweep meets the mesh, then a Boolean carve (in) or join (out) on a closed mesh. Not checked against Max.
 */
export function editPoly(bytes: Uint8Array, request: string): PolyEditResult {
  const mesh = PolyMesh.fromBytes(bytes);
  try {
    const edited = mesh.edit(request);
    try {
      const next = edited.takeMesh()!;
      try {
        // Guarded: a pkg built before Detach has no such field.
        const detached = (edited.detached as Uint8Array | undefined) ?? new Uint8Array();
        return { mesh: next.toBytes(), level: edited.level as PolyLevel, selection: Array.from(edited.selection), checked: edited.checked, ...(detached.length ? { detached } : {}) };
      } finally {
        next.free();
      }
    } finally {
      edited.free();
    }
  } finally {
    mesh.free();
  }
}

/** A mesh's edges as 3ds Max numbers them, `[a, b]` vertex pairs: what Editable Poly's edge selections count. */
export function polyEdges(bytes: Uint8Array): [number, number][] {
  const mesh = PolyMesh.fromBytes(bytes);
  try {
    const flat = mesh.edges();
    const out: [number, number][] = [];
    for (let i = 0; i < flat.length; i += 2) out.push([flat[i]!, flat[i + 1]!]);
    return out;
  } finally {
    mesh.free();
  }
}

/** A primitive as mesh bytes, built as 3ds Max builds it, with Max's edge numbering: the start of an Editable Poly. */
export function primitiveBytes(primitive: Primitive): Uint8Array {
  const mesh = PolyMesh.primitive(JSON.stringify(primitive));
  try {
    return mesh.toBytes();
  } finally {
    mesh.free();
  }
}

/** An FFD lattice with nothing moved: `size`³ points evenly over 0 to 1, x slowest, z fastest. */
export function restingLattice(size: 2 | 3 | 4): Vec3[] {
  const points: Vec3[] = [];
  for (let i = 0; i < size; i++) for (let j = 0; j < size; j++) for (let k = 0; k < size; k++) points.push([i / (size - 1), j / (size - 1), k / (size - 1)]);
  return points;
}

export interface ApplyOptions {
  /** Faces meeting at less than this angle (degrees) are shaded smoothly, on geometry without smoothing groups. 30 by default. */
  smoothing?: number;
  /**
   * A selection of faces for the stack to start from, as a Poly Select would pass up: one entry per triangle of the
   * geometry (its index three at a time, or its positions three at a time without one), true or non-zero where
   * picked. Push moves only the picked faces' vertices; Shell shells the picked faces as a piece of their own,
   * beside the rest. Two triangles picked differently never become one quad.
   */
  faces?: ArrayLike<boolean | number>;
  /**
   * The stack's own space, as a matrix from it to the geometry's: the geometry is taken into it (through the inverse),
   * the stack runs there, and the result comes back (normals with it). For a stack that runs as Max runs it, in the
   * object's space about its pivot with z up: `compose(pivot position, pivot rotation, 1) · makeRotationX(-π / 2)`.
   * Gizmos, centres and a Boolean operand's matrix are in the stack's space. A frame that mirrors is refused.
   */
  frame?: Matrix4;
  /**
   * Other objects a Boolean or a Conform in `modifiers` names, by id: each a geometry, or for a Conform a `ConformTarget`
   * made once for many pieces (its search structure kept), with the matrix taking it into this geometry's space, the
   * space `geometry` is given in (identity when left out; with `frame`, still this geometry's space: the frame is
   * applied to it here). Only `applyModifiers` reads it; a `ModifierStack` takes its operands from `setOperand` and
   * `setConformTarget`, in the stack's own space.
   */
  operands?: Readonly<Record<string, { geometry: BufferGeometry; matrix?: Matrix4 } | { target: ConformTarget; matrix?: Matrix4 }>>;
}

/** The geometry taken into a stack's frame: itself without one. */
function intoFrame(geometry: BufferGeometry, frame: Matrix4 | undefined): BufferGeometry {
  if (!frame) return geometry;
  if (frame.determinant() <= 0) throw new Error("frame: a matrix that mirrors or flattens is refused");
  return geometry.clone().applyMatrix4(frame.clone().invert());
}

/** A result brought back out of a stack's frame. */
function outOfFrame(out: BufferGeometry, frame: Matrix4 | undefined): BufferGeometry {
  if (frame) out.applyMatrix4(frame);
  return out;
}

let ready: Promise<unknown> | undefined;

/** Loads the WebAssembly module once; `applyModifiers` and `ModifierStack` need it loaded. */
export function loadModifiers(): Promise<unknown> {
  ready ??= init(nodeWasm("../pkg/open_formats_geometry_wasm_bg.wasm"));
  return ready;
}

/**
 * The engine's field kernels (crates/geometry/src/sdf.rs) for @open-formats/geo: `useKernels(fieldKernels())` after
 * `loadModifiers()`, and geo's `trianglesField`, `signByFlood`, `shapesFields` and `surfaceNets` run in WebAssembly, giving the same fields and
 * surfaces faster.
 */
export function fieldKernels() {
  return { SdfField, SdfFields, sdfShapesFields, sdfSurfaceNets, sdfTrianglesField, simplifyArrays };
}

/**
 * The engine's noise kernel for @open-formats/shading (crates/geometry/src/noise.rs): `useShadingKernels(shadingKernels())`
 * after `loadModifiers()`, and its `bakeNoiseVolume` runs in WebAssembly, giving the same texels as its TypeScript
 * reference (both held to the same golden bits).
 */
export function shadingKernels() {
  return {
    // The wasm takes u32s, which truncate: octaves are rounded and held to 1..12 here, as the reference takes them.
    noiseVolume: (size: number, period: number, kind: string, octaves: number, gain: number, seed: number) =>
      wasmNoiseVolume(size, period, kind, Math.min(12, Math.max(1, Math.round(octaves))), gain, seed >>> 0),
  };
}

/** The result's counts, in `geometry.userData.modifiers`. */
export interface ModifiedData {
  polygons: number;
  /** Polygon borders as vertex index pairs, for drawing the cage. */
  edges: Uint32Array;
}

/** Bones a point may take its skin from: `only` these, or `not` these. A body triangle counts when each of its corners' strongest bone does. */
export interface BoneMask {
  only?: readonly number[];
  not?: readonly number[];
}

export interface SkinWrapOptions {
  /**
   * No further than this from the body: a point further keeps its own skin, or, when it has none, takes the nearest
   * point's at any distance (a vertex bound to no bone would fall to the skeleton's origin). Unlimited by default.
   * `userData.skinWrap.landed` says which points landed within it.
   */
  reach?: number;
  /** The attributes to take (skinIndex and skinWeight by default; add "color" or any other the body has). */
  carry?: readonly string[];
  /**
   * The bones each point may take skin from: one mask for every point, or a mask per point (`undefined` for none).
   * A hip that would take the forearm hanging beside it is given `{ not: [forearm, hand] }`. Each distinct mask's
   * search is made once and kept on a `ConformTarget`.
   */
  bones?: BoneMask | ((point: number) => BoneMask | undefined);
  /**
   * Skin blended from every body vertex within this distance of where the point lands, each weighted
   * (1 − (d / falloff)²)², rather than from the one triangle it lands on: softens a hard seam in the body's skin (an
   * arm capped inside the trunk). Vertices the mask leaves out are left out here too. 0 (the default) for none.
   */
  falloff?: number;
}

/**
 * A copy of `geometry` with the body's skin weights taken from where each point is nearest `body`, where it stands,
 * without moving it: clothes, armour and implants built around a body bound to its bones. Each point blends the three
 * corners of the triangle it is nearest by where it falls on it (or, with `falloff`, every vertex near there),
 * keeping the four strongest bones. Ours, simpler than Max's Skin Wrap; a piece that crosses a gap in the body
 * (between the legs) can take the wrong side, so give it `bones` or `reach`. `userData.skinWrap.landed` has a 1 for
 * each point that landed within `reach` and a 0 for one that kept its own skin or took the nearest at any distance.
 * Call `loadModifiers()` first; pass a `ConformTarget` made once for many pieces on one body.
 */
export function skinWrap(geometry: BufferGeometry, body: BufferGeometry | ConformTarget, options: SkinWrapOptions = {}): BufferGeometry {
  const position = geometry.getAttribute("position");
  if (!position) throw new Error("skinWrap: the geometry has no position attribute");
  const prepared = body instanceof ConformTarget ? body : new ConformTarget(body);
  try {
    const target = prepared.geometry;
    const skinIndex = target.getAttribute("skinIndex");
    const skinWeight = target.getAttribute("skinWeight");
    const carried = options.carry ?? ["skinIndex", "skinWeight"];
    const wantsSkin = carried.includes("skinIndex") || carried.includes("skinWeight");
    if (wantsSkin && (!skinIndex || !skinWeight)) throw new Error("skinWrap: the body has no skinIndex and skinWeight");
    const count = position.count;
    const corners = prepared.corners;
    const corner = (t: number, k: number) => (corners.length > 0 ? corners[t * 3 + k]! : t * 3 + k);
    const targetCount = target.getAttribute("position").count;
    // Each body vertex's strongest bone, for the masks.
    const strongest = new Int32Array(targetCount).fill(-1);
    if (skinIndex && skinWeight) {
      for (let v = 0; v < targetCount; v++) {
        let best = -1;
        for (let j = 0; j < skinIndex.itemSize; j++) if (best < 0 || skinWeight.getComponent(v, j) > skinWeight.getComponent(v, best)) best = j;
        strongest[v] = skinIndex.getComponent(v, best);
      }
    }
    const allows = (mask: BoneMask | undefined, v: number) => {
      if (!mask) return true;
      const bone = strongest[v]!;
      if (mask.only && !mask.only.includes(bone)) return false;
      return !(mask.not && mask.not.includes(bone));
    };
    const keyOf = (mask: BoneMask | undefined) => (mask ? JSON.stringify([[...(mask.only ?? [])].sort((a, b) => a - b), [...(mask.not ?? [])].sort((a, b) => a - b)]) : "");
    // The points by mask.
    const groups = new Map<string, { mask: BoneMask | undefined; points: number[] }>();
    for (let i = 0; i < count; i++) {
      const mask = typeof options.bones === "function" ? options.bones(i) : options.bones;
      const key = keyOf(mask);
      let group = groups.get(key);
      if (!group) groups.set(key, (group = { mask, points: [] }));
      group.points.push(i);
    }
    const triangles = (corners.length > 0 ? corners.length : targetCount) / 3;
    // Per point: its landing (triangle in the body's own numbering, weights, point), and whether it was within reach.
    const landedTriangle = new Int32Array(count).fill(-1);
    const landedWeights = new Float32Array(count * 3);
    const landedPoint = new Float32Array(count * 3);
    const landed = new Uint8Array(count);
    const own = [geometry.getAttribute("skinIndex"), geometry.getAttribute("skinWeight")];
    for (const { mask, points } of groups.values()) {
      const search = prepared.subset(keyOf(mask), (t) => [0, 1, 2].every((k) => allows(mask, corner(t, k))), triangles);
      if (!search) continue;
      const at = new Float32Array(points.length * 3);
      points.forEach((i, n) => at.set([position.getX(i), position.getY(i), position.getZ(i)], n * 3));
      const near = search.landings(at, new Float32Array(), options.reach ?? Number.MAX_VALUE);
      const missed: number[] = [];
      points.forEach((i, n) => {
        if (near[n * 10]! < 0) missed.push(n);
        else landed[i] = 1;
      });
      // A point out of reach with no skin of its own takes the nearest at any distance.
      const anywhere = options.reach !== undefined && wantsSkin && !own[1] && missed.length ? search.landings(at, new Float32Array(), Number.MAX_VALUE) : null;
      points.forEach((i, n) => {
        const from = landed[i] ? near : anywhere;
        if (!from || from[n * 10]! < 0) return;
        landedTriangle[i] = search.triangles[from[n * 10]!]!;
        landedWeights.set(from.subarray(n * 10 + 1, n * 10 + 4), i * 3);
        landedPoint.set(from.subarray(n * 10 + 4, n * 10 + 7), i * 3);
      });
    }
    const out = geometry.clone();
    if (wantsSkin && skinIndex && skinWeight) {
      const indices = new Uint16Array(count * 4);
      const weights = new Float32Array(count * 4);
      const falloff = options.falloff ?? 0;
      const grid = falloff > 0 ? prepared.vertexGrid(falloff) : null;
      for (let i = 0; i < count; i++) {
        const t = landedTriangle[i]!;
        if (t < 0) {
          for (let j = 0; j < 4; j++) {
            indices[i * 4 + j] = own[0] ? own[0].getComponent(i, j) : 0;
            weights[i * 4 + j] = own[1] ? own[1].getComponent(i, j) : 0;
          }
          continue;
        }
        const sum = new Map<number, number>();
        const add = (v: number, w: number) => {
          for (let j = 0; j < skinIndex.itemSize; j++) {
            const share = skinWeight.getComponent(v, j) * w;
            if (share > 0) sum.set(skinIndex.getComponent(v, j), (sum.get(skinIndex.getComponent(v, j)) ?? 0) + share);
          }
        };
        if (grid) {
          const mask = typeof options.bones === "function" ? options.bones(i) : options.bones;
          for (const v of grid.near(landedPoint[i * 3]!, landedPoint[i * 3 + 1]!, landedPoint[i * 3 + 2]!)) {
            if (!allows(mask, v)) continue;
            const d = Math.hypot(grid.x(v) - landedPoint[i * 3]!, grid.y(v) - landedPoint[i * 3 + 1]!, grid.z(v) - landedPoint[i * 3 + 2]!) / falloff;
            if (d < 1) add(v, (1 - d * d) ** 2);
          }
        }
        if (sum.size === 0) for (let k = 0; k < 3; k++) add(corner(t, k), landedWeights[i * 3 + k]!);
        const top = [...sum].sort((a, b) => b[1] - a[1]).slice(0, 4);
        const total = top.reduce((s, [, w]) => s + w, 0) || 1;
        top.forEach(([bone, w], j) => {
          indices[i * 4 + j] = bone;
          weights[i * 4 + j] = w / total;
        });
      }
      out.setAttribute("skinIndex", new BufferAttribute(indices, 4));
      out.setAttribute("skinWeight", new BufferAttribute(weights, 4));
    }
    for (const name of carried) {
      if (name === "skinIndex" || name === "skinWeight") continue;
      const source = target.getAttribute(name);
      if (!source) continue;
      const size = source.itemSize;
      const mine = geometry.getAttribute(name);
      const values = new Float32Array(count * size);
      for (let i = 0; i < count; i++) {
        const t = landedTriangle[i]!;
        for (let j = 0; j < size; j++) {
          if (t < 0) values[i * size + j] = mine && mine.itemSize === size ? mine.getComponent(i, j) : 0;
          else {
            let v = 0;
            for (let k = 0; k < 3; k++) v += source.getComponent(corner(t, k), j) * landedWeights[i * 3 + k]!;
            values[i * size + j] = v;
          }
        }
      }
      out.setAttribute(name, new BufferAttribute(values, size, source.normalized));
    }
    out.userData.skinWrap = { landed };
    return out;
  } finally {
    if (prepared !== body) prepared.dispose();
  }
}

/**
 * Runs `modifiers`, bottom of the stack first, on a copy of `geometry` and returns the result as
 * a new indexed BufferGeometry with normals (and UVs when the input or a UVW Map gives them).
 * Pairs of coplanar triangles are taken as the quads three.js built them from, so subdivision
 * sees quads. Each material id's run of triangles comes back as a group. Every other per-vertex attribute (colour,
 * custom ones) and skin weights are carried through the stack: a vertex a modifier makes takes its values from the
 * ones it is made from, and skin comes back as the four strongest bones, weights adding up to 1 (carry.ts). uv1 to
 * uv3 on the input are not carried yet.
 */
export function applyModifiers(input: BufferGeometry, modifiers: Modifier[], options: ApplyOptions = {}): BufferGeometry {
  // A step that takes other objects runs through a stack, which holds them.
  if (modifiers.some((m) => m.type === "boolean" || m.type === "conform")) return throughStack(input, modifiers, options);
  const geometry = intoFrame(input, options.frame);
  const position = geometry.getAttribute("position");
  if (!position) throw new Error("applyModifiers: the geometry has no position attribute");
  const uv = geometry.getAttribute("uv");
  // Colour, custom attributes and skin weights ride through the stack as map channels (carry.ts).
  const carried = carry(geometry);
  let result: Evaluated;
  try {
    result = evaluate(
    Float32Array.from(position.array as ArrayLike<number>),
    uv ? Float32Array.from(uv.array as ArrayLike<number>) : new Float32Array(),
    geometry.index ? Uint32Array.from(geometry.index.array as ArrayLike<number>) : new Uint32Array(),
    options.faces ? Uint8Array.from(Array.from(options.faces, (f) => (f ? 1 : 0))) : new Uint8Array(),
    carried?.numbers ?? new Uint32Array(),
    carried?.values ?? new Float32Array(),
    JSON.stringify(modifiers),
    options.smoothing ?? 30,
    );
  } catch (error) {
    // A trap after a panic says what the panic said; any other error goes on as it was.
    if (error instanceof WebAssembly.RuntimeError) throw new Error(`applyModifiers: ${failure(error)}`);
    throw error;
  }
  try {
    return outOfFrame(withCarried(toGeometry(result), result, carried), options.frame);
  } finally {
    result.free();
  }
}

/** `applyModifiers` for a stack with operands: each one's mesh read once, set on every step that names it. */
function throughStack(input: BufferGeometry, modifiers: Modifier[], options: ApplyOptions): BufferGeometry {
  if (options.faces) throw new Error("applyModifiers: `faces` with a Boolean or a Conform is not built yet");
  const stack = ModifierStack.fromGeometry(input, options);
  // A geometry laid on by a Conform is made a target for this call only.
  const made: ConformTarget[] = [];
  try {
    const bytes = new Map<string, Uint8Array>();
    const targetOf = new Map<string, ConformTarget>();
    const bytesOf = (id: string): Uint8Array | undefined => {
      const operand = options.operands?.[id];
      if (!operand || !("geometry" in operand)) return undefined;
      let known = bytes.get(id);
      if (!known) {
        const g = operand.geometry;
        const position = g.getAttribute("position");
        const mesh = PolyMesh.fromTriangles(Float32Array.from(position.array as ArrayLike<number>), new Float32Array(), g.index ? Uint32Array.from(g.index.array as ArrayLike<number>) : new Uint32Array());
        known = mesh.toBytes();
        mesh.free();
        bytes.set(id, known);
      }
      return known;
    };
    // Each operand's matrix takes it into this geometry's space; the stack runs in the frame's.
    const back = options.frame?.clone().invert();
    const placing = (id: string): number[] => {
      const given = options.operands![id]!.matrix;
      if (!back) return given ? Array.from(given.elements) : [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
      return Array.from((given ? back.clone().multiply(given) : back).elements);
    };
    modifiers.forEach((modifier, index) => {
      stack.push(modifier);
      if (modifier.type === "boolean") {
        for (const { id } of modifier.operands) {
          const known = bytesOf(id);
          if (known) stack.setOperand(index, id, known, placing(id));
        }
      } else if (modifier.type === "conform") {
        for (const id of [...(modifier.targets ?? []), ...(modifier.before ?? [])]) {
          const operand = options.operands?.[id];
          if (!operand) continue;
          let target = "target" in operand ? operand.target : targetOf.get(id);
          if (!target && "geometry" in operand) {
            target = new ConformTarget(operand.geometry);
            made.push(target);
            targetOf.set(id, target);
          }
          if (target) stack.setConformTarget(index, id, target, placing(id));
        }
      }
    });
    const out = stack.geometry();
    const problems = modifiers.map((_, k) => stack.error(k)).filter((e) => e != null);
    if (problems.length) out.userData.modifierErrors = problems;
    return out;
  } finally {
    stack.dispose();
    for (const t of made) t.dispose();
  }
}

/** `out` with the carried attributes put back from the channels `result` evaluated. */
function withCarried(out: BufferGeometry, result: Evaluated, carried: Carried | null): BufferGeometry {
  if (!carried) return out;
  const numbers = result.channel_numbers;
  const all = result.channel_uvs;
  const per = out.getAttribute("position").count * 2;
  carried.restore(out, (n) => {
    const k = numbers.indexOf(n);
    return k < 0 ? undefined : all.slice(k * per, (k + 1) * per);
  });
  return out;
}

/**
 * A BufferGeometry from what the WebAssembly evaluated: map channels 2 to 4 go to uv1 to uv3, as
 * three.js names them, and each material id's run of triangles is a group.
 */
function toGeometry(result: Evaluated): BufferGeometry {
  const out = new BufferGeometry();
  const positions = result.positions;
  out.setAttribute("position", new BufferAttribute(positions, 3));
  out.setAttribute("normal", new BufferAttribute(result.normals, 3));
  const uvs = result.uvs;
  if (uvs.length) out.setAttribute("uv", new BufferAttribute(uvs, 2));
  const numbers = result.channel_numbers;
  if (numbers.length) {
    const all = result.channel_uvs;
    const per = (positions.length / 3) * 2;
    numbers.forEach((channel, k) => {
      if (channel <= 4) out.setAttribute(`uv${channel - 1}`, new BufferAttribute(all.slice(k * per, (k + 1) * per), 2));
    });
  }
  out.setIndex(new BufferAttribute(result.triangles, 1));
  const groups = result.groups;
  for (let i = 0; i + 2 < groups.length; i += 3) out.addGroup(groups[i]!, groups[i + 1]!, groups[i + 2]!);
  out.userData.modifiers = { polygons: result.polygons, edges: result.edges } satisfies ModifiedData;
  return out;
}

/** One modifier on a `ModifierStack`. */
export interface StackEntry {
  modifier: Modifier;
  /** Off keeps the modifier on the stack without running it (the light bulb in Max's stack). */
  enabled: boolean;
}

/**
 * A modifier stack an editor works on. It keeps the mesh at every level, so changing a modifier
 * (a spinner drag) runs the stack again only from that modifier up. Modifiers are numbered from
 * the bottom (0 is nearest the base), as `applyModifiers` takes them; Max's own list shows them
 * top first. A modifier that fails (an FFD with the wrong number of points) is passed over, and
 * `error()` says why. Call `dispose()` when done: the levels live in WebAssembly memory.
 */
export class ModifierStack {
  #base: PolyMesh;
  #entries: StackEntry[] = [];
  /** The mesh after each entry, once evaluated; undefined until then, and for one passed over. */
  #levels: (PolyMesh | undefined)[] = [];
  /** Per entry: undefined until tried, then null, or what went wrong. */
  #errors: (string | null | undefined)[] = [];
  /** Each Boolean modifier's operands, by id. */
  #operands = new WeakMap<StackEntry, Map<string, Operand>>();
  /** Each Conform's targets made ready elsewhere (a `ConformTarget`), by id; not the stack's to free. */
  #prepared = new WeakMap<StackEntry, Map<string, { ready: ConformTargets; matrix: Float32Array }>>();
  /** Each Boolean modifier's steps, one per operand, and the mesh from below they started on. */
  #steps = new WeakMap<StackEntry, { input: PolyMesh; steps: BooleanStep[] }>();
  #version = 0;
  /** The input's own attributes, carried through the stack as map channels (carry.ts). */
  #carried: Carried | null = null;
  /** The stack's space in the geometry's (`ApplyOptions.frame`): `geometry()` and `lines()` come back through it. */
  frame: Matrix4 | undefined;
  /** Faces meeting at less than this angle (degrees) are shaded smoothly, on a base without smoothing groups. */
  smoothing: number;

  private constructor(base: PolyMesh, smoothing: number) {
    this.#base = base;
    this.smoothing = smoothing;
  }

  /**
   * A stack over three.js geometry; coplanar triangle pairs are taken as the quads they were made from. Colour, custom
   * attributes and skin weights are carried through it, as `applyModifiers` carries them.
   */
  static fromGeometry(input: BufferGeometry, options: ApplyOptions = {}): ModifierStack {
    const geometry = intoFrame(input, options.frame);
    const position = geometry.getAttribute("position");
    if (!position) throw new Error("ModifierStack: the geometry has no position attribute");
    const uv = geometry.getAttribute("uv");
    const carried = carry(geometry);
    const base = PolyMesh.fromTrianglesCarrying(
      Float32Array.from(position.array as ArrayLike<number>),
      uv ? Float32Array.from(uv.array as ArrayLike<number>) : new Float32Array(),
      geometry.index ? Uint32Array.from(geometry.index.array as ArrayLike<number>) : new Uint32Array(),
      carried?.numbers ?? new Uint32Array(),
      carried?.values ?? new Float32Array(),
    );
    const stack = new ModifierStack(base, options.smoothing ?? 30);
    stack.#carried = carried;
    stack.frame = options.frame?.clone();
    return stack;
  }

  /**
   * A stack over a mesh handed over whole: `@open-formats/max`'s `stack(node).base`, with its
   * smoothing groups, material ids and map channels. Push the node's modifiers that are not
   * `inBase` and are `applied`, bottom first; a Boolean's operands and a Conform's targets are other
   * nodes, named in the step, each set with `setOperand` (its mesh and its matrix into this object's space).
   * Then the result is what the reader draws. The mesh is in the object's own space already: `frame` is refused.
   */
  static fromMesh(bytes: Uint8Array, options: ApplyOptions = {}): ModifierStack {
    if (options.frame) throw new Error("ModifierStack.fromMesh: the mesh is in its object's space already; `frame` is not taken");
    return new ModifierStack(PolyMesh.fromBytes(bytes), options.smoothing ?? 30);
  }

  /** A stack over a 3ds Max primitive built as Max builds it, as an object made in Max's Create panel starts. */
  static fromPrimitive(primitive: Primitive): ModifierStack {
    return new ModifierStack(PolyMesh.primitive(JSON.stringify(primitive)), 30);
  }

  /**
   * A stack over a shape: `shapeFrom`'s or `editSpline`'s result. While a level is still a shape, `shape()`
   * gives it and `lines()` draws it; Extrude, Lathe, Bevel, Sweep or Renderable Spline make a mesh of it,
   * and a modifier that needs a mesh (Edit Poly, Shell) takes its flat surface, as Max does. A deformer on
   * a shape moves its knots and handles.
   */
  static fromShape(shape: SplineShape): ModifierStack {
    return new ModifierStack(PolyMesh.fromShape(JSON.stringify(shape)), 30);
  }

  /** The level as a shape, while it still is one; `null` once something made a mesh of it. */
  shape(options: { upTo?: number } = {}): SplineShape | null {
    const json = this.#meshAt(options.upTo ?? this.#entries.length - 1).shapeJson();
    return json ? (JSON.parse(json) as SplineShape) : null;
  }

  /** A shape level drawn as line segments, stepped (for `LineSegments`); empty once it is a mesh. */
  lines(options: { upTo?: number } = {}): BufferGeometry {
    const out = new BufferGeometry();
    out.setAttribute("position", new BufferAttribute(this.#meshAt(options.upTo ?? this.#entries.length - 1).shapeLines(), 3));
    return outOfFrame(out, this.frame);
  }

  /** The modifiers, bottom of the stack first. */
  get modifiers(): readonly Readonly<StackEntry>[] {
    return this.#entries;
  }

  insert(index: number, modifier: Modifier, enabled = true): void {
    if (index < 0 || index > this.#entries.length) throw new RangeError(`ModifierStack: cannot insert at ${index}`);
    this.#invalidate(index);
    this.#entries.splice(index, 0, { modifier, enabled });
    this.#levels.splice(index, 0, undefined);
    this.#errors.splice(index, 0, undefined);
  }

  /** Adds a modifier on top. */
  push(modifier: Modifier, enabled = true): void {
    this.insert(this.#entries.length, modifier, enabled);
  }

  /** New settings for the modifier at `index`. */
  update(index: number, modifier: Modifier): void {
    this.#entry(index).modifier = modifier;
    this.#invalidate(index);
  }

  setEnabled(index: number, enabled: boolean): void {
    const entry = this.#entry(index);
    if (entry.enabled === enabled) return;
    entry.enabled = enabled;
    this.#invalidate(index);
  }

  remove(index: number): void {
    const entry = this.#entry(index);
    this.#invalidate(index);
    this.#freeOperands(entry);
    this.#entries.splice(index, 1);
    this.#levels.splice(index, 1);
    this.#errors.splice(index, 1);
  }

  move(from: number, to: number): void {
    const entry = this.#entry(from);
    if (to < 0 || to >= this.#entries.length) throw new RangeError(`ModifierStack: no place ${to}`);
    this.#invalidate(Math.min(from, to));
    this.#entries.splice(from, 1);
    this.#entries.splice(to, 0, entry);
  }

  /**
   * An operand of the Boolean modifier at `index`: `bytes` its evaluated mesh in its own object
   * space (another stack's `toBytes()`, or `primitiveBytes`), `matrix` 16 numbers taking it into
   * this object's space (three.js's `Matrix4.elements`: the base object's world matrix inverted,
   * times the operand's). Setting it again with the same `bytes` array and a new matrix (an
   * operand being dragged) reuses the mesh already read. The Boolean runs again from that
   * operand: the result after each operand before it is kept, so dragging the last of several
   * costs one Boolean.
   */
  setOperand(index: number, id: string, bytes: Uint8Array, matrix: ArrayLike<number>): void {
    const entry = this.#entry(index);
    if (matrix.length !== 16) throw new RangeError(`ModifierStack: an operand's matrix has 16 numbers, not ${matrix.length}`);
    let operands = this.#operands.get(entry);
    if (!operands) this.#operands.set(entry, (operands = new Map()));
    const known = operands.get(id);
    const placed = Float32Array.from(matrix);
    if (known?.bytes === bytes) {
      if (known.matrix.every((v, k) => v === placed[k])) return;
      known.matrix = placed;
      known.version = ++this.#version;
    } else {
      known?.mesh.free();
      operands.set(id, { bytes, mesh: PolyMesh.fromBytes(bytes), matrix: placed, version: ++this.#version });
    }
    this.#invalidate(index);
  }

  /**
   * A Conform's target at `index` given as a `ConformTarget` made once (its search structure kept for every stack
   * and piece laid on it), `matrix` (16 numbers) taking it into this object's space. The target must outlive its use.
   */
  setConformTarget(index: number, id: string, target: ConformTarget, matrix: ArrayLike<number> = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]): void {
    const entry = this.#entry(index);
    let prepared = this.#prepared.get(entry);
    if (!prepared) this.#prepared.set(entry, (prepared = new Map()));
    if (matrix.length !== 16) throw new RangeError(`ModifierStack: a target's matrix has 16 numbers, not ${matrix.length}`);
    const ready = target.prepared();
    const placed = Float32Array.from(matrix);
    const known = prepared.get(id);
    if (known?.ready === ready && known.matrix.every((v, k) => v === placed[k])) return;
    prepared.set(id, { ready, matrix: placed });
    this.#invalidate(index);
  }

  /** Forgets an operand of the Boolean or a target of the Conform at `index`; the stack runs again from there. */
  clearOperand(index: number, id: string): void {
    const forgotten = this.#prepared.get(this.#entry(index))?.delete(id) ?? false;
    const operands = this.#operands.get(this.#entry(index));
    const known = operands?.get(id);
    if (known) {
      known.mesh.free();
      operands!.delete(id);
    }
    if (known || forgotten) this.#invalidate(index);
  }

  /**
   * The base's own sub-object selection (an Editable Poly's picks), passed up to the modifiers;
   * `null` for none. The whole stack runs again.
   */
  setBaseSelection(spec: SubSelectionSpec | null): void {
    this.#base.setSelection(JSON.stringify(spec ?? { level: null }));
    this.#invalidate(0);
  }

  /**
   * The sub-object selection leaving the modifier at `index` (the base's at -1), once the stack
   * has been evaluated that far; `null` at object level. Deformers above move by its weights and
   * fit to its picked vertices; UVW Map maps its polygons; modifiers that change the polygons
   * drop it.
   */
  selection(index: number): StackSelection | null {
    const mesh = index < 0 ? this.#base : this.#meshAt(index);
    const level = mesh.selectionLevel();
    if (!level) return null;
    return { level: level as PolyLevel, indices: Uint32Array.from(mesh.selectionIndices()), weights: Float32Array.from(mesh.selectionWeights()) };
  }

  /**
   * The mod context 3ds Max gives a modifier added at `index` (between the modifiers at `index − 1`
   * and `index`): centred on the box the selection leaving `index − 1` reaches, or the whole
   * geometry's box there. Store it as the new modifier's `context` when adding it, as Max does, so
   * a later change below or of the selection moves nothing.
   */
  modContext(index: number): ModContext {
    const below = index <= 0 ? this.#base : this.#meshAt(index - 1);
    return JSON.parse(below.modContext()) as ModContext;
  }

  /** Why the modifier at `index` was passed over, once the stack has been evaluated that far. */
  error(index: number): string | null {
    return this.#errors[index] ?? null;
  }

  /**
   * A Boolean's operands that failed or were not set, once the stack has been evaluated that far, each by its id: what
   * `error` says in one sentence, for an editor to mark the operand itself. The result was made without them (an outside
   * review, 2026-12-13: a later operand ran on a result missing a cut, and only the sentence said so).
   */
  operandProblems(index: number): { id: string; problem: string }[] {
    const entry = this.#entries[index];
    const steps = entry ? this.#steps.get(entry)?.steps : undefined;
    return (steps ?? []).flatMap((s) => (s.problem ? [{ id: s.id, problem: s.problem }] : []));
  }

  /** What the modifier at `index` is known to do differently from 3ds Max, if anything. */
  note(index: number): string | null {
    return this.#levels[index]?.note ?? null;
  }

  /**
   * The geometry with every enabled modifier up to `upTo` (an index; the top by default, Max's
   * "Show end result") applied. Levels already evaluated are reused.
   */
  geometry(options: { upTo?: number } = {}): BufferGeometry {
    const result = this.#meshAt(options.upTo ?? this.#entries.length - 1).buffers(this.smoothing);
    try {
      return outOfFrame(withCarried(toGeometry(result), result, this.#carried), this.frame);
    } finally {
      result.free();
    }
  }

  /**
   * A new stack whose base is this one's mesh at `upTo` (the top by default), with this stack's carried attributes
   * (colour, custom ones, skin) still coming back from it: Max's Collapse To. `fromMesh(toBytes())` keeps the carried
   * values as map channels 1000 and up but cannot name them back as attributes.
   */
  collapse(upTo = this.#entries.length - 1): ModifierStack {
    const stack = new ModifierStack(PolyMesh.fromBytes(this.toBytes(upTo)), this.smoothing);
    stack.#carried = this.#carried;
    stack.frame = this.frame?.clone();
    return stack;
  }

  /**
   * Edit Poly's Create Shape from Selection: edges of the mesh at a level as a shape, one spline per chain, a loop
   * closed. `edges`: vertex pairs on that level's mesh; left out, the edges that level passes up (a Boolean's seam
   * with `selectSeam`, for a weld bead swept along it). `smooth`: Max's Smooth knots, else Linear.
   */
  shapeFromEdges(options: { upTo?: number; edges?: readonly (readonly [number, number])[]; smooth?: boolean } = {}): SplineShape {
    const mesh = this.#meshAt(options.upTo ?? this.#entries.length - 1);
    const pairs = new Uint32Array((options.edges ?? []).flatMap(([a, b]) => [a, b]));
    return JSON.parse(mesh.shapeFromEdges(pairs, options.smooth ?? false)) as SplineShape;
  }

  /** The mesh at a level as bytes `fromMesh` reads: to keep, or to start a new stack from (collapsing). */
  toBytes(upTo = this.#entries.length - 1): Uint8Array {
    return this.#meshAt(upTo).toBytes();
  }

  dispose(): void {
    this.#invalidate(0);
    for (const entry of this.#entries) this.#freeOperands(entry);
    this.#base.free();
  }

  #freeOperands(entry: StackEntry): void {
    for (const operand of this.#operands.get(entry)?.values() ?? []) operand.mesh.free();
    this.#operands.delete(entry);
    for (const step of this.#steps.get(entry)?.steps ?? []) step.mesh?.free();
    this.#steps.delete(entry);
  }

  /**
   * A Boolean modifier run on `mesh`: each operand in turn. One not set, or one that fails, is
   * passed over and named in the error, which the result is still made without. Each operand's
   * result is kept: the run starts again from the first operand that changed (its mesh, matrix,
   * id or operation), and from the start when the mesh from below did.
   */
  #boolean(mesh: PolyMesh, entry: StackEntry, modifier: Extract<Modifier, { type: "boolean" }>): { level: PolyMesh; error: string | null } {
    const operands = this.#operands.get(entry);
    let kept = this.#steps.get(entry);
    if (kept?.input !== mesh) {
      for (const step of kept?.steps ?? []) step.mesh?.free();
      kept = { input: mesh, steps: [] };
      this.#steps.set(entry, kept);
    }
    const steps = kept.steps;
    const list = modifier.operands ?? [];
    let current = mesh;
    for (let i = 0; i < list.length; i++) {
      const { id, op } = list[i]!;
      const operand = operands?.get(id);
      const version = operand?.version ?? -1;
      let step = steps[i];
      const mode = `${modifier.clean === true} ${modifier.selectSeam === true}`;
      if (!step || step.id !== id || step.op !== op || step.version !== version || step.mode !== mode) {
        for (const stale of steps.splice(i)) stale.mesh?.free();
        step = { id, op, version, mode, mesh: null, problem: null };
        if (!operand) step.problem = `operand "${id}" has not been set`;
        else {
          try {
            const clean = modifier.clean === true;
            step.mesh =
              clean || modifier.selectSeam
                ? current.withOperandSeam(op, operand.mesh, operand.matrix, clean, current !== mesh)
                : current.withOperand(op, operand.mesh, operand.matrix);
          } catch (error) {
            step.problem = `operand "${id}": ${failure(error, "Boolean")}`;
          }
        }
        steps.push(step);
      }
      if (step.mesh) current = step.mesh;
    }
    for (const gone of steps.splice(list.length)) gone.mesh?.free();
    const problems = steps.flatMap((s) => (s.problem ? [s.problem] : []));
    // The level is a copy: the stack frees its levels, and the steps stay for the next run. Its
    // note is the first step's (the selection from below goes no further).
    const note = steps.map((s) => s.mesh?.note).find((n) => n != null) ?? null;
    const level = current.copy(note);
    // The seam passes up only when asked; a selection from below never does.
    if (!modifier.selectSeam && current !== mesh) level.setSelection(JSON.stringify({ level: null }));
    return { level, error: problems.length ? problems.join("; ") : null };
  }

  /**
   * A Conform modifier run on `mesh`: laid onto every target it names that has been set (`setOperand`); one not set
   * is named in the error, and the rest still count.
   */
  #conform(mesh: PolyMesh, entry: StackEntry, modifier: Extract<Modifier, { type: "conform" }>): { level: PolyMesh; error: string | null } {
    const operands = this.#operands.get(entry);
    const prepared = this.#prepared.get(entry);
    const missing: string[] = [];
    const owned: ConformTargets[] = [];
    const none = new Float32Array();
    // One target made ready elsewhere is used as it is, placed by its matrix; several, or meshes set here, are
    // gathered into one in this object's space.
    const gather = (ids: readonly string[]): [ConformTargets, Float32Array] => {
      const only = ids.length === 1 ? prepared?.get(ids[0]!) : undefined;
      if (only) return [only.ready, only.matrix];
      const into = new ConformTargets();
      owned.push(into);
      for (const id of ids) {
        const ready = prepared?.get(id);
        const operand = operands?.get(id);
        if (ready) into.merge(ready.ready, ready.matrix);
        else if (operand) into.add(operand.mesh, operand.matrix);
        else missing.push(`target "${id}" has not been set`);
      }
      return [into, none];
    };
    try {
      const [targets, placed] = gather(modifier.targets ?? []);
      const [before, placedBefore] = gather(modifier.before ?? []);
      return { level: mesh.conformed(JSON.stringify(modifier), targets, placed, before, placedBefore), error: missing.length ? missing.join("; ") : null };
    } finally {
      for (const t of owned) t.free();
    }
  }

  #entry(index: number): StackEntry {
    const entry = this.#entries[index];
    if (!entry) throw new RangeError(`ModifierStack: no modifier at ${index}`);
    return entry;
  }

  /** Drops every level from `index` up: they were made from what is changing. */
  #invalidate(index: number): void {
    for (let k = Math.max(index, 0); k < this.#levels.length; k++) {
      this.#levels[k]?.free();
      this.#levels[k] = undefined;
      this.#errors[k] = undefined;
    }
  }

  #meshAt(upTo: number): PolyMesh {
    let mesh = this.#base;
    for (let k = 0; k <= Math.min(upTo, this.#entries.length - 1); k++) {
      const entry = this.#entries[k]!;
      if (!entry.enabled) continue;
      let level = this.#levels[k];
      if (!level && this.#errors[k] === undefined) {
        try {
          if (entry.modifier.type === "boolean") {
            const run = this.#boolean(mesh, entry, entry.modifier);
            level = run.level;
            this.#errors[k] = run.error;
          } else if (entry.modifier.type === "conform") {
            const run = this.#conform(mesh, entry, entry.modifier);
            level = run.level;
            this.#errors[k] = run.error;
          } else {
            level = mesh.apply(JSON.stringify(entry.modifier));
            this.#errors[k] = null;
          }
          this.#levels[k] = level;
        } catch (error) {
          this.#errors[k] = failure(error, modifierParameters[entry.modifier.type]?.label ?? entry.modifier.type);
        }
      }
      if (level) mesh = level;
    }
    return mesh;
  }
}
