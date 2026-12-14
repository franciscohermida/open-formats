// Polylines: smoothing, resampling, measuring, and sweeping a circle along one into a tube (with parallel-transport
// frames, so it doesn't twist). A curve carries a value per point (a radius, an age) that every operation keeps.

import type { Mesh } from "./mesh.ts";
import { basisOf, cross, dot, norm, sub, type V3 } from "./vec.ts";

export interface Curve {
  points: V3[];
  /** One value per point (a radius); kept through smoothing and resampling. */
  values?: number[][];
}

export function curveLength(points: V3[]): number {
  let s = 0;
  for (let i = 1; i < points.length; i++) s += Math.hypot(points[i]![0] - points[i - 1]![0], points[i]![1] - points[i - 1]![1], points[i]![2] - points[i - 1]![2]);
  return s;
}

/** Chaikin's corner cutting, ends kept: a voxel path's steps rounded into a curve. */
export function chaikin(c: Curve, iterations = 2): Curve {
  let pts = c.points;
  let vals = c.values;
  for (let it = 0; it < iterations && pts.length > 2; it++) {
    const np: V3[] = [pts[0]!];
    const nv: number[][] | undefined = vals ? [vals[0]!] : undefined;
    for (let i = 0; i < pts.length - 1; i++) {
      const a = pts[i]!, b = pts[i + 1]!;
      const q: V3 = [a[0] * 0.75 + b[0] * 0.25, a[1] * 0.75 + b[1] * 0.25, a[2] * 0.75 + b[2] * 0.25];
      const r: V3 = [a[0] * 0.25 + b[0] * 0.75, a[1] * 0.25 + b[1] * 0.75, a[2] * 0.25 + b[2] * 0.75];
      if (i > 0) np.push(q);
      if (i < pts.length - 2) np.push(r);
      if (nv && vals) {
        const va = vals[i]!, vb = vals[i + 1]!;
        if (i > 0) nv.push(va.map((x, k) => x * 0.75 + vb[k]! * 0.25));
        if (i < pts.length - 2) nv.push(va.map((x, k) => x * 0.25 + vb[k]! * 0.75));
      }
    }
    np.push(pts[pts.length - 1]!);
    nv?.push(vals![vals!.length - 1]!);
    pts = np;
    vals = nv;
  }
  return { points: pts, values: vals };
}

/** Laplacian smoothing of the points (ends kept), `iterations` times by `k`: a stepped path relaxed into a line. */
export function relax(c: Curve, iterations = 4, k = 0.5): Curve {
  let pts = c.points.map((p) => [...p] as V3);
  for (let it = 0; it < iterations; it++) {
    const next = pts.map((p) => [...p] as V3);
    for (let i = 1; i < pts.length - 1; i++)
      for (let a = 0; a < 3; a++) next[i]![a] = pts[i]![a]! + k * ((pts[i - 1]![a]! + pts[i + 1]![a]!) / 2 - pts[i]![a]!);
    pts = next;
  }
  return { points: pts, values: c.values };
}

/** Points every `step` along the curve (ends kept), values interpolated. */
export function resample(c: Curve, step: number): Curve {
  const pts = c.points;
  if (pts.length < 2) return c;
  const total = curveLength(pts);
  const n = Math.max(1, Math.round(total / step));
  const out: V3[] = [];
  const vals: number[][] = [];
  let seg = 0, segStart = 0;
  let segLen = Math.hypot(...(sub(pts[1]!, pts[0]!) as [number, number, number]));
  for (let i = 0; i <= n; i++) {
    const s = (total * i) / n;
    while (seg < pts.length - 2 && s > segStart + segLen) {
      segStart += segLen;
      seg++;
      segLen = Math.hypot(...(sub(pts[seg + 1]!, pts[seg]!) as [number, number, number]));
    }
    const t = segLen > 0 ? Math.min(1, Math.max(0, (s - segStart) / segLen)) : 0;
    const a = pts[seg]!, b = pts[seg + 1]!;
    out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]);
    if (c.values) vals.push(c.values[seg]!.map((x, k) => x + (c.values![seg + 1]![k]! - x) * t));
  }
  return { points: out, values: c.values ? vals : undefined };
}

/**
 * A tube along the curve, its radius per point (`radius`, or a constant), `sides` round, capped at the ends where the
 * radius isn't zero. Frames by parallel transport.
 */
export function tube(points: V3[], radius: number | number[], sides = 6, cap = true): Mesh {
  const n = points.length;
  if (n < 2) return { positions: new Float32Array(0), indices: new Uint32Array(0), normals: new Float32Array(0), attrs: {} };
  const rad = (i: number) => (typeof radius === "number" ? radius : radius[i]!);
  const tangents: V3[] = points.map((_, i) => norm(sub(points[Math.min(n - 1, i + 1)]!, points[Math.max(0, i - 1)]!)));
  let [u] = basisOf(tangents[0]!);
  const pos: number[] = [];
  const nrm: number[] = [];
  const idx: number[] = [];
  for (let i = 0; i < n; i++) {
    const t = tangents[i]!;
    // Transport u: remove its part along the new tangent.
    u = norm(sub(u, [t[0] * dot(u, t), t[1] * dot(u, t), t[2] * dot(u, t)]));
    const w = cross(t, u);
    const r = rad(i);
    const p = points[i]!;
    for (let s = 0; s < sides; s++) {
      const a = (s / sides) * Math.PI * 2;
      const ca = Math.cos(a), sa = Math.sin(a);
      const d: V3 = [u[0] * ca + w[0] * sa, u[1] * ca + w[1] * sa, u[2] * ca + w[2] * sa];
      pos.push(p[0] + d[0] * r, p[1] + d[1] * r, p[2] + d[2] * r);
      nrm.push(...d);
    }
  }
  for (let i = 0; i < n - 1; i++)
    for (let s = 0; s < sides; s++) {
      const a = i * sides + s, b = i * sides + ((s + 1) % sides);
      const c = a + sides, d = b + sides;
      // Wound to face out: around the ring runs from u toward t × u.
      idx.push(a, b, c, b, d, c);
    }
  if (cap)
    for (const [end, dir] of [[0, -1], [n - 1, 1]] as const) {
      if (rad(end) <= 1e-5) continue;
      const centre = pos.length / 3;
      const p = points[end]!, t = tangents[end]!;
      pos.push(...p);
      nrm.push(t[0] * dir, t[1] * dir, t[2] * dir);
      for (let s = 0; s < sides; s++) {
        const a = end * sides + s, b = end * sides + ((s + 1) % sides);
        if (dir < 0) idx.push(centre, b, a);
        else idx.push(centre, a, b);
      }
    }
  return { positions: Float32Array.from(pos), normals: Float32Array.from(nrm), indices: Uint32Array.from(idx), attrs: {} };
}
