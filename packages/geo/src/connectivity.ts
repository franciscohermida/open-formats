// Connectivity, normals and smoothing: which points neighbour which, connected pieces, normals by area, smoothing
// group or angle, and Taubin smoothing.

import { Geometry, keptOf } from "./geometry.ts";
import { type Graph, components, widen } from "./mesh.ts";
import { keepPrimitives } from "./edit.ts";

// --- Connectivity, normals, smoothing ------------------------------------------------------------------------------------

/**
 * Each point's neighbours along the edges of polygons and polylines, as compressed rows (`mesh.ts`'s `Graph`), each
 * row in ascending order. Kept per topology (`keptOf`): every operator over the same topology reads one graph, built
 * once. Shared, so read only.
 */
export function pointNeighbours(g: Geometry): Graph {
  return keptOf(g, "pointNeighbours", () => buildNeighbours(g));
}

/**
 * Each point's neighbours out to `rings` edges away (`widen`): 1 the edges, 2 their neighbours too, which shortest
 * paths over a surface take so they can head almost any way (`geodesicDistance`, `growNetworkOn`). Kept per topology
 * and ring count, as `pointNeighbours` is. Shared, so read only.
 */
export function neighbourRings(g: Geometry, rings = 2): Graph {
  if (rings <= 1) return pointNeighbours(g);
  return keptOf(g, `neighbourRings:${rings}`, () => widen(pointNeighbours(g), rings));
}

/**
 * The graph by counting: each edge of a polygon or polyline put in both points' rows, each row then sorted and its
 * repeats (an edge two polygons share) dropped, compacted in place. The edge table (`edgesOf`) numbers edges in a
 * fixed order through a map, which this does not need.
 */
function buildNeighbours(g: Geometry): Graph {
  const n = g.pointCount;
  const { pointOf, primStart, primKind, primClosed } = g;
  const each = (visit: (p: number, q: number) => void) => {
    for (let prim = 0; prim < primKind.length; prim++) {
      const kind = primKind[prim]!;
      if (kind > 1) continue; // volumes and packed primitives have no edges
      const start = primStart[prim]!, end = primStart[prim + 1]!;
      const closed = kind === 0 || primClosed[prim] === 1;
      for (let v = start; v < end; v++) {
        if (v === end - 1 && !closed) break;
        const p = pointOf[v]!, q = pointOf[v === end - 1 ? start : v + 1]!;
        if (p !== q) visit(p, q);
      }
    }
  };
  const first = new Uint32Array(n + 1);
  each((p, q) => (first[p + 1]!++, first[q + 1]!++));
  for (let p = 0; p < n; p++) first[p + 1]! += first[p]!;
  const raw = new Uint32Array(first[n]!);
  const fill = first.slice(0, n);
  each((p, q) => ((raw[fill[p]!++] = q), (raw[fill[q]!++] = p)));
  // Compacted in place: the write never passes the read, and each value is compared with the last one kept (a
  // neighbour in the row may already be overwritten).
  const offsets = new Uint32Array(n + 1);
  let k = 0;
  for (let p = 0; p < n; p++) {
    const s = first[p]!, e = first[p + 1]!;
    raw.subarray(s, e).sort();
    let last = -1;
    for (let i = s; i < e; i++) {
      const q = raw[i]!;
      if (q !== last) raw[k++] = last = q;
    }
    offsets[p + 1] = k;
  }
  return { n, offsets, adj: raw.slice(0, k) };
}

/** The connected pieces (points joined by primitives): each point's and each primitive's piece, and each piece's point count. */
export function pieces(g: Geometry): { point: Int32Array; primitive: Int32Array; sizes: number[] } {
  const { label, sizes } = components(pointNeighbours(g));
  const primitive = new Int32Array(g.primitiveCount);
  for (let q = 0; q < g.primitiveCount; q++) primitive[q] = g.primStart[q + 1]! > g.primStart[q]! ? label[g.pointOf[g.primStart[q]!]!]! : -1;
  return { point: label, primitive, sizes };
}

/**
 * Pieces of fewer than `minPoints` points deleted (Houdini's Delete Small Parts; `dropSmallPieces` on a mesh). Packed
 * primitives, volumes and free points are not parts and stay.
 */
export function dropSmallParts(g: Geometry, minPoints: number): Geometry {
  const { primitive, sizes } = pieces(g);
  // A volume has no points to be part of a piece by: it stays.
  return keepPrimitives(g, (q) => g.primKind[q] === 2 || g.primKind[q] === 3 || (primitive[q]! >= 0 && sizes[primitive[q]!]! >= minPoints), { freePoints: true });
}

/** A polygon's normal by Newell's method, not made unit: its length is twice the area (crates/geometry's `newell`). */
function newell(P: ArrayLike<number>, g: Geometry, prim: number): [number, number, number] {
  let x = 0;
  let y = 0;
  let z = 0;
  const start = g.primStart[prim]!;
  const end = g.primStart[prim + 1]!;
  for (let v = start; v < end; v++) {
    const a = g.pointOf[v]! * 3;
    const b = g.pointOf[v + 1 < end ? v + 1 : start]! * 3;
    x += (P[a + 1]! - P[b + 1]!) * (P[a + 2]! + P[b + 2]!);
    y += (P[a + 2]! - P[b + 2]!) * (P[a]! + P[b]!);
    z += (P[a]! - P[b]!) * (P[a + 1]! + P[b + 1]!);
  }
  return [x, y, z];
}

