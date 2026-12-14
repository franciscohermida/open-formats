// A membrane whose edge grows longer than its root, so it buckles into loops: a frill, a nudibranch's mantle, a lettuce
// leaf's edge (where a parametric skirt reads as an accordion).

//
// A grid strip between a pinned root curve and a free edge. Each row's rest length round the root grows from the root's
// own to `growth` times it at the edge, while the spacing between rows stays: a surface that can't lie flat, so it
// buckles. It is relaxed by position-based dynamics: stretch toward those lengths; folding resisted between points one
// and two apart round each row and out from the root, so folds spread wide instead of pleating column by column; a light
// curvature smoothing that rounds them; and the membrane kept from passing through itself. The growth is ramped in over
// the first part of the run, as growth is, so the loops form instead of crumpling. A seeded unevenness of growth round
// the edge makes the loops uneven; the same seed gives the same frill.
//
// Tried and dropped (2026-12-06): folding resisted only between immediate neighbours gave sharp pleats running from the
// root, the accordion again; curvature smoothing alone let every column fold, a fine zigzag.

import { type Mesh, computeNormals } from "./mesh.ts";
import { rng } from "./random.ts";
import { type V3, cross, len, norm, sub } from "./vec.ts";

export interface RuffleOptions {
  /** Root to edge at rest, in metres. */
  width: number;
  /** The way the membrane leaves the root: one direction for all, or one a root point. */
  normal: V3 | V3[];
  /** The root a loop (its last point joins its first). Default true. */
  closed?: boolean;
  /** Points round the root. Default 96. A coarser grid gives broader, rounder loops; a finer one more of them. */
  columns?: number;
  /** Points from the root to the edge. Default 12. */
  rows?: number;
  /** The edge's length over the root's. Default 4. */
  growth?: number;
  /**
   * How growth rises from the root (0) to the edge (1), as a share of the whole. Default r^2.5: the folds near the edge, a
   * wavy hem on a smooth skirt, as on a lettuce leaf. Full growth just past the root gathers the whole strip there, a
   * pleated collar with deep rounded folds from root to edge: `r => Math.min(1, r / 0.35)` with growth 3, bend 0.7, vary
   * 0.1, 160 × 10 points and a narrow width gave a frilled chain 12 to 15 tubes round (2026-12-06).
   */
  profile?: (r: number) => number;
  /** Bending stiffness, 0 to 1: low gives many tight loops, high a few broad ones. Default 0.15: 11 to 13 loops on a frill (a 0.47 m root, 0.14 m wide, growth 4, the default grid). The count
   * depends on the grid and the steps too; measure it when changing them. */
  bend?: number;
  /** Seeded unevenness of the growth round the edge, 0 to 1: uneven loops. Default 0.3. */
  vary?: number;
  seed?: number;
  /** Relaxation steps. Default 160; fewer leave the edge crumpled, more settle it into fewer, broader loops. */
  iterations?: number;
}

/**
 * **A ruffled membrane**: a strip from a pinned root to a growing edge, buckled into loops. Returns a mesh with smooth
 * normals and two attributes: `depth` (0 at the root to 1 at the edge) and `along` (0 to 1 round the root). The faces
 * all wind one way, their normals on the side the root curve turns about the leaving direction (`normal` × the root's
 * way), so a thickness offset along the normals stays on one side. A closed root's first column is repeated at the end,
 * so `along` runs from 0 to 1 without a jump; the normals are worked out before, so the seam shades smoothly.
 */
