// Between the core's `Geometry` and the engine's mesh (crates/geometry's `Mesh` and `Poly`), through the bytes the engine
// already hands between modules (`PolyMesh.toBytes()` / `PolyMesh.fromBytes()`; the format is crates/geometry/src/transfer.rs:
// `OFM1`, positions, polygons, material ids, smoothing groups, diagonals, map channels, then Max's edge numbering).
// The engine is one storage of the attribute model.
//
//   positions                 → points' `position`
//   polygons                  → polygon primitives
//   material ids              → primitive `material` (i32)
//   smoothing groups          → primitive `smoothing` (i32 bitmask; group 32 is the sign bit)
//   diagonals                 → vertex `triangulation` (i32 × 2: the polygon's k-th vertex holds its k-th diagonal as two
//                               corner positions, −1 −1 past the last), hidden from three.js and dropped by operators
//                               that change the polygon
//   map channel 1, 2…99       → vertex `uv`, `uv2`…`uv99` (2 numbers, texcoord)
//   map channel 1000 and up   → vertex `channel1000`… (three-modifiers' carry.ts; its translator names them)
//   edges, when not the walk  → detail `edgeNumbering` (i32 × 2 per edge, in Max's order and direction)

import { Geometry } from "./geometry.ts";

const MAGIC = [0x4f, 0x46, 0x4d, 0x31]; // "OFM1"

const channelName = (n: number) => (n === 1 ? "uv" : n < 1000 ? `uv${n}` : `channel${n}`);
function channelNumber(name: string): number | null {
  if (name === "uv") return 1;
  const m = /^(?:uv([2-9]|[1-9]\d)|channel(\d+))$/.exec(name);
  if (!m) return null;
  const n = Number(m[1] ?? m[2]);
  return m[1] ? n : n >= 1000 && n <= 65535 ? n : null;
}

/** Each polygon's edges walked as the engine and Max walk them (`poly::walk_edges`): new pairs where they first appear, in the direction the first polygon gives them. */
function walkEdges(polygons: number[][]): number[] {
  const seen = new Set<number>();
  const out: number[] = [];
  for (const polygon of polygons) {
    for (let k = 0; k < polygon.length; k++) {
      const a = polygon[k]!;
      const b = polygon[(k + 1) % polygon.length]!;
      const key = Math.min(a, b) * 4294967296 + Math.max(a, b);
      if (!seen.has(key)) {
        seen.add(key);
        out.push(a, b);
      }
    }
  }
  return out;
}

