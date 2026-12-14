// An indexed triangle mesh with named per-vertex attributes, and what is done to one as a whole: its edges as a
// graph, its connected pieces, normals, smoothing, filtering and merging. Attributes ride along every operation, as
// Houdini's and Blender's do, so a mask made early (a cost, an age, a colour) is still there at the end.

export interface Attr {
  /** Values per vertex. */
  size: number;
  data: Float32Array;
}

export interface Mesh {
  positions: Float32Array;
  indices: Uint32Array;
  normals?: Float32Array;
  attrs: Record<string, Attr>;
}

export const vertexCount = (m: Mesh) => m.positions.length / 3;
export const triangleCount = (m: Mesh) => m.indices.length / 3;

export function emptyMesh(): Mesh {
  return { positions: new Float32Array(0), indices: new Uint32Array(0), normals: new Float32Array(0), attrs: {} };
}

/** A new attribute on every vertex, filled by `fn(vertex)` (or zero). */
export function addAttr(m: Mesh, name: string, size = 1, fn?: (v: number, out: Float32Array, o: number) => void): Attr {
  const n = vertexCount(m);
  const a: Attr = { size, data: new Float32Array(n * size) };
  if (fn) for (let v = 0; v < n; v++) fn(v, a.data, v * size);
  m.attrs[name] = a;
  return a;
}

/** The vertex graph: each vertex's neighbours along the edges, as compressed rows (offsets into `adj`). */
export interface Graph {
  n: number;
  offsets: Uint32Array;
  adj: Uint32Array;
}

export function graphOf(m: Mesh): Graph {
  const n = vertexCount(m);
  const idx = m.indices;
  const deg = new Uint32Array(n);
  for (let t = 0; t < idx.length; t += 3)
    for (let e = 0; e < 3; e++) {
      deg[idx[t + e]!]! += 2;
    }
  const offsets = new Uint32Array(n + 1);
  for (let v = 0; v < n; v++) offsets[v + 1] = offsets[v]! + deg[v]!;
  const raw = new Uint32Array(offsets[n]!);
  const fill = offsets.slice(0, n);
  for (let t = 0; t < idx.length; t += 3)
    for (let e = 0; e < 3; e++) {
      const a = idx[t + e]!, b = idx[t + ((e + 1) % 3)]!;
      raw[fill[a]!++] = b;
      raw[fill[b]!++] = a;
    }
  // Unique neighbours per row.
  const out = new Uint32Array(n + 1);
  const adj: number[] = [];
  for (let v = 0; v < n; v++) {
    const row = Array.from(raw.subarray(offsets[v], offsets[v + 1])).sort((x, y) => x - y);
    for (let i = 0; i < row.length; i++) if (i === 0 || row[i] !== row[i - 1]) adj.push(row[i]!);
    out[v + 1] = adj.length;
  }
  return { n, offsets: out, adj: Uint32Array.from(adj) };
}

/**
 * A graph widened to each vertex's neighbours' neighbours (`rings` = 2) or further. On an even mesh the plain edges
 * run in a handful of directions, so shortest paths come out as staircases and zigzags (metrication error); with the
 * second ring a path can head almost any way, and comes out nearly straight where the cost is even. Each extra edge
 * is a chord, a little inside a convex fold.
 */
export function widen(g: Graph, rings = 2): Graph {
  if (rings <= 1) return g;
  const offsets = new Uint32Array(g.n + 1);
  const adj: number[] = [];
  const seen = new Int32Array(g.n).fill(-1);
  let frontier: number[] = [];
  let next: number[] = [];
  for (let v = 0; v < g.n; v++) {
    seen[v] = v;
    frontier = [v];
    for (let r = 0; r < rings; r++) {
      next = [];
      for (const u of frontier)
        for (let e = g.offsets[u]!; e < g.offsets[u + 1]!; e++) {
          const w = g.adj[e]!;
          if (seen[w] === v) continue;
          seen[w] = v;
          adj.push(w);
          next.push(w);
        }
      frontier = next;
    }
    offsets[v + 1] = adj.length;
  }
  return { n: g.n, offsets, adj: Uint32Array.from(adj) };
}

