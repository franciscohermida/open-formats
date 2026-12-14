// Points near points, and points spread out: a hash grid for neighbour questions, and Poisson-disk picking (no two
// picked closer than a distance), which is how starts, ends, blobs and leaves are spread without clumping or rows.

import { rng, shuffle } from "./random.ts";

/** Cells either side of 0 a numeric key covers along each axis; past it a cell is keyed by a string (rare: 65,536 cells). */
const SPAN = 1 << 16;
/**
 * A cell's key: one number (51 bits) while the cell lies within `SPAN` of the origin, else a string. A cell always
 * gets the same kind of key, so the two never meet in the map. Numbers cost a lookup a fraction of a string's (a film's
 * 17,000 value lookups each searched 27 cells, and building the strings was most of its time, 2026-11-16).
 */
const cellKey = (i: number, j: number, k: number): number | string =>
  i >= -SPAN && i < SPAN && j >= -SPAN && j < SPAN && k >= -SPAN && k < SPAN ? ((i + SPAN) * 2 * SPAN + (j + SPAN)) * 2 * SPAN + (k + SPAN) : `${i},${j},${k}`;

/** A hash grid over flat xyz points. */
export class PointGrid {
  private cells = new Map<number | string, number[]>();
  readonly pos: ArrayLike<number>;
  readonly cell: number;
  constructor(pos: ArrayLike<number>, cell: number, which?: Iterable<number>) {
    this.pos = pos;
    this.cell = cell;
    if (which) for (const i of which) this.insert(i);
  }
  private keyOf(x: number, y: number, z: number) {
    return cellKey(Math.floor(x / this.cell), Math.floor(y / this.cell), Math.floor(z / this.cell));
  }
  insert(i: number) {
    const p = this.pos;
    const k = this.keyOf(p[i * 3]!, p[i * 3 + 1]!, p[i * 3 + 2]!);
    const c = this.cells.get(k);
    if (c) c.push(i);
    else this.cells.set(k, [i]);
  }
  /** Every point within `r` of (x, y, z), cell by cell and in the order each cell's points were added; `fn` returns true to stop. */
  near(x: number, y: number, z: number, r: number, fn: (i: number, d: number) => boolean | void) {
    const c = this.cell, p = this.pos;
    const i0 = Math.floor((x - r) / c), i1 = Math.floor((x + r) / c);
    const j0 = Math.floor((y - r) / c), j1 = Math.floor((y + r) / c);
    const k0 = Math.floor((z - r) / c), k1 = Math.floor((z + r) / c);
    // A point plainly too far is passed over before its exact distance (`Math.hypot`, which the callers' sums and
    // comparisons are made of) is worked out; the margin keeps every point hypot would take.
    const far = r * r * (1 + 1e-9) + 1e-30;
    for (let i = i0; i <= i1; i++)
      for (let j = j0; j <= j1; j++)
        for (let k = k0; k <= k1; k++) {
          const list = this.cells.get(cellKey(i, j, k));
          if (!list) continue;
          for (const q of list) {
            const dx = p[q * 3]! - x, dy = p[q * 3 + 1]! - y, dz = p[q * 3 + 2]! - z;
            if (dx * dx + dy * dy + dz * dz > far) continue;
            const d = Math.hypot(dx, dy, dz);
            if (d <= r && fn(q, d)) return;
          }
        }
  }
  /** The nearest point within `r`, or −1. */
  nearest(x: number, y: number, z: number, r: number): number {
    let best = -1, bd = Infinity;
    this.near(x, y, z, r, (i, d) => {
      if (d < bd) {
        bd = d;
        best = i;
      }
    });
    return best;
  }
}

export interface PoissonOptions {
  /** No two picked closer than this (a function of the candidate, for spacing that varies). */
  spacing: number | ((i: number) => number);
  seed: number;
  /** At most this many. */
  max?: number;
  /** A candidate's chance of being tried early, 0–1: likelier ones win the space. */
  weight?: (i: number) => number;
}

/** Candidates (indices of flat xyz points) thinned so none lie closer than the spacing. */
export function poissonPick(pos: ArrayLike<number>, candidates: number[], o: PoissonOptions): number[] {
  const r = rng(o.seed);
  const spacing = typeof o.spacing === "number" ? () => o.spacing as number : o.spacing;
  let order = shuffle([...candidates], r);
  if (o.weight) {
    const key = new Map(order.map((i) => [i, r() * (1 - o.weight!(i))]));
    order = order.sort((a, b) => key.get(a)! - key.get(b)!);
  }
  const maxS = typeof o.spacing === "number" ? o.spacing : Math.max(...candidates.map((i) => spacing(i)), 1e-6);
  const grid = new PointGrid(pos, Math.max(maxS, 1e-6));
  const out: number[] = [];
  for (const i of order) {
    if (o.max !== undefined && out.length >= o.max) break;
    const s = spacing(i);
    let clash = false;
    grid.near(pos[i * 3]!, pos[i * 3 + 1]!, pos[i * 3 + 2]!, s, () => (clash = true));
    if (clash) continue;
    grid.insert(i);
    out.push(i);
  }
  return out;
}
