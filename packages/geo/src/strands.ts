// Strands over surfaces, as operators on `Geometry`: the drawing of a growth taken apart so an editor can compose it in
// a graph: growth over time (`growthMask`), a strand swept along a curve with a profile pressed to the surface
// (`sweep`), beads swelling in a strand's own skin (`beadCurves`), veins over a strand's back (`veinCurves`), and the
// skin's web of fine veins (`veinWeb`).

import { type Attribute, Geometry, select } from "./geometry.ts";
import { chaikin } from "./curve.ts";
import { fbm3, noise3, ridged3 } from "./noise.ts";
import { hash } from "./random.ts";
import { type V3, cross, norm, sub } from "./vec.ts";

const smoothstep = (a: number, b: number, x: number) => {
  const t = Math.max(0, Math.min(1, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};

/** The polylines a pattern picks (every polyline when none), in order. */
function curvesOf(g: Geometry, pattern?: string): number[] {
  const picked = pattern ? select(g, "primitive", pattern) : null;
  const out: number[] = [];
  for (let q = 0; q < g.primitiveCount; q++) if (g.kindOf(q) === "polyline" && (!picked || picked[q])) out.push(q);
  return out;
}

function pointAttribute(g: Geometry, name: string, who: string): Attribute {
  const a = g.get("point", name);
  if (!a) throw new Error(`${who}: no point attribute "${name}"`);
  return a;
}

// --- Growth over time -------------------------------------------------------------------------------------------------

export interface GrowthMaskOptions {
  /** How far it has grown, 0 to 1 of its whole age. */
  grown: number;
  /** The age attribute. Default `along`. */
  along?: string;
  /** The whole age. Default the detail attribute `maxAlong`, else the largest age on the curves. */
  maxAlong?: number;
  /** How far behind the front a strand reaches full size. Default 0.12 (12 cm). */
  front?: number;
  /** The radius thinned toward the front. Default `radius`; none there leaves only the cut. */
  radius?: string;
  /** The curves grown: a primitive group's pattern. Default every polyline. */
  curves?: string;
}

/**
 * Growth at a moment: each curve cut where its age passes the front (a point at most `grown` of the way through the
 * whole age; the first point beyond it ends the curve), and the radius thinned toward the front (full size `front`
 * behind it, nothing at it). Animate `grown` from 0 to 1 and it grows.
 */
export function growthMask(g: Geometry, options: GrowthMaskOptions): Geometry {
  const A = pointAttribute(g, options.along ?? "along", "growthMask");
  const curves = new Set(curvesOf(g, options.curves));
  let whole = options.maxAlong ?? g.get("detail", "maxAlong")?.data[0];
  if (whole === undefined) {
    whole = 0;
    for (const q of curves) for (const p of g.primitivePoints(q)) if (Number.isFinite(A.data[p]!)) whole = Math.max(whole, A.data[p]!);
  }
  const F = options.grown * whole + 1e-6;
  const front = options.front ?? 0.12;
  const out = g.derive();
  const R = g.get("point", options.radius ?? "radius");
  if (R) {
    const w = out.write("point", options.radius ?? "radius");
    const done = new Uint8Array(g.pointCount);
    for (const q of curves)
      for (const p of g.primitivePoints(q)) {
        if (done[p]) continue;
        done[p] = 1;
        w.data[p] = R.data[p]! * smoothstep(F, F - front, A.data[p]!);
      }
  }
  // The curves cut: each keeps its points up to the first past the front, and goes when fewer than two are left.
  const pointOf: number[] = [];
  const starts = [0];
  const kinds: number[] = [];
  const closed: number[] = [];
  const keep: number[] = [];
  const firstVertex: number[] = [];
  for (let q = 0; q < g.primitiveCount; q++) {
    const s = g.primStart[q]!;
    let end = g.primStart[q + 1]!;
    if (curves.has(q)) {
      let e = s;
      while (e < end && A.data[g.pointOf[e]!]! <= F) e++;
      end = e;
      if (end - s < 2) continue;
    }
    for (let v = s; v < end; v++) (pointOf.push(g.pointOf[v]!), firstVertex.push(v));
    starts.push(pointOf.length);
    kinds.push(g.primKind[q]!);
    closed.push(curves.has(q) && end < g.primStart[q + 1]! ? 0 : g.primClosed[q]!);
    keep.push(q);
  }
  out.pointOf = Int32Array.from(pointOf);
  out.primStart = Int32Array.from(starts);
  out.primKind = Uint8Array.from(kinds);
  out.primClosed = Uint8Array.from(closed);
  for (const [name, a] of [...out.attributes.vertex]) {
    const o = { ...a, data: a.data.constructor === Float32Array ? new Float32Array(pointOf.length * a.size) : a.storage === "u8" ? new Uint8Array(pointOf.length * a.size) : new Int32Array(pointOf.length * a.size) };
    firstVertex.forEach((v, i) => o.data.set(a.data.subarray(v * a.size, (v + 1) * a.size), i * a.size));
    out.attributes.vertex.set(name, o);
  }
  for (const [name, a] of [...out.attributes.primitive]) {
    const o = { ...a, data: a.storage === "f32" ? new Float32Array(keep.length * a.size) : a.storage === "u8" ? new Uint8Array(keep.length * a.size) : new Int32Array(keep.length * a.size) };
    keep.forEach((q, i) => o.data.set(a.data.subarray(q * a.size, (q + 1) * a.size), i * a.size));
    out.attributes.primitive.set(name, o);
  }
  return out;
}

// --- Sweep ------------------------------------------------------------------------------------------------------------

/** A profile point: across (side), up, and its normal's across and up, for a strand of radius 1. */
export type ProfilePoint = [number, number, number, number];

/** A three-sided thread (for capillaries). */
export const THREAD: ProfilePoint[] = [
  [1, 0, 0.6, 0.8],
  [0, 0.75, 0, 1],
  [-1, 0, -0.6, 0.8],
];

/** A rounded back pressed flat: a half-ellipse from one foot over to the other, `h` its height over its half-width (for tendrils). */
export const roundBack = (h: number, n = 5): ProfilePoint[] =>
  Array.from({ length: n }, (_, i) => {
    const t = (Math.PI * i) / (n - 1);
    const x = Math.cos(t), y = Math.sin(t);
    const nl = Math.hypot(x * h, y) || 1;
    return [x, y * h, (x * h) / nl, y / nl];
  });

export interface SweepOptions {
  /** The curves swept: a primitive group's pattern. Default every polyline. */
  curves?: string;
  /** `round` (a rounded back, `height` high, `sides` points round), `thread`, or the profile's points. Default `round`. */
  profile?: "round" | "thread" | ProfilePoint[];
  /** A round profile's height over its half-width. Default 1 (a half-circle). */
  height?: number;
  /** A round profile's points. Default 7. */
  sides?: number;
  /** Each point's radius: a point attribute, or one number. Default `radius`. */
  radius?: string | number;
  /** The way the profile's up faces at each point: a point attribute. Default `normal` (pressed to the surface). */
  up?: string;
  /** Narrowed toward each curve's end to this share of its radius (1: none). Default 1. */
  taper?: number;
  /** The profile turned about the curve, in radians a metre. Default 0. */
  twist?: number;
  /** The profile is a closed loop: its last point joins its first (a tube, a ribbon's band). Default false. */
  closed?: boolean;
  /**
   * Each end closed by a polygon over the profile (across its open side when the profile is open, as a round back's
   * flat underside), with points of its own facing along the curve. Default false.
   */
  caps?: boolean;
  /**
   * Also write where each point sits on the strand: `across` on the vertices (−1 to 1 round the profile, its first
   * point to its last; round a closed profile's seam 1 on one side and −1 on the other, as a UV seam) and `along` on
   * the points (metres from the curve's start), for a shader drawing veins or fibres along it. A curve attribute of
   * either name is replaced. Default false.
   */
  coordinates?: boolean;
}

/**
 * A profile swept along curves (Houdini's Sweep, Blender's Curve to Mesh): at each point the profile set across the
 * curve, its up toward the point's `up` (the surface's normal, so the strand lies pressed flat on what it grows on), its
 * width the point's radius. Open underneath and at the ends, unless `closed` (the profile a loop)
 * or `caps` (each end a polygon). Polygons, point normals from the profile, every point attribute of the curve carried
 * onto its ring (an age, a phase, a bead). A profile is a list of points across the curve,
 * `[side, up, normal side, normal up]` at radius 1, counter-clockwise seen from the curve's start looking along it (a
 * closed one either way round: a clockwise loop is walked the other way, so its walls and caps face out).
 */
export function sweep(g: Geometry, options: SweepOptions = {}): Geometry {
  const P = g.get("point", "position")!.data;
  const U = pointAttribute(g, options.up ?? "normal", "sweep");
  const profile = options.profile === "thread" ? THREAD : Array.isArray(options.profile) ? options.profile : roundBack(options.height ?? 1, options.sides ?? 7);
  const k = profile.length;
  const radiusOf = typeof options.radius === "number" ? () => options.radius as number : (() => {
    const R = pointAttribute(g, options.radius ?? "radius", "sweep");
    return (p: number) => R.data[p * R.size]!;
  })();
  const carried = [...g.attributes.point].filter(([n, a]) => n !== "position" && n !== "normal" && !a.group);
  const pos: number[] = [];
  const nrm: number[] = [];
  const sourceOf: number[] = [];
  const faces: number[][] = [];
  const taper = options.taper ?? 1;
  const twist = options.twist ?? 0;
  const closed = options.closed ?? false;
  // The profile's turn: counter-clockwise in (side, up) faces back along the curve (side × up is −tangent).
  let area = 0;
  for (let j = 0; j < k; j++) area += profile[j]![0] * profile[(j + 1) % k]![1] - profile[(j + 1) % k]![0] * profile[j]![1];
  const ring = (start: number) => Array.from({ length: k }, (_, j) => start + j);
  // A clockwise loop would face its walls in: it is walked the other way round, and its caps follow the walls.
  const flip = closed && area < 0;
  // Round the profile, on each face corner: a closed profile's seam reads 1 on one side and −1 on the other.
  const acrossOf = (j: number) => (k > 1 ? -1 + (2 * j) / (closed ? k : k - 1) : 0);
  const across: number[][] = [];
  const along: number[] = [];
  for (const q of curvesOf(g, options.curves)) {
    const pts = [...g.primitivePoints(q)];
    const n = pts.length;
    if (n < 2) continue;
    const at = (i: number): V3 => [P[pts[i]! * 3]!, P[pts[i]! * 3 + 1]!, P[pts[i]! * 3 + 2]!];
    let s = 0;
    const lengths = [0];
    for (let i = 1; i < n; i++) lengths.push((s += Math.hypot(...sub(at(i), at(i - 1)))));
    const base = pos.length / 3;
    for (let i = 0; i < n; i++) {
      const t = norm(sub(at(Math.min(n - 1, i + 1)), at(Math.max(0, i - 1))));
      const up: V3 = [U.data[pts[i]! * U.size]!, U.data[pts[i]! * U.size + 1]!, U.data[pts[i]! * U.size + 2]!];
      let side = norm(cross(t, up));
      let u = cross(side, t);
      if (twist) {
        const a = twist * lengths[i]!;
        const [c, sn] = [Math.cos(a), Math.sin(a)];
        side = [side[0] * c + u[0] * sn, side[1] * c + u[1] * sn, side[2] * c + u[2] * sn];
        u = cross(side, t);
      }
      const p = at(i);
      const r = radiusOf(pts[i]!) * (taper === 1 || s === 0 ? 1 : 1 - (1 - taper) * (lengths[i]! / s));
      for (const [sx, uy, nx, ny] of profile) {
        pos.push(p[0] + side[0] * sx * r + u[0] * uy * r, p[1] + side[1] * sx * r + u[1] * uy * r, p[2] + side[2] * sx * r + u[2] * uy * r);
        const nn = norm([side[0] * nx + u[0] * ny, side[1] * nx + u[1] * ny, side[2] * nx + u[2] * ny]);
        nrm.push(nn[0], nn[1], nn[2]);
        sourceOf.push(pts[i]!);
        along.push(lengths[i]!);
      }
      if (i < n - 1)
        for (let j = 0; j < (closed ? k : k - 1); j++) {
          const a = base + i * k + j;
          const b = base + (i + 1) * k + j;
          const a1 = base + i * k + ((j + 1) % k);
          const b1 = base + (i + 1) * k + ((j + 1) % k);
          // In this order the quad fans into two triangles: (a, b, a+1) and (a+1, b, b+1).
          faces.push(flip ? [b1, b, a, a1] : [a1, a, b, b1]);
          const [cj, cj1] = [acrossOf(j), j + 1 === k ? 1 : acrossOf(j + 1)];
          across.push([cj1, cj, cj, cj1]);
        }
    }
    if (options.caps && k >= 3)
      for (const end of [0, n - 1]) {
        const t = norm(sub(at(Math.min(n - 1, end + 1)), at(Math.max(0, end - 1))));
        const out: V3 = end === 0 ? [-t[0], -t[1], -t[2]] : t;
        const first = pos.length / 3;
        for (let j = 0; j < k; j++) {
          const v = base + end * k + j;
          pos.push(pos[v * 3]!, pos[v * 3 + 1]!, pos[v * 3 + 2]!);
          nrm.push(out[0], out[1], out[2]);
          sourceOf.push(pts[end]!);
          along.push(lengths[end]!);
        }
        // Each cap runs its edges against the walls', so walls and caps wind alike (on a closed profile the whole faces
        // out). The caps have points of their own (their flat normals), so to `pieces` each cap is a piece of its own.
        const loop = ring(first);
        const capLoop = (end === 0) !== flip ? loop : loop.reverse();
        faces.push(capLoop);
        across.push(capLoop.map((p) => acrossOf(p - first)));
      }
  }
  const out = new Geometry();
  out.addPoints(pos);
  const vertices = faces.flat();
  out.pointOf = Int32Array.from(vertices);
  let v0 = 0;
  out.primStart = Int32Array.from([0, ...faces.map((f) => (v0 += f.length))]);
  out.primKind = new Uint8Array(faces.length);
  out.primClosed = new Uint8Array(faces.length).fill(1);
  out.add("point", "normal").data.set(nrm);
  for (const [name, a] of carried) {
    const o = out.add("point", name, { storage: a.storage, size: a.size, meaning: a.meaning, origin: a.origin, anonymous: a.anonymous });
    if (a.strings) o.strings = a.strings.slice();
    sourceOf.forEach((p, i) => o.data.set(a.data.subarray(p * a.size, (p + 1) * a.size), i * a.size));
  }
  if (options.coordinates) {
    out.add("vertex", "across").data.set(across.flat());
    out.add("point", "along").data.set(along);
  }
  return out;
}

// --- Beads ------------------------------------------------------------------------------------------------------------

export interface BeadCurvesOptions {
  /** The curves beaded: a primitive group's pattern. Default every polyline. */
  curves?: string;
  /** The radius swelled. Default `radius`. */
  radius?: string;
  /**
   * How beads are placed by chance: `tendril` (drawn by the curve's number) or `twig` (drawn by the primitive attribute
   * `key`, as `walkSurface` writes it). Default `tendril`.
   */
  placement?: "tendril" | "twig";
  /** About how many beads a metre at most. Default 2.5; on twigs 9. */
  perMetre?: number;
  /** Where along a curve beads may sit, as shares of its length. Default [0.12, 0.88]; on twigs [0.15, 0.85]. */
  span?: [number, number];
  /** How much wider than the strand a bead is: from, to. Default [0.7, 1.5]; on twigs [1.3, 2.5]. */
  wider?: [number, number];
  /**
   * The beads themselves, instead of by chance: each on primitive `curve`, `at` metres along it, `wider` times wider
   * than the strand there. A curve `twigBulbs` gave a tip bulb also takes it (its primitive `bulb`, 2.5 steps from the end),
   * and spreads the beads by chance over its `beadPoints`, the points before the tip: beaded twigs in two calls.
   */
  places?: readonly { curve: number; at: number; wider: number }[];
  /** The distance between a curve's points. Default its length over its steps (curves taken as evenly stepped). */
  step?: number;
  /** Default 1. */
  seed?: number;
  /** How much each point is a bead, 0 to 1, written here: the profile's own value. Default `bead`. */
  bead?: string;
  /**
   * The bead's profile along the strand, x from −1 to 1 across its length. `round`: a half circle, √(1 − x²), as long
   * as the bead is wide (× 1.05); it meets the strand with a step, a cuff or a napkin ring. `soft`: (1 − x²)², a little
   * longer (× 1.4), leaving the strand level, a marble under the skin. Default `round`.
   */
  profile?: "round" | "soft";
}

/**
 * Beads in a strand's own skin, as marbles under a stocking: each curve's radius swelled round a few bead centres
 * into a round profile, a bead `wider` times wider than the strand there and as long as it is wide; `bead` says how
 * much each point is one (for colour, or a bead that squeezes in place). Curves are taken as evenly stepped. Placed by
 * chance as on tendrils (seeds `seed + 71` to `+ 77`, curves numbered from 1 in order) or as on twigs (seeds `seed + 91`
 * to `+ 97`, by `key`), or beads given in `places`.
 */
export function beadCurves(g: Geometry, options: BeadCurvesOptions = {}): Geometry {
  const out = g.derive();
  const name = options.radius ?? "radius";
  pointAttribute(g, name, "beadCurves");
  const R = out.write("point", name);
  const B = out.get("point", options.bead ?? "bead") ? out.write("point", options.bead ?? "bead") : out.add("point", options.bead ?? "bead");
  const P = g.get("point", "position")!.data;
  const seed = Math.round(options.seed ?? 1);
  const twig = options.placement === "twig";
  const soft = options.profile === "soft";
  const [s0, s1] = options.span ?? (twig ? [0.15, 0.85] : [0.12, 0.88]);
  const [w0, w1] = options.wider ?? (twig ? [1.3, 2.5] : [0.7, 1.5]);
  const perMetre = options.perMetre ?? (twig ? 9 : 2.5);
  const keys = g.get("primitive", "key");
  const lengthAttr = g.get("primitive", "beadPoints");
  const bulbAttr = g.get("primitive", "bulb");
  const given = new Map<number, { at: number; wider: number }[]>();
  for (const b of options.places ?? []) given.set(b.curve, [...(given.get(b.curve) ?? []), b]);
  curvesOf(g, options.curves).forEach((q, index) => {
    const run = index + 1;
    const key = keys ? keys.data[q]! : q;
    const pts = [...g.primitivePoints(q)];
    const n = pts.length;
    if (n < 2) return;
    let arc = 0;
    for (let i = 1; i < n; i++) {
      const [a, b] = [pts[i - 1]! * 3, pts[i]! * 3];
      arc += Math.hypot(P[b]! - P[a]!, P[b + 1]! - P[a + 1]!, P[b + 2]! - P[a + 2]!);
    }
    const step = options.step ?? arc / (n - 1);
    // Beads by chance spread over the curve, or over the points before a tip drawn on (`twigBulbs`' `beadPoints`).
    const runLen = (lengthAttr ? lengthAttr.data[q]! : n) * step;
    const beads: { at: number; wider: number }[] = [];
    if (options.places) beads.push(...(given.get(q) ?? []));
    else if (twig) {
      const count = Math.floor(runLen * perMetre * hash(key, seed + 91) + hash(key, seed + 93));
      for (let k = 0; k < count; k++)
        beads.push({ at: runLen * (s0 + (s1 - s0) * hash(key * 11 + k, seed + 95)), wider: w0 + (w1 - w0) * hash(key * 11 + k, seed + 97) });
    } else {
      const count = Math.floor(runLen * perMetre * hash(run, seed + 71) + hash(run, seed + 73));
      for (let k = 0; k < count; k++)
        beads.push({ at: runLen * (s0 + (s1 - s0) * hash(run * 13 + k, seed + 75)), wider: w0 + (w1 - w0) * hash(run * 13 + k, seed + 77) });
    }
    // A tip bulb (`twigBulbs`) is one more bead, beside those by chance.
    if (bulbAttr && bulbAttr.data[q]! > 0) beads.push({ at: (n - 2.5) * step, wider: bulbAttr.data[q]! });
    const rs = pts.map((p) => R.data[p]!);
    const base = rs.slice();
    const bead = rs.map(() => 0);
    for (const { at, wider } of beads) {
      const ci = Math.max(0, Math.min(n - 1, Math.round(at / step)));
      const half = base[ci]! * (1 + wider) * (soft ? 1.4 : 1.05);
      for (let i = 0; i < n; i++) {
        const x = (i * step - at) / half;
        if (Math.abs(x) >= 1) continue;
        const round = soft ? (1 - x * x) ** 2 : Math.sqrt(1 - x * x);
        rs[i] = Math.max(rs[i]!, base[i]! * (1 + wider * round));
        bead[i] = Math.max(bead[i]!, round);
      }
    }
    pts.forEach((p, i) => {
      R.data[p] = rs[i]!;
      B.data[p] = Math.max(B.data[p]!, bead[i]!);
    });
  });
  return out;
}

// --- Veins ------------------------------------------------------------------------------------------------------------

export interface VeinCurvesOptions {
  /** The strands veined: a primitive group's pattern. Default every polyline. */
  curves?: string;
  /** The strands' radius (before beads: a bead swells over its veins and hides them). Default `radius`. */
  radius?: string;
  /** The strands' up. Default `normal`. */
  up?: string;
  /** A vein's radius as a share of a tenth of its strand's. Default 1. */
  veins?: number;
  /** A strand thinner than this carries none. Default 0.005. */
  least?: number;
  /** Corners cut (Chaikin) this many times. Default 1. */
  smooth?: number;
  /** Default 1. */
  seed?: number;
}

/**
 * Veins over strands' backs: one or two thin curves (two on a strand thick enough) wandering across each strand's
 * back by a noise, kept to its upper part at the height its profile has there, ending where the strand gets too thin.
 * Polylines with a point `radius`, a `normal` (the strand's up, so `sweep` lays them on it) and the strand's other point
 * attributes carried (its age), corners cut; sweep them or tube them. Seeded `seed + 71`.
 */
export function veinCurves(g: Geometry, options: VeinCurvesOptions = {}): Geometry {
  const P = g.get("point", "position")!.data;
  const R = pointAttribute(g, options.radius ?? "radius", "veinCurves");
  const U = pointAttribute(g, options.up ?? "normal", "veinCurves");
  const veins = options.veins ?? 1;
  const least = options.least ?? 0.005;
  const nzV = noise3(Math.round(options.seed ?? 1) + 71);
  const carried = [...g.attributes.point].filter(([n, a]) => n !== "position" && n !== "normal" && n !== (options.radius ?? "radius") && a.storage === "f32" && !a.group && a.size === 1);
  const lines: { pts: V3[]; values: number[][] }[] = [];
  for (const q of curvesOf(g, options.curves)) {
    const run = [...g.primitivePoints(q)];
    if (run.length <= 2) continue;
    const at = (i: number): V3 => [P[run[i]! * 3]!, P[run[i]! * 3 + 1]!, P[run[i]! * 3 + 2]!];
    const mean = run.reduce((s, p) => s + R.data[p]!, 0) / run.length;
    const lanes = mean > 0.01 ? 2 : 1;
    for (let lane = 0; lane < lanes; lane++) {
      const pts: V3[] = [];
      const values: number[][] = [];
      for (let i = 0; i < run.length; i++) {
        const p = run[i]!;
        const r = R.data[p]!;
        if (r < least) break;
        const x = at(i);
        const u: V3 = [U.data[p * 3]!, U.data[p * 3 + 1]!, U.data[p * 3 + 2]!];
        const t = norm(sub(at(Math.min(run.length - 1, i + 1)), at(Math.max(0, i - 1))));
        const side = norm(cross(t, u));
        const o = Math.max(-0.6, Math.min(0.6, 0.45 * fbm3(nzV, x[0] * 9 + lane * 13.1, x[1] * 9, x[2] * 9 - lane * 7.7, 2) + (lane ? 0.25 : -0.25)));
        const h = 0.6 * Math.sqrt(1 - o * o) * r + 0.0006;
        pts.push([x[0] + side[0] * o * r + u[0] * h, x[1] + side[1] * o * r + u[1] * h, x[2] + side[2] * o * r + u[2] * h]);
        values.push([Math.max(0.0009, r * 0.1 * veins), u[0], u[1], u[2], ...carried.map(([, a]) => a.data[p]!)]);
      }
      if (pts.length > 2) {
        const c = chaikin({ points: pts, values }, options.smooth ?? 1);
        lines.push({ pts: c.points, values: c.values! });
      }
    }
  }
  const out = new Geometry();
  const all = lines.flatMap((l) => l.pts.flat());
  out.addPoints(all);
  const radius = out.add("point", "radius");
  const normal = out.add("point", "normal");
  const others = carried.map(([name, a]) => out.add("point", name, { meaning: a.meaning, anonymous: a.anonymous }));
  let p = 0;
  const runs: number[][] = [];
  for (const l of lines) {
    const first = p;
    runs.push(Array.from({ length: l.pts.length }, (_, i) => first + i));
    for (const v of l.values) {
      radius.data[p] = v[0]!;
      const l = Math.hypot(v[1]!, v[2]!, v[3]!) || 1;
      normal.data.set([v[1]! / l, v[2]! / l, v[3]! / l], p * 3);
      others.forEach((o, k) => (o.data[p] = v[k + 4]!));
      p++;
    }
  }
  if (runs.length) out.addPrimitives("polyline", runs, false);
  return out;
}

/**
 * A web of fine veins in a skin, as a point attribute 0 to 1: the crests of a ridged noise (by default
 * `smoothstep(0.8, 0.96, ridged)` at 24 a metre, seeded `seed + 71`).

 */
export function veinWeb(g: Geometry, options: { attribute?: string; scale?: number; seed?: number; from?: number; to?: number } = {}): Geometry {
  const P = g.get("point", "position")!.data;
  const n = noise3(Math.round(options.seed ?? 1) + 71);
  const s = options.scale ?? 24;
  const out = g.derive();
  const a = out.add("point", options.attribute ?? "vein");
  for (let p = 0; p < g.pointCount; p++) a.data[p] = smoothstep(options.from ?? 0.8, options.to ?? 0.96, ridged3(n, P[p * 3]! * s, P[p * 3 + 1]! * s, P[p * 3 + 2]! * s, 2));
  return out;
}