export function ruffle(root: V3[], o: RuffleOptions): Mesh {
  const closed = o.closed ?? true;
  const C = o.columns ?? 96;
  const R = Math.max(2, o.rows ?? 12);
  const growth = o.growth ?? 4;
  const profile = o.profile ?? ((r: number) => r ** 2.5);
  const bend = Math.min(1, Math.max(0, o.bend ?? 0.15));
  const vary = Math.min(1, Math.max(0, o.vary ?? 0.3));
  const iterations = o.iterations ?? 160;
  const random = rng(o.seed ?? 0);
  if (root.length < 2) throw new Error("ruffle: the root needs two points or more");

  // the root resampled to C points evenly along it, each with its leaving direction and the root's way there
  const along = resampleRoot(root, C, closed);
  const normals = Array.isArray(o.normal[0]) ? (o.normal as V3[]) : null;
  const leave = along.map(({ t }) => {
    if (!normals) return norm(o.normal as V3);
    const k = Math.min(normals.length - 1, Math.round(t * (closed ? normals.length : normals.length - 1)) % normals.length);
    return norm(normals[k]!);
  });
  const way = along.map((_, j) => {
    const a = along[closed ? (j - 1 + C) % C : Math.max(0, j - 1)]!.p;
    const b = along[closed ? (j + 1) % C : Math.min(C - 1, j + 1)]!.p;
    return norm(sub(b, a));
  });

  // the unevenness: a smooth seeded wave round the root (periodic when it is a loop), mean 0, peak about 1
  const waves = Array.from({ length: 5 }, (_, k) => ({ f: k + 2 + Math.floor(random() * 3), phase: random() * Math.PI * 2, amp: 1 / (k + 1) }));
  const ampSum = waves.reduce((t, w) => t + w.amp, 0);
  const uneven = (u: number) => waves.reduce((t, w) => t + w.amp * Math.sin(2 * Math.PI * w.f * u + w.phase), 0) / ampSum;

  // positions: the strip laid flat along the leaving direction, nudged off its plane a little so it can buckle either way
  const n = C * R;
  const pos = new Float64Array(n * 3);
  const idx = (i: number, j: number) => i * C + j;
  const h = o.width / (R - 1);
  for (let i = 0; i < R; i++)
    for (let j = 0; j < C; j++) {
      const off = cross(way[j]!, leave[j]!);
      const jitter = i ? (random() - 0.5) * h * 0.02 : 0;
      const v = idx(i, j) * 3;
      for (let k = 0; k < 3; k++) pos[v + k] = along[j]!.p[k]! + leave[j]![k]! * h * i + off[k]! * jitter;
    }

  // rest lengths round each row: the root's own segment, grown by the row's share of the growth and the unevenness
  const segment = along.map((_, j) => len(sub(along[(j + 1) % C]!.p, along[j]!.p)));
  const unevenAt = Array.from({ length: C }, (_, j) => uneven((j + 0.5) / C));
  const profileAt = Array.from({ length: R }, (_, i) => profile(i / (R - 1)));
  const targets = new Float64Array(R * C);
  for (let i = 0; i < R; i++) for (let j = 0; j < C; j++) targets[i * C + j] = segment[j]! * Math.max(0.2, 1 + (growth - 1) * profileAt[i]! * (1 + vary * unevenAt[j]!));
  const target = (i: number, j: number) => targets[i * C + j]!;
  const columnsRound = closed ? C : C - 1;

  // constraints: [a, b, rest at full growth, rest at the start, stiffness]
  const cons: number[] = [];
  const add = (a: number, b: number, rest: number, start: number, k: number) => cons.push(a, b, rest, start, k);
  const stretch = 1;
  // bending: each point drawn toward the middle of its neighbours (a discrete curvature smoothing), against the
  // growth's stretch: folds come out rounded, and stiffer bending gives fewer, broader loops
  const smoothK = 0.05;
  const bendK = 0.05 + 0.9 * bend;
  const span = 2;
  for (let i = 0; i < R; i++)
    for (let j = 0; j < columnsRound; j++) {
      const j1 = (j + 1) % C;
      // round the row
      add(idx(i, j), idx(i, j1), target(i, j), segment[j]!, stretch);
      if (i + 1 < R) {
        // the two diagonals of the cell, from the lengths either side of it
        const a = (target(i, j) + target(i + 1, j)) / 2;
        const a0 = segment[j]!;
        add(idx(i, j), idx(i + 1, j1), Math.hypot(h, a), Math.hypot(h, a0), stretch * 0.5);
        add(idx(i, j1), idx(i + 1, j), Math.hypot(h, a), Math.hypot(h, a0), stretch * 0.5);
      }
    }
  for (let i = 0; i + 1 < R; i++) for (let j = 0; j < C; j++) add(idx(i, j), idx(i + 1, j), h, h, stretch);
  // bending: a point kept from folding between neighbours one and two apart round the row, and out from the root
  for (let s = 1; s <= span; s++)
    for (let i = 0; i < R; i++)
      for (let j = 0; j < C; j++) {
        if (!closed && (j - s < 0 || j + s >= C)) continue;
        let rest = 0;
        let start = 0;
        for (let q = -s; q < s; q++) {
          const jq = (j + q + C) % C;
          rest += target(i, jq);
          start += segment[jq]!;
        }
        add(idx(i, (j - s + C) % C), idx(i, (j + s) % C), rest, start, -bendK / s);
      }
  // (a negative stiffness marks a bending constraint: it resists folding only)
  for (let i = 1; i + 1 < R; i++) for (let j = 0; j < C; j++) add(idx(i - 1, j), idx(i + 1, j), 2 * h, 2 * h, -bendK);
  // as typed arrays, the root's own constraints left out (both ends pinned)
  const live: number[] = [];
  for (let c = 0; c < cons.length / 5; c++) if (cons[c * 5]! >= C || cons[c * 5 + 1]! >= C) live.push(c);
  const count = live.length;
  const ca = new Int32Array(count);
  const cb = new Int32Array(count);
  const cRest = new Float64Array(count);
  const cStart = new Float64Array(count);
  const cK = new Float64Array(count);
  live.forEach((c, k) => {
    ca[k] = cons[c * 5]!;
    cb[k] = cons[c * 5 + 1]!;
    cRest[k] = cons[c * 5 + 2]!;
    cStart[k] = cons[c * 5 + 3]!;
    cK[k] = cons[c * 5 + 4]!;
  });

  // the membrane kept from passing through itself: points closer than this, not neighbours in the grid, pushed apart.
  // A flat hash grid (each cell's points as a linked list in typed arrays), rebuilt each pass.
  const apart = h * 0.8;
  const tableSize = 1 << Math.max(10, Math.ceil(Math.log2(n * 2)));
  const head = new Int32Array(tableSize);
  const next = new Int32Array(n);
  const cellOf = (x: number, y: number, z: number) => ((Math.imul(x, 73856093) ^ Math.imul(y, 19349663) ^ Math.imul(z, 83492791)) >>> 0) & (tableSize - 1);
  const repel = () => {
    head.fill(-1);
    for (let v = 0; v < n; v++) {
      const c = cellOf(Math.floor(pos[v * 3]! / apart), Math.floor(pos[v * 3 + 1]! / apart), Math.floor(pos[v * 3 + 2]! / apart));
      next[v] = head[c]!;
      head[c] = v;
    }
    const apart2 = apart * apart;
    for (let v = C; v < n; v++) {
      const vi = (v / C) | 0;
      const vj = v - vi * C;
      const x = pos[v * 3]!;
      const y = pos[v * 3 + 1]!;
      const z = pos[v * 3 + 2]!;
      const gx = Math.floor(x / apart);
      const gy = Math.floor(y / apart);
      const gz = Math.floor(z / apart);
      for (let ox = -1; ox <= 1; ox++)
        for (let oy = -1; oy <= 1; oy++)
          for (let oz = -1; oz <= 1; oz++)
            for (let w = head[cellOf(gx + ox, gy + oy, gz + oz)]!; w >= 0; w = next[w]!) {
              if (w <= v) continue;
              const dx = pos[w * 3]! - x;
              const dy = pos[w * 3 + 1]! - y;
              const dz = pos[w * 3 + 2]! - z;
              const d2 = dx * dx + dy * dy + dz * dz;
              if (d2 >= apart2 || d2 === 0) continue;
              const wi = (w / C) | 0;
              const wj = w - wi * C;
              const dj = closed ? Math.min(Math.abs(wj - vj), C - Math.abs(wj - vj)) : Math.abs(wj - vj);
              if (Math.abs(wi - vi) <= 2 && dj <= 2) continue;
              const d = Math.sqrt(d2);
              const push = (apart - d) / d / 2;
              pos[v * 3]! -= dx * push;
              pos[v * 3 + 1]! -= dy * push;
              pos[v * 3 + 2]! -= dz * push;
              pos[w * 3]! += dx * push;
              pos[w * 3 + 1]! += dy * push;
              pos[w * 3 + 2]! += dz * push;
            }
    }
  };

  const smoothed = new Float64Array(pos.length);
  const ramp = Math.max(1, Math.floor(iterations * 0.6));
  for (let it = 0; it < iterations; it++) {
    const g = Math.min(1, (it + 1) / ramp);
    for (let c = 0; c < count; c++) {
      const a = ca[c]!;
      const b = cb[c]!;
      const rest = cStart[c]! + (cRest[c]! - cStart[c]!) * g;
      let k = cK[c]!;
      const a3 = a * 3;
      const b3 = b * 3;
      const dx = pos[b3]! - pos[a3]!;
      const dy = pos[b3 + 1]! - pos[a3 + 1]!;
      const dz = pos[b3 + 2]! - pos[a3 + 2]!;
      const d = Math.sqrt(dx * dx + dy * dy + dz * dz);
      if (!d) continue;
      // bending resists folding only: a pair farther apart than its rest is left alone
      if (k < 0) {
        if (d > rest) continue;
        k = -k;
      }
      const wa = a < C ? 0 : 1;
      const wb = b < C ? 0 : 1;
      const s = ((d - rest) / d / (wa + wb)) * k;
      if (wa) {
        pos[a3]! += dx * s;
        pos[a3 + 1]! += dy * s;
        pos[a3 + 2]! += dz * s;
      }
      if (wb) {
        pos[b3]! -= dx * s;
        pos[b3 + 1]! -= dy * s;
        pos[b3 + 2]! -= dz * s;
      }
    }
    // curvature smoothing: round the row for every point, out from the root too inside the strip (the edge row has
    // nothing beyond it)
    smoothed.set(pos);
    for (let i = 1; i < R; i++)
      for (let j = 0; j < C; j++) {
        if (!closed && (j === 0 || j === C - 1)) continue;
        const v = idx(i, j);
        const a = idx(i, (j - 1 + C) % C);
        const b = idx(i, (j + 1) % C);
        const inner = i + 1 < R;
        const up = idx(i - 1, j);
        const down = inner ? idx(i + 1, j) : 0;
        for (let k = 0; k < 3; k++) {
          const mid = inner ? (smoothed[a * 3 + k]! + smoothed[b * 3 + k]! + smoothed[up * 3 + k]! + smoothed[down * 3 + k]!) / 4 : (smoothed[a * 3 + k]! + smoothed[b * 3 + k]!) / 2;
          pos[v * 3 + k]! += (mid - smoothed[v * 3 + k]!) * smoothK;
        }
      }
    if (it % 6 === 5) repel();
  }

  // the welded mesh, for normals that shade smoothly across a closed root's seam
  const tri: number[] = [];
  for (let i = 0; i + 1 < R; i++)
    for (let j = 0; j < columnsRound; j++) {
      const j1 = (j + 1) % C;
      const [a, b, c, d] = [idx(i, j), idx(i, j1), idx(i + 1, j), idx(i + 1, j1)];
      tri.push(a, c, b, b, c, d);
    }
  const welded: Mesh = { positions: Float32Array.from(pos), indices: Uint32Array.from(tri), attrs: {} };
  const nrm = computeNormals(welded);

  // the output: a closed root's first column repeated at the end, so `along` runs 0 to 1
  const outC = closed ? C + 1 : C;
  const outN = outC * R;
  const positions = new Float32Array(outN * 3);
  const normalsOut = new Float32Array(outN * 3);
  const depth = new Float32Array(outN);
  const alongOut = new Float32Array(outN);
  for (let i = 0; i < R; i++)
    for (let j = 0; j < outC; j++) {
      const src = idx(i, j % C);
      const dst = i * outC + j;
      positions.set(welded.positions.subarray(src * 3, src * 3 + 3), dst * 3);
      normalsOut.set(nrm.subarray(src * 3, src * 3 + 3), dst * 3);
      depth[dst] = i / (R - 1);
      alongOut[dst] = closed ? j / C : j / (C - 1);
    }
  const indices: number[] = [];
  for (let i = 0; i + 1 < R; i++)
    for (let j = 0; j + 1 < outC; j++) {
      const [a, b, c, d] = [i * outC + j, i * outC + j + 1, (i + 1) * outC + j, (i + 1) * outC + j + 1];
      indices.push(a, c, b, b, c, d);
    }
  return {
    positions,
    indices: Uint32Array.from(indices),
    normals: normalsOut,
    attrs: { depth: { size: 1, data: depth }, along: { size: 1, data: alongOut } },
  };
}

/** The root resampled to `count` points evenly along its length, each with how far along it is (0 to 1). */
function resampleRoot(root: V3[], count: number, closed: boolean): { p: V3; t: number }[] {
  const pts = closed ? [...root, root[0]!] : root;
  const cum = [0];
  for (let k = 1; k < pts.length; k++) cum.push(cum[k - 1]! + len(sub(pts[k]!, pts[k - 1]!)));
  const total = cum[cum.length - 1]!;
  const out: { p: V3; t: number }[] = [];
  let k = 0;
  for (let j = 0; j < count; j++) {
    const t = closed ? j / count : j / (count - 1);
    const want = t * total;
    while (k < pts.length - 2 && cum[k + 1]! < want) k++;
    const seg = cum[k + 1]! - cum[k]! || 1;
    const f = (want - cum[k]!) / seg;
    const a = pts[k]!;
    const b = pts[k + 1]!;
    out.push({ p: [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f], t });
  }
  return out;
}