/** Which piece each vertex belongs to, and each piece's vertex count. */
export function components(g: Graph): { label: Int32Array; sizes: number[] } {
  const label = new Int32Array(g.n).fill(-1);
  const sizes: number[] = [];
  const stack: number[] = [];
  for (let s = 0; s < g.n; s++) {
    if (label[s]! >= 0) continue;
    const c = sizes.length;
    let size = 0;
    label[s] = c;
    stack.push(s);
    while (stack.length) {
      const v = stack.pop()!;
      size++;
      for (let e = g.offsets[v]!; e < g.offsets[v + 1]!; e++) {
        const w = g.adj[e]!;
        if (label[w]! < 0) {
          label[w] = c;
          stack.push(w);
        }
      }
    }
    sizes.push(size);
  }
  return { label, sizes };
}

export interface SplitSeamOptions {
  /** The attribute whose coordinate wraps. Default `uv`. */
  attribute?: string;
  /** Which of its numbers wraps. Default 0 (u). */
  component?: number;
  /** How far it runs before it wraps back: a texture coordinate going round a tube `n` tiles wraps at `n`. */
  period: number;
}

/**
 * **A UV seam split where a coordinate going round wraps** (a tube's u round its ring, on a skin cut from a field,
 * whose vertices each take their nearest ring's mapping): a triangle spanning more than half a period across the wrap
 * would stretch the whole texture over itself, so its corners on the low side use a copy of their vertex with the
 * coordinate one period higher. One copy a vertex, shared by every triangle that needs it, so the seam is a clean line
 * of doubled vertices and each side's triangles stay joined; every attribute and the normals are carried onto the
 * copies. Returns the new mesh and how many triangles and vertices it changed.
 */
export function splitSeam(m: Mesh, o: SplitSeamOptions): { mesh: Mesh; triangles: number; vertices: number } {
  const attribute = o.attribute ?? "uv";
  const component = o.component ?? 0;
  const a = m.attrs[attribute];
  if (!a) throw new Error(`splitSeam: the mesh has no "${attribute}" attribute`);
  if (component >= a.size) throw new Error(`splitSeam: "${attribute}" has ${a.size} numbers a vertex, so no component ${component}`);
  const n = vertexCount(m);
  const u = (v: number) => a.data[v * a.size + component]!;
  const half = o.period / 2;
  const indices = new Uint32Array(m.indices);
  const copyOf = new Map<number, number>();
  let triangles = 0;
  for (let t = 0; t < indices.length; t += 3) {
    const [u0, u1, u2] = [u(indices[t]!), u(indices[t + 1]!), u(indices[t + 2]!)];
    const hi = Math.max(u0, u1, u2);
    if (hi - Math.min(u0, u1, u2) <= half) continue;
    triangles++;
    for (let k = 0; k < 3; k++) {
      const v = indices[t + k]!;
      if (u(v) >= hi - half) continue;
      let c = copyOf.get(v);
      if (c == null) copyOf.set(v, (c = n + copyOf.size));
      indices[t + k] = c;
    }
  }
  const copies = [...copyOf.keys()];
  const grow = (data: Float32Array, size: number) => {
    const out = new Float32Array((n + copies.length) * size);
    out.set(data);
    copies.forEach((v, k) => out.set(data.subarray(v * size, v * size + size), (n + k) * size));
    return out;
  };
  const attrs: Record<string, Attr> = {};
  for (const [name, attr] of Object.entries(m.attrs)) attrs[name] = { size: attr.size, data: grow(attr.data, attr.size) };
  const wrapped = attrs[attribute]!;
  copies.forEach((_, k) => (wrapped.data[(n + k) * wrapped.size + component]! += o.period));
  const mesh: Mesh = { positions: grow(m.positions, 3), indices, attrs };
  if (m.normals) mesh.normals = grow(m.normals, 3);
  return { mesh, triangles, vertices: copies.length };
}