/** The engine's mesh bytes as a core geometry. Throws on bytes the engine would refuse. */
export function geometryFromEngine(bytes: Uint8Array): Geometry {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  const fail = (why: string): never => {
    throw new Error(`geometryFromEngine: ${why}`);
  };
  const u32 = () => {
    if (at + 4 > bytes.length) fail("the mesh ends early");
    const v = view.getUint32(at, true);
    at += 4;
    return v;
  };
  const f32 = () => {
    if (at + 4 > bytes.length) fail("the mesh ends early");
    const v = view.getFloat32(at, true);
    at += 4;
    return v;
  };
  const count = (size: number) => {
    const n = u32();
    if (n * size > bytes.length - at) fail("a count runs past the end of the mesh");
    return n;
  };
  const faces = (vertices: number) =>
    Array.from({ length: count(4) }, () => {
      const face = Array.from({ length: count(4) }, u32);
      if (face.some((i) => i >= vertices)) fail("a face points past the last vertex");
      return face;
    });
  if (MAGIC.some((b, i) => bytes[i] !== b)) fail("not a mesh written by open-formats-geometry");
  at = 4;
  const pointCount = count(12);
  const points = Array.from({ length: pointCount * 3 }, f32);
  const polygons = faces(pointCount);
  const materials = Array.from({ length: count(4) }, u32);
  const smoothing = Array.from({ length: count(4) }, u32);
  const diagonals = Array.from({ length: count(4) }, () => Array.from({ length: count(8) * 2 }, u32));
  for (const [name, n] of [["material ids", materials.length], ["smoothing groups", smoothing.length], ["diagonals", diagonals.length]] as const) {
    if (n !== 0 && n !== polygons.length) fail(`${n} ${name} for ${polygons.length} polygons`);
  }

  const g = new Geometry();
  g.addPoints(points);
  g.pointOf = Int32Array.from(polygons.flat());
  g.primStart = new Int32Array(polygons.length + 1);
  polygons.forEach((p, i) => (g.primStart[i + 1] = g.primStart[i]! + p.length));
  g.primKind = new Uint8Array(polygons.length);
  g.primClosed = new Uint8Array(polygons.length).fill(1);
  if (materials.length) g.add("primitive", "material").data.set(materials);
  if (smoothing.length) g.add("primitive", "smoothing").data.set(Int32Array.from(smoothing, (s) => s | 0));
  if (diagonals.length) {
    const t = g.add("vertex", "triangulation", { storage: "i32", size: 2, origin: "max:diagonals" });
    t.data.fill(-1);
    diagonals.forEach((d, prim) => {
      const corners = polygons[prim]!.length;
      if (d.some((c) => c >= corners)) fail("a diagonal names a corner its polygon does not have");
      // A polygon has at least as many vertices as diagonals (corners − 3), so the k-th vertex holds the k-th.
      t.data.set(d.slice(0, corners * 2), g.primStart[prim]! * 2);
    });
  }
  for (let c = count(8); c > 0; c--) {
    const channel = u32();
    if (!(channel >= 1 && channel <= 99) && !(channel >= 1000 && channel <= 65535)) fail(`map channel ${channel} is out of range`);
    const k = count(8);
    const coords = Array.from({ length: k * 2 }, f32);
    const mapFaces = faces(k);
    if (mapFaces.length !== polygons.length || mapFaces.some((f, i) => f.length !== polygons[i]!.length)) fail(`map channel ${channel}'s faces do not match the polygons`);
    const a = g.add("vertex", channelName(channel), { size: 2, meaning: channel < 1000 ? "texcoord" : "value", origin: channel >= 1000 ? `three-modifiers:channel ${channel}` : undefined });
    let v = 0;
    for (const f of mapFaces) for (const i of f) (a.data[v * 2] = coords[i * 2]!), (a.data[v * 2 + 1] = coords[i * 2 + 1]!), v++;
  }
  if (at < bytes.length) {
    const n = count(8);
    const edges = Array.from({ length: n * 2 }, u32);
    if (edges.some((v) => v >= pointCount)) fail("an edge points past the last vertex");
    if (at !== bytes.length) fail("bytes left over after the edges");
    const walked = walkEdges(polygons);
    if (edges.length !== walked.length || edges.some((v, i) => v !== walked[i])) {
      g.add("detail", "edgeNumbering", { storage: "i32", size: edges.length, origin: "max:edges" }).data.set(edges);
    }
  }
  return g;
}

/**
 * A core geometry as the engine's mesh bytes, for `PolyMesh.fromBytes()`. Polygons only (polylines, volumes and packed
 * primitives have no place in the engine's mesh, and are left out); every point is kept, used or not. A vertex `uv`,
 * `uvN` or `channelN` becomes that map channel, its coordinates shared wherever the values are equal (the engine stores
 * a channel indexed; the values come back exactly, the table may be smaller than the one read). A polygon whose
 * `triangulation` no longer fits it (an operator changed it without dropping the attribute) is fanned. `edgeNumbering`
 * is written when it still names every edge of the polygons once; otherwise the engine walks the edges again.
 */
