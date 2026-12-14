// Operators that change which points primitives share: points welded within a distance (Fuse, Merge by Distance),
// every primitive given its own points (Facet's unique points, Split Edges), the convex hull of points (Convex Hull),
// and each connected piece packed as an instance (Houdini's Pack by connectivity, Blender's Split to Instances). From the
// catalogue's gaps, with Polygonjs's operators as the checklist. All built through `Rebuild`, so every attribute follows
// the model's interpolation rules.

import { Geometry } from "./geometry.ts";
import { pieces } from "./connectivity.ts";
import { Rebuild } from "./rebuild.ts";
import { PointGrid } from "./scatter.ts";

const positions = (g: Geometry, what: string) => {
  const P = g.get("point", "position");
  if (!P) throw new Error(`${what}: no point positions`);
  return P.data;
};

export interface FuseOptions {
  /** Points closer than this become one. Default 0.001. */
  distance?: number;
  /** Where a welded point sits: the mean of the points it replaces, or the first of them. Default `mean`. */
  snap?: "mean" | "first";
}

/**
 * Points within `distance` welded into one (Houdini's Fuse, Blender's Merge by Distance, Max's Vertex Weld): each point
 * joins the nearest earlier point within reach that leads a cluster (or leads one of its own), the cluster's attributes
 * blended equally (or its first point's taken). Primitives follow; a corner repeated next to itself is dropped, and a polygon left with fewer than
 * three corners, or a polyline with fewer than two, goes.
 */
export function fuse(g: Geometry, options: FuseOptions = {}): Geometry {
  const P = positions(g, "fuse");
  const d = options.distance ?? 0.001;
  const lead = new Int32Array(g.pointCount).fill(-1);
  const leaders = new PointGrid(P, Math.max(d, 1e-9));
  const members: number[][] = [];
  for (let p = 0; p < g.pointCount; p++) {
    const near = d > 0 ? leaders.nearest(P[p * 3]!, P[p * 3 + 1]!, P[p * 3 + 2]!, d) : -1;
    if (near >= 0) {
      lead[p] = lead[near]!;
      members[lead[near]!]!.push(p);
    } else {
      lead[p] = members.length;
      members.push([p]);
      leaders.insert(p);
    }
  }
  const r = new Rebuild(g);
  for (const m of members) {
    if (options.snap === "first" || m.length === 1) r.point(m[0]!);
    else r.pointFrom(m, m.map(() => 1 / m.length));
  }
  let changed = members.length !== g.pointCount;
  for (let q = 0; q < g.primitiveCount; q++) {
    const kind = g.kindOf(q);
    const s = g.primStart[q]!, e = g.primStart[q + 1]!;
    const closed = kind === "polygon" || g.primClosed[q] === 1;
    const keep: number[] = [];
    for (let v = s; v < e; v++) {
      const prev = keep.length ? lead[g.pointOf[keep[keep.length - 1]!]!] : -1;
      if (lead[g.pointOf[v]!] !== prev) keep.push(v);
    }
    while (closed && keep.length > 1 && lead[g.pointOf[keep[0]!]!] === lead[g.pointOf[keep[keep.length - 1]!]!]) keep.pop();
    if (keep.length !== e - s) changed = true;
    if ((kind === "polygon" && keep.length < 3) || (kind === "polyline" && keep.length < 2)) continue;
    for (const v of keep) r.vertex(lead[g.pointOf[v]!]!, v);
    r.primitive(q, { changed: keep.length !== e - s });
  }
  return r.finish({ topologyChanged: changed });
}

/**
 * Every primitive given points of its own (Houdini's Facet with unique points, Blender's Split Edges on every edge): a
 * shared point becomes one per primitive using it, so per-face values can live on points. Free points are kept.
 */
export function facet(g: Geometry): Geometry {
  const r = new Rebuild(g);
  const used = new Uint8Array(g.pointCount);
  for (const p of g.pointOf) used[p] = 1;
  for (let p = 0; p < g.pointCount; p++) if (!used[p]) r.point(p);
  for (let q = 0; q < g.primitiveCount; q++) {
    for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) r.vertex(r.point(g.pointOf[v]!), v);
    r.primitive(q);
  }
  return r.finish({ topologyChanged: true });
}