/** Keep the triangles `keep` accepts, dropping vertices nothing uses; attributes follow. */
export function filterTriangles(m: Mesh, keep: (a: number, b: number, c: number, t: number) => boolean): Mesh {
  const n = vertexCount(m);
  const remap = new Int32Array(n).fill(-1);
  const tris: number[] = [];
  let next = 0;
  for (let t = 0; t < m.indices.length; t += 3) {
    const a = m.indices[t]!, b = m.indices[t + 1]!, c = m.indices[t + 2]!;
    if (!keep(a, b, c, t / 3)) continue;
    for (const v of [a, b, c]) {
      if (remap[v]! < 0) remap[v] = next++;
      tris.push(remap[v]!);
    }
  }
  const pick = (src: Float32Array, size: number) => {
    const out = new Float32Array(next * size);
    for (let v = 0; v < n; v++) if (remap[v]! >= 0) for (let s = 0; s < size; s++) out[remap[v]! * size + s] = src[v * size + s]!;
    return out;
  };
  const attrs: Record<string, Attr> = {};
  for (const [k, a] of Object.entries(m.attrs)) attrs[k] = { size: a.size, data: pick(a.data, a.size) };
  return {
    positions: pick(m.positions, 3),
    normals: m.normals ? pick(m.normals, 3) : undefined,
    indices: Uint32Array.from(tris),
    attrs,
  };
}

/**
 * The part of a mesh where a value per vertex is at least `threshold`, cut along the value's contour (marching
 * triangles): edges the contour crosses are split where it crosses them, so the cut is a smooth line through the
 * triangles, not their staircase. Positions, normals and attributes are interpolated onto the new vertices. A stain,
 * a patch of moss, a puddle, a burn or a selection grown by distance, cut out of the surface it lies on.
 */
export function clipBy(m: Mesh, value: ArrayLike<number>, threshold = 0): Mesh {
  const n = vertexCount(m);
  const names = Object.entries(m.attrs);
  const pos: number[] = [];
  const nrm: number[] = [];
  const attrs: number[][] = names.map(() => []);
  const remap = new Int32Array(n).fill(-1);
  const cut = new Map<number, number>();
  const tris: number[] = [];
  const keepV = (v: number) => {
    if (remap[v]! >= 0) return remap[v]!;
    const id = pos.length / 3;
    pos.push(m.positions[v * 3]!, m.positions[v * 3 + 1]!, m.positions[v * 3 + 2]!);
    if (m.normals) nrm.push(m.normals[v * 3]!, m.normals[v * 3 + 1]!, m.normals[v * 3 + 2]!);
    names.forEach(([, a], k) => {
      for (let s = 0; s < a.size; s++) attrs[k]!.push(a.data[v * a.size + s]!);
    });
    remap[v] = id;
    return id;
  };
  const cross = (a: number, b: number) => {
    const key = a < b ? a * n + b : b * n + a;
    const had = cut.get(key);
    if (had !== undefined) return had;
    const va = value[a]! - threshold, vb = value[b]! - threshold;
    const t = va / (va - vb);
    const id = pos.length / 3;
    const lerp = (x: number, y: number) => x + (y - x) * t;
    for (let s = 0; s < 3; s++) pos.push(lerp(m.positions[a * 3 + s]!, m.positions[b * 3 + s]!));
    if (m.normals) {
      const nx = lerp(m.normals[a * 3]!, m.normals[b * 3]!), ny = lerp(m.normals[a * 3 + 1]!, m.normals[b * 3 + 1]!), nz = lerp(m.normals[a * 3 + 2]!, m.normals[b * 3 + 2]!);
      const l = Math.hypot(nx, ny, nz) || 1;
      nrm.push(nx / l, ny / l, nz / l);
    }
    names.forEach(([, at], k) => {
      for (let s = 0; s < at.size; s++) attrs[k]!.push(lerp(at.data[a * at.size + s]!, at.data[b * at.size + s]!));
    });
    cut.set(key, id);
    return id;
  };
  for (let t = 0; t < m.indices.length; t += 3) {
    const v = [m.indices[t]!, m.indices[t + 1]!, m.indices[t + 2]!] as const;
    const inside = v.map((x) => value[x]! >= threshold);
    const count = inside.filter(Boolean).length;
    if (count === 0) continue;
    if (count === 3) {
      tris.push(keepV(v[0]), keepV(v[1]), keepV(v[2]));
      continue;
    }
    // Rotate so the odd one out is first, keeping the winding.
    const odd = count === 1 ? inside.indexOf(true) : inside.indexOf(false);
    const a = v[odd]!, b = v[(odd + 1) % 3]!, c = v[(odd + 2) % 3]!;
    const ab = cross(a, b), ac = cross(a, c);
    if (count === 1) tris.push(keepV(a), ab, ac);
    else {
      const kb = keepV(b), kc = keepV(c);
      tris.push(ab, kb, kc, ab, kc, ac);
    }
  }
  const out: Mesh = { positions: Float32Array.from(pos), indices: Uint32Array.from(tris), attrs: {} };
  if (m.normals) out.normals = Float32Array.from(nrm);
  names.forEach(([name, a], k) => (out.attrs[name] = { size: a.size, data: Float32Array.from(attrs[k]!) }));
  return out;
}

