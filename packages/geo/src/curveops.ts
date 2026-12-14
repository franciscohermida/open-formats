// Operators on a geometry's polylines: resampled to an even spacing or a count (Houdini's Resample, Blender's Resample
// Curve), and cut to a stretch of their length (Houdini's Carve, Blender's Trim Curve). New points are blended from the
// two points they fall between, so every attribute follows the model's interpolation rules; other primitives pass
// through unchanged.

import { Geometry } from "./geometry.ts";
import { Rebuild } from "./rebuild.ts";

/** A polyline's vertices in walking order (the first again at the end when closed) and the length to each. */
function walkOf(g: Geometry, P: ArrayLike<number>, q: number): { vs: number[]; at: number[] } {
  const vs: number[] = [];
  for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) vs.push(v);
  if (g.primClosed[q] && vs.length > 1) vs.push(vs[0]!);
  const at = [0];
  for (let i = 1; i < vs.length; i++) {
    const a = g.pointOf[vs[i - 1]!]! * 3, b = g.pointOf[vs[i]!]! * 3;
    at.push(at[i - 1]! + Math.hypot(P[b]! - P[a]!, P[b + 1]! - P[a + 1]!, P[b + 2]! - P[a + 2]!));
  }
  return { vs, at };
}

/**
 * Rebuilds `g` with each polyline replaced by points at the lengths its plan gives (fewer than two: the curve goes);
 * other primitives, polylines of fewer than two points and free points copied. A new point that falls on one of the
 * input's is that point, shared, so curves joined at a point (a branching network) stay joined.
 */
function rebuildCurves(g: Geometry, lengthsOf: (q: number, total: number) => { lengths: number[]; closed: boolean } | null): Geometry {
  const P = g.get("point", "position")?.data;
  if (!P) throw new Error("no point positions");
  const r = new Rebuild(g);
  const copied = new Map<number, number>();
  const copy = (p: number) => copied.get(p) ?? copied.set(p, r.point(p)).get(p)!;
  const used = new Uint8Array(g.pointCount);
  for (const p of g.pointOf) used[p] = 1;
  for (let p = 0; p < g.pointCount; p++) if (!used[p]) copy(p);
  for (let q = 0; q < g.primitiveCount; q++) {
    const long = g.kindOf(q) === "polyline" && g.primStart[q + 1]! - g.primStart[q]! >= 2;
    const plan = long ? lengthsOf(q, walkOf(g, P, q).at.at(-1)!) : null;
    if (!plan) {
      for (let v = g.primStart[q]!; v < g.primStart[q + 1]!; v++) r.vertex(copy(g.pointOf[v]!), v);
      r.primitive(q);
      continue;
    }
    const { vs, at } = walkOf(g, P, q);
    if (plan.lengths.length < 2) continue;
    let seg = 0;
    for (const s of plan.lengths) {
      while (seg < at.length - 2 && at[seg + 1]! < s) seg++;
      const span = at[seg + 1]! - at[seg]!;
      const t = span > 0 ? Math.min(1, Math.max(0, (s - at[seg]!) / span)) : 0;
      const [va, vb] = [vs[seg]!, vs[seg + 1]!];
      const point = t === 0 ? copy(g.pointOf[va]!) : t === 1 ? copy(g.pointOf[vb]!) : r.pointFrom([g.pointOf[va]!, g.pointOf[vb]!], [1 - t, t]);
      r.vertexFrom(point, [va, vb], [1 - t, t]);
    }
    r.primitive(q, { closed: plan.closed, changed: true });
  }
  return r.finish({ topologyChanged: true });
}

export interface ResampleCurvesOptions {
  /** Points this far apart along each curve (the last stretch is shared out evenly). Default 0.1. */
  spacing?: number;
  /** Or this many points a curve: at least two on an open one (it keeps both ends), three on a closed one. */
  count?: number;
}

/**
 * Each polyline's points remade evenly along it (Houdini's Resample, Blender's Resample Curve): by a spacing, the
 * length divided into as many equal steps as fit (at least one; three points round a closed curve), or by a
 * count. Ends are kept; a closed curve stays closed.
 */
export function resampleCurves(g: Geometry, options: ResampleCurvesOptions = {}): Geometry {
  const spacing = options.spacing ?? 0.1;
  if (options.count === undefined && !(spacing > 0)) throw new Error("resampleCurves: the spacing must be above 0");
  if (options.count !== undefined && !Number.isFinite(options.count)) throw new Error("resampleCurves: the count must be a number");
  return rebuildCurves(g, (q, total) => {
    const closed = g.primClosed[q] === 1;
    const least = closed ? 3 : 1;
    // A curve of no length stays as it is.
    if (!(total > 0)) return null;
    const count = options.count === undefined ? undefined : Math.round(options.count);
    const steps = Math.max(least, count !== undefined ? (closed ? count : count - 1) : Math.round(total / spacing));
    const lengths = Array.from({ length: closed ? steps : steps + 1 }, (_, i) => (total * i) / steps);
    return { lengths, closed };
  });
}

export interface CarveCurvesOptions {
  /** Where the kept stretch starts, as a share of each curve's length. Default 0. */
  start?: number;
  /** Where it ends. Default 1. */
  end?: number;
}

/**
 * Each polyline cut to the stretch between `start` and `end`, shares of its length (Houdini's Carve, Blender's Trim
 * Curve): its own points in between kept, new ones made at the cuts. A closed curve opens; a stretch of no length
 * removes the curve.
 */
export function carveCurves(g: Geometry, options: CarveCurvesOptions = {}): Geometry {
  const P = g.get("point", "position")?.data;
  if (!P) throw new Error("carveCurves: no point positions");
  const s0 = Math.max(0, Math.min(1, options.start ?? 0));
  const s1 = Math.max(s0, Math.min(1, options.end ?? 1));
  return rebuildCurves(g, (q, total) => {
    const { at } = walkOf(g, P, q);
    const a = s0 * total, b = s1 * total;
    const inner = at.filter((x) => x > a && x < b);
    return { lengths: b > a ? [a, ...inner, b] : [], closed: false };
  });
}