/**
 * The convex hull of a geometry's points as triangles over those points (Houdini's and Blender's Convex Hull), by
 * Quickhull, facing out. Point attributes come with the points; points inside the hull, or on its faces, are left out.
 * It is the hull of the points as stored: points meant to lie on one face that 32-bit rounding put a hair outside it
 * stay on it, unless `tolerance` (metres) takes points that near a face as on it. Worked about the points' centre in
 * 64 bits, so a cloud far from the origin comes out as one at it does. The hull's triangles are new, so their
 * primitive and vertex attributes are zero. Fewer than four points, or points all in one plane, give no primitives.
 */
export function convexHull(g: Geometry, options: { tolerance?: number } = {}): Geometry {
  const P = positions(g, "convexHull");
  const n = g.pointCount;
  const none = () => new Rebuild(g).finish({ topologyChanged: true });
  if (n < 4) return none();
  // Worked about the points' centre, in 64 bits, so a cloud far from the origin is measured as finely as one at it.
  const centre0 = [0, 0, 0];
  for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) centre0[k] = centre0[k]! + P[i * 3 + k]! / n;
  const x = (i: number, k: number) => P[i * 3 + k]! - centre0[k]!;
  let span = 0;
  let size = 0;
  const lo = [Infinity, Infinity, Infinity];
  const hi = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < n; i++)
    for (let k = 0; k < 3; k++) {
      lo[k] = Math.min(lo[k]!, x(i, k));
      hi[k] = Math.max(hi[k]!, x(i, k));
      size = Math.max(size, Math.abs(P[i * 3 + k]!));
    }
  for (let k = 0; k < 3; k++) span = Math.max(span, hi[k]! - lo[k]!);
  // Centred 64-bit arithmetic is good to about 1e-15 of the span: a point further than `eps` off a face is outside it
  // (and joins the hull); the patch a point sees takes every face it is above by more than the arithmetic's noise, so
  // a face it clearly sees can never sit, unreached, behind one it only just sees.
  const eps = Math.max(1e-10 * span, options.tolerance ?? 0, 1e-30);
  const noise = Math.max(1e-13 * span, 1e-30);

  // A first tetrahedron: the two points furthest apart along x, the point furthest from their line, the one furthest
  // from their plane.
  let a = 0;
  let b = 0;
  for (let i = 1; i < n; i++) {
    if (x(i, 0) < x(a, 0)) a = i;
    if (x(i, 0) > x(b, 0)) b = i;
  }
  const dist2 = (i: number, j: number) => (x(i, 0) - x(j, 0)) ** 2 + (x(i, 1) - x(j, 1)) ** 2 + (x(i, 2) - x(j, 2)) ** 2;
  if (dist2(a, b) <= eps * eps) for (let i = 0; i < n; i++) if (dist2(i, a) > dist2(b, a)) b = i;
  if (dist2(a, b) <= eps * eps) return none();
  const sub = (i: number, j: number) => [x(i, 0) - x(j, 0), x(i, 1) - x(j, 1), x(i, 2) - x(j, 2)];
  const cross = (u: number[], v: number[]) => [u[1]! * v[2]! - u[2]! * v[1]!, u[2]! * v[0]! - u[0]! * v[2]!, u[0]! * v[1]! - u[1]! * v[0]!];
  const dot = (u: number[], v: number[]) => u[0]! * v[0]! + u[1]! * v[1]! + u[2]! * v[2]!;
  const ab = sub(b, a);
  let c = -1;
  let best = eps * Math.sqrt(dot(ab, ab));
  for (let i = 0; i < n; i++) {
    const w = cross(ab, sub(i, a));
    const d = Math.sqrt(dot(w, w));
    if (d > best) (best = d), (c = i);
  }
  if (c < 0) return none();
  const plane = cross(ab, sub(c, a));
  const pl = Math.sqrt(dot(plane, plane));
  let d4 = -1;
  best = eps;
  for (let i = 0; i < n; i++) {
    const d = Math.abs(dot(plane, sub(i, a))) / pl;
    if (d > best) (best = d), (d4 = i);
  }
  if (d4 < 0) return none();

  // Faces: corners, unit normal and offset, the points outside them, alive or not; each directed edge's face.
  const corners: number[] = [];
  const normal: number[] = [];
  const offset: number[] = [];
  const outside: number[][] = [];
  const alive: boolean[] = [];
  const edgeFace = new Map<number, number>();
  const edgeKey = (u: number, w: number) => u * n + w;
  const above = (f: number, p: number) => normal[f * 3]! * x(p, 0) + normal[f * 3 + 1]! * x(p, 1) + normal[f * 3 + 2]! * x(p, 2) - offset[f]!;
  const addFace = (i: number, j: number, k: number) => {
    const f = alive.length;
    const nv = cross(sub(j, i), sub(k, i));
    const l = Math.sqrt(dot(nv, nv)) || 1;
    normal.push(nv[0]! / l, nv[1]! / l, nv[2]! / l);
    offset.push((nv[0]! * x(i, 0) + nv[1]! * x(i, 1) + nv[2]! * x(i, 2)) / l);
    corners.push(i, j, k);
    outside.push([]);
    alive.push(true);
    edgeFace.set(edgeKey(i, j), f).set(edgeKey(j, k), f).set(edgeKey(k, i), f);
    return f;
  };
  const centre = [0, 1, 2].map((k) => (x(a, k) + x(b, k) + x(c, k) + x(d4, k)) / 4);
  for (const [i, j, k] of [[a, b, c], [a, b, d4], [a, c, d4], [b, c, d4]] as const) {
    const nv = cross(sub(j, i), sub(k, i));
    const facesIn = dot(nv, [centre[0]! - x(i, 0), centre[1]! - x(i, 1), centre[2]! - x(i, 2)]) > 0;
    if (facesIn) addFace(i, k, j);
    else addFace(i, j, k);
  }
  const start = new Set([a, b, c, d4]);
  for (let p = 0; p < n; p++) {
    if (start.has(p)) continue;
    for (let f = 0; f < 4; f++)
      if (above(f, p) > eps) {
        outside[f]!.push(p);
        break;
      }
  }
  const queue = [0, 1, 2, 3].filter((f) => outside[f]!.length);
  // Each round takes one point onto the hull for good, so there are at most n rounds.
  let rounds = 0;
  while (queue.length) {
    const f = queue.pop()!;
    if (!alive[f] || !outside[f]!.length) continue;
    if (++rounds > n) throw new Error("convexHull: did not finish (a bug: each round should take a point onto the hull)");
    let far = outside[f]![0]!;
    let fd = -Infinity;
    for (const p of outside[f]!) {
      const d = above(f, p);
      if (d > fd) (fd = d), (far = p);
    }
    // The faces the point sees, grown from this one across its edges, so they are one patch; and the horizon round it.
    const seen = new Map<number, boolean>([[f, true]]);
    const visible = [f];
    const horizon: [number, number][] = [];
    for (let v = 0; v < visible.length; v++) {
      const g0 = visible[v]!;
      for (let e = 0; e < 3; e++) {
        const u = corners[g0 * 3 + e]!;
        const w = corners[g0 * 3 + ((e + 1) % 3)]!;
        const nb = edgeFace.get(edgeKey(w, u));
        if (nb === undefined) throw new Error("convexHull: an open edge (a bug)");
        let sees = seen.get(nb);
        if (sees === undefined) {
          sees = above(nb, far) > noise;
          seen.set(nb, sees);
          if (sees) visible.push(nb);
        }
        if (!sees) horizon.push([u, w]);
      }
    }
    const orphans: number[] = [];
    for (const v of visible) {
      alive[v] = false;
      for (let e = 0; e < 3; e++) {
        const key = edgeKey(corners[v * 3 + e]!, corners[v * 3 + ((e + 1) % 3)]!);
        if (edgeFace.get(key) === v) edgeFace.delete(key);
      }
      for (const p of outside[v]!) if (p !== far) orphans.push(p);
      outside[v] = [];
    }
    const made = horizon.map(([u, w]) => addFace(u, w, far));
    for (const p of orphans)
      for (const nf of made)
        if (above(nf, p) > eps) {
          outside[nf]!.push(p);
          break;
        }
    for (const nf of made) if (outside[nf]!.length) queue.push(nf);
  }
  const r = new Rebuild(g);
  const map = new Int32Array(n).fill(-1);
  for (let f = 0; f < alive.length; f++) {
    if (!alive[f]) continue;
    for (let e = 0; e < 3; e++) {
      const p = corners[f * 3 + e]!;
      if (map[p]! < 0) map[p] = r.point(p);
      r.vertexFrom(map[p]!, [], []);
    }
    r.primitive(-1, { kind: "polygon" });
  }
  return r.finish({ topologyChanged: true });
}