/** Pieces smaller than `minVertices` dropped: the floating crumbs a voxel pass leaves. */
export function dropSmallPieces(m: Mesh, minVertices: number): Mesh {
  const { label, sizes } = components(graphOf(m));
  return filterTriangles(m, (a) => sizes[label[a]!]! >= minVertices);
}

/** Area-weighted vertex normals. */
export function computeNormals(m: Mesh): Float32Array {
  const p = m.positions;
  const nrm = new Float32Array(p.length);
  for (let t = 0; t < m.indices.length; t += 3) {
    const a = m.indices[t]! * 3, b = m.indices[t + 1]! * 3, c = m.indices[t + 2]! * 3;
    const ux = p[b]! - p[a]!, uy = p[b + 1]! - p[a + 1]!, uz = p[b + 2]! - p[a + 2]!;
    const vx = p[c]! - p[a]!, vy = p[c + 1]! - p[a + 1]!, vz = p[c + 2]! - p[a + 2]!;
    const nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
    for (const o of [a, b, c]) {
      nrm[o]! += nx;
      nrm[o + 1]! += ny;
      nrm[o + 2]! += nz;
    }
  }
  for (let i = 0; i < nrm.length; i += 3) {
    const l = Math.hypot(nrm[i]!, nrm[i + 1]!, nrm[i + 2]!) || 1;
    nrm[i]! /= l;
    nrm[i + 1]! /= l;
    nrm[i + 2]! /= l;
  }
  m.normals = nrm;
  return nrm;
}

/**
 * Taubin smoothing (λ then μ, so it smooths without shrinking): voxel steps rounded off. `weight` (per vertex, 0–1)
 * holds some vertices still.
 */
export function smooth(m: Mesh, iterations = 2, lambda = 0.5, mu = -0.53, g = graphOf(m), weight?: Float32Array) {
  const p = m.positions;
  const tmp = new Float32Array(p.length);
  const pass = (k: number) => {
    for (let v = 0; v < g.n; v++) {
      const s = g.offsets[v]!, e = g.offsets[v + 1]!;
      const w = (weight ? weight[v]! : 1) * k;
      if (e === s || w === 0) {
        tmp[v * 3] = p[v * 3]!;
        tmp[v * 3 + 1] = p[v * 3 + 1]!;
        tmp[v * 3 + 2] = p[v * 3 + 2]!;
        continue;
      }
      let x = 0, y = 0, z = 0;
      for (let i = s; i < e; i++) {
        const u = g.adj[i]! * 3;
        x += p[u]!;
        y += p[u + 1]!;
        z += p[u + 2]!;
      }
      const c = 1 / (e - s);
      tmp[v * 3] = p[v * 3]! + w * (x * c - p[v * 3]!);
      tmp[v * 3 + 1] = p[v * 3 + 1]! + w * (y * c - p[v * 3 + 1]!);
      tmp[v * 3 + 2] = p[v * 3 + 2]! + w * (z * c - p[v * 3 + 2]!);
    }
    p.set(tmp);
  };
  for (let i = 0; i < iterations; i++) {
    pass(lambda);
    pass(mu);
  }
}

