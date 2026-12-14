// Generators: phyllotaxis, grow vines.

import { Geometry } from "./geometry.ts";
import { computeNormals, graphOf } from "./mesh.ts";
import { chainsOf, flowOf, growNetwork } from "./graph.ts";
import { tube } from "./curve.ts";
import { rng } from "./random.ts";
import { geometryFromMesh, meshFromGeometry } from "./convert.ts";
import { merge } from "./edit.ts";

// --- Generators ------------------------------------------------------------------------------------------------------

export interface PhyllotaxisOptions {
  /** 1 to 20,000. Default 600. */
  count?: number;
  /** Default 1. */
  radius?: number;
  /** The turn from one point to the next, in degrees. Default 137.508 (the golden angle). */
  angle?: number;
  /** How high the middle is lifted. Default 0.25. */
  dome?: number;
  /** `dome`: normals off the dome; `outward`: straight out from the middle (petals, spokes). Default `dome`. */
  facing?: "dome" | "outward";
  /** `disc` fills in by the square root of the count (even packing); `ring` keeps every point on the rim. Default `disc`. */
  layout?: "disc" | "ring";
  /** Also give each point `up` along +Z, so copies stood along an outward normal lie flat (`copyToPoints`). Default false. */
  up?: boolean;
}

/**
 * Points in a sunflower's spiral: each turned the golden angle from the last and set out by the square root of its
 * number, so they pack evenly; a dome lifts the middle (Vogel, 1979). Each has a `scale` growing toward the rim, a
 * `normal` off the dome or outward, and an `id`.
 */
export function phyllotaxis(options: PhyllotaxisOptions = {}): Geometry {
  const n = Math.min(20000, Math.max(1, Math.round(options.count ?? 600)));
  const R = options.radius ?? 1;
  const turn = ((options.angle ?? 137.508) * Math.PI) / 180;
  const dome = options.dome ?? 0.25;
  const g = new Geometry();
  const positions = new Float32Array(n * 3);
  const normals = new Float32Array(n * 3);
  const scales = new Float32Array(n);
  for (let k = 0; k < n; k++) {
    const t = options.layout === "ring" ? 1 : Math.sqrt((k + 0.5) / n);
    const r = R * t;
    const a = k * turn;
    const x = r * Math.cos(a);
    const y = r * Math.sin(a);
    positions.set([x, y, dome * (1 - t * t)], k * 3);
    // The dome z = d(1 - r²/R²): its slope gives the normal.
    const gx = (2 * dome * x) / (R * R || 1);
    const gy = (2 * dome * y) / (R * R || 1);
    const l = Math.hypot(gx, gy, 1);
    if (options.facing === "outward") normals.set([Math.cos(a), Math.sin(a), 0], k * 3);
    else normals.set([gx / l, gy / l, 1 / l], k * 3);
    scales[k] = 0.35 + 0.65 * t;
  }
  g.addPoints(positions);
  g.add("point", "normal").data.set(normals);
  g.add("point", "scale").data.set(scales);
  const id = g.add("point", "id");
  for (let k = 0; k < n; k++) id.data[k] = k;
  if (options.up) {
    const up = g.add("point", "up");
    for (let k = 0; k < n; k++) up.data[k * 3 + 2] = 1;
  }
  return g;
}

export interface GrowVinesOptions {
  /** 1 to 50. Default 3. */
  roots?: number;
  /** 1 to 5,000. Default 120. */
  targets?: number;
  /** How much later branches ride earlier ones into trunks, 0 to 1. Default 0.85. */
  share?: number;
  /** The trunk's radius. Default 0.035. */
  thickness?: number;
  /** The tips' radius. Default 0.004. */
  tip?: number;
  /** 3 to 24. Default 6. */
  sides?: number;
  /** Default 1. */
  seed?: number;
}

/**
 * Branches grown over a surface's polygons from its lowest points to random targets, each joining what has grown where
 * cheapest, so trunks form and fork late (`growNetwork`); each branch a tube as thick as the tips it feeds (the pipe
 * model, `flowOf`), lifted off the surface by its own radius and its corners rounded.
 */
export function growVines(surface: Geometry, options: GrowVinesOptions = {}): Geometry {
  const clampTo = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
  const mesh = meshFromGeometry(surface);
  const n = mesh.positions.length / 3;
  if (n < 3) return new Geometry();
  const pos = mesh.positions;
  const normals = mesh.normals?.length === pos.length ? mesh.normals : computeNormals(mesh);
  const graph = graphOf(mesh);
  const random = rng(Math.round(options.seed ?? 1) * 104729 + 7);
  // Roots: picked among the lowest twentieth of the points; targets: anywhere, at random.
  const byHeight = Array.from({ length: n }, (_, v) => v).sort((a, b) => pos[a * 3 + 2]! - pos[b * 3 + 2]!);
  const low = byHeight.slice(0, Math.max(1, Math.floor(n / 20)));
  const roots = [...new Set(Array.from({ length: clampTo(Math.round(options.roots ?? 3), 1, 50) }, () => low[Math.floor(random() * low.length)]!))];
  const targets = Array.from({ length: clampTo(Math.round(options.targets ?? 120), 1, 5000) }, () => Math.floor(random() * n));
  const net = growNetwork(graph, pos, roots, targets, { share: clampTo(options.share ?? 0.85, 0, 1) });
  const flow = flowOf(net, n);
  let most = 1;
  for (const v of net.members) most = Math.max(most, flow[v]!);
  const trunk = options.thickness ?? 0.035;
  const tip = options.tip ?? 0.004;
  const radiusAt = (v: number) => tip + (trunk - tip) * Math.sqrt(flow[v]! / most);
  const sides = clampTo(Math.round(options.sides ?? 6), 3, 24);
  const tubes = chainsOf(net, n).map((run) => {
    // Each point lifted off the surface by its own radius, so the tube lies on it; corners rounded (Chaikin), the
    // radius carried along as a fourth coordinate.
    let pts = run.map((v) => {
      const r = radiusAt(v);
      return [pos[v * 3]! + normals[v * 3]! * r, pos[v * 3 + 1]! + normals[v * 3 + 1]! * r, pos[v * 3 + 2]! + normals[v * 3 + 2]! * r, r];
    });
    for (let k = 0; k < 2 && pts.length > 2; k++) {
      const next = [pts[0]!];
      for (let i = 0; i + 1 < pts.length; i++) {
        const a = pts[i]!;
        const b = pts[i + 1]!;
        next.push(a.map((x, c) => 0.75 * x + 0.25 * b[c]!), a.map((x, c) => 0.25 * x + 0.75 * b[c]!));
      }
      next.push(pts[pts.length - 1]!);
      pts = next;
    }
    const t = tube(pts.map((q) => [q[0]!, q[1]!, q[2]!] as [number, number, number]), pts.map((q) => q[3]!), sides, false);
    return geometryFromMesh({ positions: t.positions, indices: t.indices, attrs: {} });
  });
  return tubes.length ? merge(tubes) : new Geometry();
}