/**
 * Each connected piece packed as an instance (Houdini's Pack by connectivity, Blender's Split to Instances): one packed
 * primitive per piece, on a point at the piece's centre (its box's), placing the piece moved to that centre (every
 * `point`-meaning attribute moved with it, on any domain), so each can be moved and turned about itself and `realize` puts it back.
 * Free points and volumes stay as they are, beside the instances. An anchor's `piece` is its piece's number in the
 * table (−1 on a free point).
 */
export function packPieces(g: Geometry): Geometry {
  const P = positions(g, "packPieces");
  const { primitive, sizes } = pieces(g);
  const byPiece: number[][] = sizes.map(() => []);
  for (let q = 0; q < g.primitiveCount; q++) if (primitive[q]! >= 0) byPiece[primitive[q]!]!.push(q);
  const table: Geometry[] = [];
  const centres: number[][] = [];
  for (const prims of byPiece) {
    if (!prims.length) continue;
    const r = new Rebuild(g);
    const map = new Map<number, number>();
    const lo = [Infinity, Infinity, Infinity];
    const hi = [-Infinity, -Infinity, -Infinity];
    for (const q of prims) {
      for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) {
        const p = g.pointOf[v]!;
        if (!map.has(p)) {
          map.set(p, r.point(p));
          for (let k = 0; k < 3; k++) (lo[k] = Math.min(lo[k]!, P[p * 3 + k]!)), (hi[k] = Math.max(hi[k]!, P[p * 3 + k]!));
        }
        r.vertex(map.get(p)!, v);
      }
      r.primitive(q);
    }
    const piece = r.finish({ topologyChanged: true });
    const c = [0, 1, 2].map((k) => (lo[k]! + hi[k]!) / 2);
    // Every `point`-meaning attribute, on any domain, moved as `transform` moves one (its first three numbers), so
    // `realize`'s move back puts each where it was.
    for (const domain of ["point", "vertex", "primitive", "detail"] as const)
      for (const [name, a] of [...piece.attributes[domain]])
        if (a.meaning === "point" && a.storage === "f32" && a.size >= 3) {
          const w = piece.write(domain, name).data;
          for (let e = 0; e < piece.count(domain); e++) for (let k = 0; k < 3; k++) w[e * a.size + k] = w[e * a.size + k]! - c[k]!;
        }
    table.push(piece);
    centres.push(c);
  }
  // The rest kept beside the instances: free points, and volumes (which have no points to be a piece by).
  const r = new Rebuild(g);
  const used = new Uint8Array(g.pointCount);
  for (const p of g.pointOf) used[p] = 1;
  for (let p = 0; p < g.pointCount; p++) if (!used[p]) r.point(p);
  const anchors = table.map(() => r.pointFrom([], []));
  for (let q = 0; q < g.primitiveCount; q++) if (g.primKind[q] === 2) r.primitive(q);
  const packedPrims = anchors.map((p) => {
    r.vertexFrom(p, [], []);
    return r.primitive(-1, { kind: "packed", closed: false });
  });
  const out = r.finish({ topologyChanged: true });
  out.packed = table;
  const pos = out.write("point", "position").data;
  anchors.forEach((p, i) => pos.set(centres[i]!, p * 3));
  const piece = out.add("point", "piece", { storage: "i32" });
  piece.data.fill(-1);
  anchors.forEach((p, i) => (piece.data[p] = i));
  const inst = out.get("primitive", "instance") ? out.write("primitive", "instance") : out.add("primitive", "instance");
  const tr = out.get("primitive", "transform") ? out.write("primitive", "transform") : out.add("primitive", "transform");
  packedPrims.forEach((q, i) => {
    inst.data[q] = i;
    tr.data.set([1, 0, 0, 0, 1, 0, 0, 0, 1], q * 9);
  });
  return out;
}
