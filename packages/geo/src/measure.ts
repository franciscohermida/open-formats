// Measuring and smoothing attributes over a geometry: sizes and curvature (Houdini's Measure, Blender's Face Area and
// Edge Angle), an attribute blurred over its neighbours (Attribute Blur, Blur Attribute), and one value for each
// connected piece (Attribute Promote to a piece and back, Blender's Capture Attribute on islands). From the
// catalogue's gaps, with Polygonjs's operators as the checklist.

import { type Domain, Geometry, type Reduce } from "./geometry.ts";
import { pieces, pointNeighbours } from "./connectivity.ts";

const positions = (g: Geometry, what: string) => {
  const P = g.get("point", "position");
  if (!P) throw new Error(`${what}: no point positions`);
  return P.data;
};

export interface MeasureOptions {
  /** The primitive attribute for a polygon's area (0 for other kinds). Default `area`; null for none. */
  area?: string | null;
  /** The primitive attribute for the length round a polygon or along a polyline (with its closing side when closed). Default `perimeter`; null for none. */
  perimeter?: string | null;
  /** The point attribute for the surface's mean curvature (1/r on a sphere of radius r, positive where it bulges out along the normal). Default null (none). */
  curvature?: string | null;
}

/**
 * Sizes and curvature written as attributes (Houdini's Measure; Blender's Face Area). Curvature is estimated at each
 * point from its neighbours along the edges (the umbrella operator against the area-weighted normal), so it reads a
 * mesh's shape at the scale of its edges.
 */
export function measure(g: Geometry, options: MeasureOptions = {}): Geometry {
  const P = positions(g, "measure");
  const out = g.derive();
  const areaName = options.area === undefined ? "area" : options.area;
  const perimName = options.perimeter === undefined ? "perimeter" : options.perimeter;
  const A = areaName ? out.add("primitive", areaName) : undefined;
  const L = perimName ? out.add("primitive", perimName) : undefined;
  const normals = new Float64Array(g.pointCount * 3);
  for (let q = 0; q < g.primitiveCount; q++) {
    const s = g.primStart[q]!, e = g.primStart[q + 1]!;
    const kind = g.kindOf(q);
    let len = 0;
    for (let v = s; v < e; v++) {
      const closing = v + 1 === e;
      if (closing && !(kind === "polygon" || g.primClosed[q])) break;
      const a = g.pointOf[v]! * 3, b = g.pointOf[closing ? s : v + 1]! * 3;
      len += Math.hypot(P[b]! - P[a]!, P[b + 1]! - P[a + 1]!, P[b + 2]! - P[a + 2]!);
    }
    if (L) L.data[q] = len;
    if (kind !== "polygon") continue;
    // Newell's normal: its length is twice the area.
    let x = 0, y = 0, z = 0;
    for (let v = s; v < e; v++) {
      const a = g.pointOf[v]! * 3, b = g.pointOf[v + 1 < e ? v + 1 : s]! * 3;
      x += (P[a + 1]! - P[b + 1]!) * (P[a + 2]! + P[b + 2]!);
      y += (P[a + 2]! - P[b + 2]!) * (P[a]! + P[b]!);
      z += (P[a]! - P[b]!) * (P[a + 1]! + P[b + 1]!);
    }
    if (A) A.data[q] = Math.hypot(x, y, z) / 2;
    for (let v = s; v < e; v++) {
      const p = g.pointOf[v]! * 3;
      normals[p] = normals[p]! + x;
      normals[p + 1] = normals[p + 1]! + y;
      normals[p + 2] = normals[p + 2]! + z;
    }
  }
  if (options.curvature) {
    const C = out.add("point", options.curvature);
    const graph = pointNeighbours(g);
    for (let p = 0; p < g.pointCount; p++) {
      const s = graph.offsets[p]!, e = graph.offsets[p + 1]!;
      const nl = Math.hypot(normals[p * 3]!, normals[p * 3 + 1]!, normals[p * 3 + 2]!);
      if (e === s || !nl) continue;
      let cx = 0, cy = 0, cz = 0, e2 = 0;
      for (let k = s; k < e; k++) {
        const q = graph.adj[k]! * 3;
        const dx = P[q]! - P[p * 3]!, dy = P[q + 1]! - P[p * 3 + 1]!, dz = P[q + 2]! - P[p * 3 + 2]!;
        cx += dx;
        cy += dy;
        cz += dz;
        e2 += dx * dx + dy * dy + dz * dz;
      }
      const m = e - s;
      const along = (cx * normals[p * 3]! + cy * normals[p * 3 + 1]! + cz * normals[p * 3 + 2]!) / (m * nl);
      C.data[p] = (-2 * along) / (e2 / m);
    }
  }
  return out;
}