export function engineFromGeometry(g: Geometry): Uint8Array {
  const out: number[] = [];
  const f32 = new Float32Array(1);
  const asU32 = new Uint32Array(f32.buffer);
  const put = (v: number) => out.push(v >>> 0);
  const putF = (v: number) => {
    f32[0] = v;
    out.push(asU32[0]!);
  };
  const polygons: number[] = [];
  for (let prim = 0; prim < g.primitiveCount; prim++) if (g.kindOf(prim) === "polygon") polygons.push(prim);
  const cornersOf = (prim: number) => Array.from(g.pointOf.subarray(g.primStart[prim]!, g.primStart[prim + 1]!));
  const P = g.get("point", "position");
  put(g.pointCount);
  for (let i = 0; i < g.pointCount * 3; i++) putF(P ? P.data[i]! : 0);
  put(polygons.length);
  for (const prim of polygons) {
    const c = cornersOf(prim);
    put(c.length);
    c.forEach(put);
  }
  const perPolygon = (name: string) => {
    const a = g.get("primitive", name);
    if (!a || a.storage !== "i32") return put(0);
    put(polygons.length);
    for (const prim of polygons) put(a.data[prim]!);
  };
  perPolygon("material");
  perPolygon("smoothing");
  const t = g.get("vertex", "triangulation");
  if (t && t.size === 2) {
    put(polygons.length);
    for (const prim of polygons) {
      const start = g.primStart[prim]!;
      const corners = g.primStart[prim + 1]! - start;
      const pairs = Array.from(t.data.subarray(start * 2, start * 2 + Math.max(0, corners - 3) * 2));
      const fits = pairs.length === Math.max(0, corners - 3) * 2 && pairs.every((c) => c >= 0 && c < corners) && pairs.every((c, i) => i % 2 === 1 || c !== pairs[i + 1]);
      put(fits ? pairs.length / 2 : 0);
      if (fits) pairs.forEach(put);
    }
  } else put(0);
  const maps = [...g.attributes.vertex]
    .map(([name, a]) => [channelNumber(name), a] as const)
    .filter(([n, a]) => n !== null && a.storage === "f32" && a.size >= 2)
    .sort(([x], [y]) => x! - y!);
  put(maps.length);
  for (const [n, a] of maps) {
    put(n!);
    const index = new Map<string, number>();
    const coords: number[] = [];
    const faceIndex: number[][] = polygons.map((prim) => {
      const ids: number[] = [];
      for (let v = g.primStart[prim]!; v < g.primStart[prim + 1]!; v++) {
        const u = a.data[v * a.size]!;
        const w = a.data[v * a.size + 1]!;
        const k = `${u},${w}`;
        let i = index.get(k);
        if (i === undefined) {
          i = coords.length / 2;
          index.set(k, i);
          coords.push(u, w);
        }
        ids.push(i);
      }
      return ids;
    });
    put(coords.length / 2);
    coords.forEach(putF);
    put(faceIndex.length);
    for (const f of faceIndex) {
      put(f.length);
      f.forEach(put);
    }
  }
  const numbering = g.get("detail", "edgeNumbering");
  if (numbering && numbering.storage === "i32") {
    const walked = walkEdges(polygons.map(cornersOf));
    const key = (a: number, b: number) => Math.min(a, b) * 4294967296 + Math.max(a, b);
    const want = new Set<number>();
    for (let i = 0; i < walked.length; i += 2) want.add(key(walked[i]!, walked[i + 1]!));
    const have = new Set<number>();
    for (let i = 0; i < numbering.data.length; i += 2) have.add(key(numbering.data[i]!, numbering.data[i + 1]!));
    if (numbering.data.length === walked.length && have.size === want.size && [...have].every((k) => want.has(k))) {
      put(numbering.data.length / 2);
      numbering.data.forEach(put);
    }
  }
  const bytes = new Uint8Array(4 + out.length * 4);
  bytes.set(MAGIC);
  const view = new DataView(bytes.buffer);
  out.forEach((v, i) => view.setUint32(4 + i * 4, v, true));
  return bytes;
}