/**
 * Normals, written as `normal` on points or on vertices (the other one removed, so there is one answer):
 * - `point` (the default): each point's polygons' normals summed by area, as `computeNormals` does for a mesh;
 * - `vertex` by `smoothing` groups, as Max and the engine shade (`render_buffers`): a corner averages, by area, the
 *   polygons round its point that share a group with its own; a polygon in no group is flat;
 * - `vertex` by `angle` (degrees): smooth across polygons whose normals are within it of the corner's own, for
 *   geometry with no smoothing groups (the engine's `Shading::Angle`).
 */
export function withNormals(g: Geometry, options: { domain?: "point" | "vertex"; by?: "smoothing" | "angle"; angle?: number } = {}): Geometry {
  const out = g.derive();
  const P = g.get("point", "position")!.data;
  const face = Array.from({ length: g.primitiveCount }, (_, q) => (g.kindOf(q) === "polygon" ? newell(P, g, q) : ([0, 0, 0] as [number, number, number])));
  const unit = (v: number[]) => {
    const l = Math.hypot(v[0]!, v[1]!, v[2]!);
    return l > 0 ? [v[0]! / l, v[1]! / l, v[2]! / l] : [0, 0, 0];
  };
  if ((options.domain ?? "point") === "point") {
    const sum = new Float64Array(g.pointCount * 3);
    for (let q = 0; q < g.primitiveCount; q++)
      for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) for (let c = 0; c < 3; c++) sum[g.pointOf[v]! * 3 + c]! += face[q]![c]!;
    const n = out.add("point", "normal");
    for (let p = 0; p < g.pointCount; p++) n.data.set(unit([sum[p * 3]!, sum[p * 3 + 1]!, sum[p * 3 + 2]!]), p * 3);
    out.remove("vertex", "normal");
    return out;
  }
  const around: number[][] = Array.from({ length: g.pointCount }, () => []);
  for (let q = 0; q < g.primitiveCount; q++) if (g.kindOf(q) === "polygon") for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) around[g.pointOf[v]!]!.push(q);
  const groups = g.get("primitive", "smoothing")?.data;
  const byAngle = options.by === "angle";
  const cos = Math.cos(((options.angle ?? 30) * Math.PI) / 180);
  const faceUnit = face.map(unit);
  const shares = (f: number, h: number) =>
    byAngle ? faceUnit[f]![0]! * faceUnit[h]![0]! + faceUnit[f]![1]! * faceUnit[h]![1]! + faceUnit[f]![2]! * faceUnit[h]![2]! >= cos : ((groups?.[f] ?? 0) & (groups?.[h] ?? 0)) !== 0;
  const n = out.add("vertex", "normal");
  for (let q = 0; q < g.primitiveCount; q++) {
    if (g.kindOf(q) !== "polygon") continue;
    const flat = !byAngle && (groups?.[q] ?? 0) === 0;
    for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) {
      if (flat) {
        n.data.set(faceUnit[q]!, v * 3);
        continue;
      }
      const sum = [0, 0, 0];
      for (const h of around[g.pointOf[v]!]!) if (h === q || shares(q, h)) for (let c = 0; c < 3; c++) sum[c]! += face[h]![c]!;
      n.data.set(unit(sum), v * 3);
    }
  }
  out.remove("point", "normal");
  return out;
}

/**
 * Taubin smoothing of the points (λ then μ, so it smooths without shrinking), as `smooth` does to a mesh, over the
 * edges of polygons and polylines. `weight` (a point attribute's name, or one number a point, 0 to 1) holds points still.
 */
export function smoothPoints(g: Geometry, options: { iterations?: number; lambda?: number; mu?: number; weight?: string | ArrayLike<number> } = {}): Geometry {
  const out = g.derive();
  const P = out.write("point", "position").data as Float32Array;
  const graph = pointNeighbours(g);
  const weightAttr = typeof options.weight === "string" ? g.get("point", options.weight) : undefined;
  // An attribute's first number, whatever its size.
  const weight = weightAttr ? weightAttr.data : (options.weight as ArrayLike<number> | undefined);
  const weightSize = weightAttr ? weightAttr.size : 1;
  const tmp = new Float32Array(P.length);
  const pass = (k: number) => {
    for (let p = 0; p < graph.n; p++) {
      const s = graph.offsets[p]!;
      const e = graph.offsets[p + 1]!;
      const w = (weight ? weight[p * weightSize]! : 1) * k;
      if (e === s || w === 0) {
        tmp.set(P.subarray(p * 3, p * 3 + 3), p * 3);
        continue;
      }
      for (let c = 0; c < 3; c++) {
        let sum = 0;
        for (let i = s; i < e; i++) sum += P[graph.adj[i]! * 3 + c]!;
        tmp[p * 3 + c] = P[p * 3 + c]! + w * (sum / (e - s) - P[p * 3 + c]!);
      }
    }
    P.set(tmp);
  };
  for (let i = 0; i < (options.iterations ?? 2); i++) {
    pass(options.lambda ?? 0.5);
    pass(options.mu ?? -0.53);
  }
  return out;
}