/** Element `e` of `v` (`n` numbers) made unit length; where it has none, `fallback`'s value there. */
function unitOr(v: Float64Array, e: number, n: number, fallback: Float64Array): void {
  let l = 0;
  for (let c = 0; c < n; c++) l += v[e * n + c]! ** 2;
  l = Math.sqrt(l);
  if (l > 1e-12) for (let c = 0; c < n; c++) v[e * n + c] = v[e * n + c]! / l;
  else for (let c = 0; c < n; c++) v[e * n + c] = fallback[e * n + c]!;
}

export interface AttributeBlurOptions {
  /** The point attribute blurred (numbers only). */
  attribute: string;
  /** How many passes. Default 1. */
  iterations?: number;
  /** How far each pass moves a value toward its neighbours' mean, 0 to 1. Default 0.5. */
  weight?: number;
  /** Only the points of this group change (their neighbours are still read). Default every point. */
  group?: string;
}

/**
 * A point attribute smoothed over the mesh's connectivity (Houdini's Attribute Blur, Blender's Blur Attribute): each
 * pass moves every value toward the mean of its neighbours along the edges. Normals and quaternions stay unit length.
 */
export function attributeBlur(g: Geometry, options: AttributeBlurOptions): Geometry {
  const a = g.get("point", options.attribute);
  if (!a) throw new Error(`attributeBlur: no point attribute "${options.attribute}"`);
  if (a.storage !== "f32") throw new Error(`attributeBlur: "${options.attribute}" isn't numbers to blur`);
  const graph = pointNeighbours(g);
  const w = options.weight ?? 0.5;
  const mask = options.group ? g.get("point", options.group)?.data : undefined;
  if (options.group && !mask) throw new Error(`attributeBlur: no point group "${options.group}"`);
  const n = a.size;
  let cur = Float64Array.from(a.data);
  for (let it = 0; it < (options.iterations ?? 1); it++) {
    const next = cur.slice();
    for (let p = 0; p < g.pointCount; p++) {
      const s = graph.offsets[p]!, e = graph.offsets[p + 1]!;
      if (e === s || (mask && !mask[p])) continue;
      // A quaternion and its negative are one turn: each neighbour taken on the point's own side.
      const sign = (q: number) => {
        if (a.meaning !== "quaternion") return 1;
        let d = 0;
        for (let c = 0; c < n; c++) d += cur[q * n + c]! * cur[p * n + c]!;
        return d < 0 ? -1 : 1;
      };
      for (let c = 0; c < n; c++) {
        let sum = 0;
        for (let k = s; k < e; k++) sum += cur[graph.adj[k]! * n + c]! * sign(graph.adj[k]!);
        next[p * n + c] = cur[p * n + c]! * (1 - w) + (sum / (e - s)) * w;
      }
      if (a.meaning === "normal" || a.meaning === "quaternion") unitOr(next, p, n, cur);
    }
    cur = next;
  }
  const out = g.derive();
  out.write("point", options.attribute).data.set(cur);
  return out;
}

export interface PieceAttributeOptions {
  /** The attribute given one value per piece. */
  attribute: string;
  /** Its domain: `point` or `primitive`. Default `point`. */
  domain?: Extract<Domain, "point" | "primitive">;
  /** How a piece's values become one. Default `mean`. */
  reduce?: Reduce;
  /** Also write each point's and primitive's piece number to this attribute. Default `piece`; null for none. */
  piece?: string | null;
}