/** A unit sphere from an icosahedron, its faces split `subdivisions` times (0: 20 faces, 1: 80, 2: 320). */
export function icosphere(subdivisions = 1): Mesh {
  const t = (1 + Math.sqrt(5)) / 2;
  let pts: number[][] = [
    [-1, t, 0], [1, t, 0], [-1, -t, 0], [1, -t, 0], [0, -1, t], [0, 1, t],
    [0, -1, -t], [0, 1, -t], [t, 0, -1], [t, 0, 1], [-t, 0, -1], [-t, 0, 1],
  ].map(([x, y, z]) => {
    const l = Math.hypot(x!, y!, z!);
    return [x! / l, y! / l, z! / l];
  });
  let faces = [
    [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
    [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
  ];
  for (let s = 0; s < subdivisions; s++) {
    const mid = new Map<number, number>();
    const half = (a: number, b: number) => {
      const key = a < b ? a * 100000 + b : b * 100000 + a;
      const had = mid.get(key);
      if (had !== undefined) return had;
      const p = pts[a]!.map((v, i) => (v + pts[b]![i]!) / 2);
      const l = Math.hypot(p[0]!, p[1]!, p[2]!);
      pts.push(p.map((v) => v / l));
      mid.set(key, pts.length - 1);
      return pts.length - 1;
    };
    const next: number[][] = [];
    for (const [a, b, c] of faces) {
      const ab = half(a!, b!), bc = half(b!, c!), ca = half(c!, a!);
      next.push([a!, ab, ca], [b!, bc, ab], [c!, ca, bc], [ab, bc, ca]);
    }
    faces = next;
  }
  const positions = Float32Array.from(pts.flat());
  return { positions, normals: positions.slice(), indices: Uint32Array.from(faces.flat()), attrs: {} };
}

/**
 * Copies of a mesh, each moved to a point and scaled, joined into one (bubbles, beads, rivets, pebbles); each copy's
 * values (`values[i]`, any number of named ones) become attributes on its vertices.
 */
export function copiesAt(base: Mesh, at: ArrayLike<number>[], scale: number[], values: Record<string, number[]> = {}): Mesh {
  const nv = vertexCount(base), ni = base.indices.length, n = at.length;
  const positions = new Float32Array(nv * n * 3);
  const normals = new Float32Array(nv * n * 3);
  const indices = new Uint32Array(ni * n);
  const attrs: Record<string, Attr> = {};
  for (const name of Object.keys(values)) attrs[name] = { size: 1, data: new Float32Array(nv * n) };
  const bn = base.normals ?? computeNormals(base);
  for (let c = 0; c < n; c++) {
    const p = at[c]!, s = scale[c]!;
    for (let v = 0; v < nv; v++) {
      const o = (c * nv + v) * 3;
      positions[o] = p[0]! + base.positions[v * 3]! * s;
      positions[o + 1] = p[1]! + base.positions[v * 3 + 1]! * s;
      positions[o + 2] = p[2]! + base.positions[v * 3 + 2]! * s;
      normals[o] = bn[v * 3]!;
      normals[o + 1] = bn[v * 3 + 1]!;
      normals[o + 2] = bn[v * 3 + 2]!;
    }
    for (let i = 0; i < ni; i++) indices[c * ni + i] = base.indices[i]! + c * nv;
    for (const [name, vals] of Object.entries(values)) attrs[name]!.data.fill(vals[c] ?? 0, c * nv, (c + 1) * nv);
  }
  return { positions, normals, indices, attrs };
}

/** Meshes joined into one; an attribute missing from some is zero there. */
export function mergeMeshes(meshes: Mesh[]): Mesh {
  const nv = meshes.reduce((s, m) => s + vertexCount(m), 0);
  const ni = meshes.reduce((s, m) => s + m.indices.length, 0);
  const positions = new Float32Array(nv * 3);
  const normals = new Float32Array(nv * 3);
  const indices = new Uint32Array(ni);
  const names = new Map<string, number>();
  for (const m of meshes) for (const [k, a] of Object.entries(m.attrs)) names.set(k, a.size);
  const attrs: Record<string, Attr> = {};
  for (const [k, size] of names) attrs[k] = { size, data: new Float32Array(nv * size) };
  let vo = 0, io = 0;
  for (const m of meshes) {
    positions.set(m.positions, vo * 3);
    if (!m.normals || m.normals.length !== m.positions.length) computeNormals(m);
    normals.set(m.normals!, vo * 3);
    for (let i = 0; i < m.indices.length; i++) indices[io + i] = m.indices[i]! + vo;
    for (const [k, a] of Object.entries(m.attrs)) attrs[k]!.data.set(a.data, vo * a.size);
    vo += vertexCount(m);
    io += m.indices.length;
  }
  return { positions, normals, indices, attrs };
}