/**
 * Each connected piece given one value of an attribute, the mean (or sum, least, most, first) of its elements'
 * (Houdini's Connectivity then Attribute Promote to the piece and back; Blender's Capture Attribute on mesh islands).
 * The mean of normals and quaternions is the model's blend: sign-aligned (quaternions) and made unit.
 */
export function pieceAttribute(g: Geometry, options: PieceAttributeOptions): Geometry {
  const domain = options.domain ?? "point";
  const a = g.get(domain, options.attribute);
  if (!a) throw new Error(`pieceAttribute: no ${domain} attribute "${options.attribute}"`);
  const { point, primitive, sizes } = pieces(g);
  const label = domain === "point" ? point : primitive;
  const reduce = options.reduce ?? (a.storage === "f32" && !a.group ? "mean" : "first");
  const n = a.size;
  const k = sizes.length;
  const acc = new Float64Array(k * n).fill(reduce === "min" ? Infinity : reduce === "max" ? -Infinity : 0);
  const count = new Int32Array(k);
  const seen = new Uint8Array(k);
  for (let e = 0; e < label.length; e++) {
    const pc = label[e]!;
    if (pc < 0) continue;
    count[pc]!++;
    for (let c = 0; c < n; c++) {
      const v = a.data[e * n + c]!;
      const i = pc * n + c;
      if (reduce === "first") {
        if (!seen[pc]) acc[i] = v;
      } else if (reduce === "min") acc[i] = Math.min(acc[i]!, v);
      else if (reduce === "max") acc[i] = Math.max(acc[i]!, v);
      else acc[i] = acc[i]! + v;
    }
    seen[pc] = 1;
  }
  const turning = a.meaning === "normal" || a.meaning === "quaternion";
  if (reduce === "mean" && turning) {
    // Normals and quaternions blend as the model says: a quaternion sign-aligned with
    // its piece's first, then the sum made unit; the first element's value where the sum comes to nothing.
    const firstOf = new Int32Array(k).fill(-1);
    acc.fill(0);
    for (let e = 0; e < label.length; e++) {
      const pc = label[e]!;
      if (pc < 0) continue;
      if (firstOf[pc]! < 0) firstOf[pc] = e;
      let d = 0;
      for (let c = 0; c < n; c++) d += a.data[e * n + c]! * a.data[firstOf[pc]! * n + c]!;
      const sg = a.meaning === "quaternion" && d < 0 ? -1 : 1;
      for (let c = 0; c < n; c++) acc[pc * n + c] = acc[pc * n + c]! + a.data[e * n + c]! * sg;
    }
    const firsts = new Float64Array(k * n);
    for (let pc = 0; pc < k; pc++) if (firstOf[pc]! >= 0) for (let c = 0; c < n; c++) firsts[pc * n + c] = a.data[firstOf[pc]! * n + c]!;
    for (let pc = 0; pc < k; pc++) unitOr(acc, pc, n, firsts);
  } else if (reduce === "mean") for (let pc = 0; pc < k; pc++) for (let c = 0; c < n; c++) acc[pc * n + c] = acc[pc * n + c]! / Math.max(1, count[pc]!);
  const out = g.derive();
  const o = out.write(domain, options.attribute);
  for (let e = 0; e < label.length; e++) {
    const pc = label[e]!;
    if (pc < 0) continue;
    for (let c = 0; c < n; c++) o.data[e * n + c] = a.storage === "f32" ? acc[pc * n + c]! : Math.round(acc[pc * n + c]!);
  }
  const pieceName = options.piece === undefined ? "piece" : options.piece;
  if (pieceName) {
    out.add("point", pieceName, { storage: "i32" }).data.set(point);
    out.add("primitive", pieceName, { storage: "i32" }).data.set(primitive);
  }
  return out;
}
