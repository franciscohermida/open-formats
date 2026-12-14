// Walking a surface: curves grown a step at a time over a field's surface rather than routed over a mesh's points,
// heading on from the way they were going, turning a little each step, forking now and then: capillaries that don't
// look as perfect as a straight 90° grid. `fanSeeds` makes a fan of twigs from a tendril's end, `walkSurface` walks the
// twigs. The output names follow Houdini's.

import { type SparseField, settle } from "./field.ts";
import { Geometry, volumeOf } from "./geometry.ts";
import { Rebuild } from "./rebuild.ts";
import { hash } from "./random.ts";
import { type V3, cross, dot, norm, sub } from "./vec.ts";

/** `v` turned by `angle` (radians) about the unit axis `a` (Rodrigues), normalised. */
export function turnAbout(v: V3, a: V3, angle: number): V3 {
  const c = Math.cos(angle), sn = Math.sin(angle), d = dot(a, v) * (1 - c);
  const x = cross(a, v);
  return norm([v[0] * c + x[0] * sn + a[0] * d, v[1] * c + x[1] * sn + a[1] * d, v[2] * c + x[2] * sn + a[2] * d]);
}

const smoothstep = (a: number, b: number, x: number) => {
  const t = Math.max(0, Math.min(1, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};

const v3 = (a: { data: ArrayLike<number> } | undefined, i: number, fallback: V3): V3 =>
  a ? [a.data[i * 3]!, a.data[i * 3 + 1]!, a.data[i * 3 + 2]!] : fallback;

export interface FanSeedsOptions {
  /** How many twigs a fan has: 3 plus up to `1 + 4 × fullness` more, by chance. Default 0.5. */
  fullness?: number;
  /** How wide a fan opens, end to end, in radians, about each seed's `up`. Default 2.1. */
  spread?: number;
  /** Each twig turned by up to half this more, by chance. Default 0.35. */
  jitter?: number;
  /** A twig's length: 0.07 to 0.27 m by chance, times this. Default `0.6 + 0.8 × fullness`. */
  lengthScale?: number;
  /** A side seed's (`side` 1) twigs are this much shorter. Default 0.7. */
  sideLength?: number;
  /** A twig starts at half its seed's `radius`, at most this. Default 0.0042. */
  maxRadius?: number;
  /** Seeds older than this make no fan. Default no limit. */
  maxAge?: number;
  seed?: number;
}

/**
 * Each seed point into a fan of twig starts, ahead of the way it was going (a fan from a tendril's end): a
 * seed's point attributes `direction` (where it was going), `up` (the surface's normal there; the fan opens about it),
 * `radius`, `age` and `side` (1: a single twig off a tendril's side rather than a fan). Each start keeps its seed's
 * point attributes and gets `direction`, `radius`, `length`, `fan` (the seed's number), `key` (what its chances are
 * drawn from), `depth` 0 and `walkDistance` (the seed's, else 0), which `walkSurface` reads.
 */
export function fanSeeds(seeds: Geometry, options: FanSeedsOptions = {}): Geometry {
  const fullness = options.fullness ?? 0.5;
  const spread = options.spread ?? 2.1;
  const jitter = options.jitter ?? 0.35;
  const lengthScale = options.lengthScale ?? 0.6 + 0.8 * fullness;
  const sideLength = options.sideLength ?? 0.7;
  const maxRadius = options.maxRadius ?? 0.0042;
  const maxAge = options.maxAge ?? Infinity;
  const seed = Math.round(options.seed ?? 1);
  const D = seeds.get("point", "direction");
  const U = seeds.get("point", "up") ?? seeds.get("point", "normal");
  if (!D || D.size !== 3) throw new Error("fanSeeds: the seeds need a point attribute `direction` (three numbers)");
  if (!U || U.size !== 3) throw new Error("fanSeeds: the seeds need a point attribute `up` (or `normal`)");
  const R = seeds.get("point", "radius");
  const A = seeds.get("point", "age");
  const S = seeds.get("point", "side");
  const r = new Rebuild(seeds);
  const made: { dir: V3; radius: number; length: number; fan: number; key: number }[] = [];
  for (let si = 0; si < seeds.pointCount; si++) {
    if ((A ? A.data[si]! : 0) > maxAge) continue;
    const side = !!S && S.data[si * S.size]! > 0;
    const dir = v3(D, si, [1, 0, 0]);
    const up = v3(U, si, [0, 1, 0]);
    const radius = R ? R.data[si * R.size]! : 0.01;
    const count = side ? 1 : 3 + Math.floor((1 + 4 * fullness) * hash(si, seed + 221));
    for (let k = 0; k < count; k++) {
      const s = count > 1 ? (k / (count - 1) - 0.5) * spread : 0;
      const angle = s + (hash(si * 17 + k, seed + 223) - 0.5) * jitter;
      r.point(si);
      made.push({
        dir: turnAbout(dir, up, angle),
        radius: Math.min(radius * 0.5, maxRadius),
        length: (0.07 + 0.2 * hash(si * 17 + k, seed + 225)) * lengthScale * (side ? sideLength : 1),
        fan: si,
        key: si * 1000 + k,
      });
    }
  }
  const out = r.finish();
  const dir = out.add("point", "direction", { meaning: "vector", size: 3 });
  const rad = out.add("point", "radius");
  const len = out.add("point", "length");
  const fan = out.add("point", "fan", { storage: "i32" });
  const key = out.add("point", "key", { storage: "i32" });
  out.add("point", "depth", { storage: "i32" });
  // A seed from an earlier walk goes on counting from where it was.
  if (!out.get("point", "walkDistance")) out.add("point", "walkDistance");
  made.forEach((m, i) => {
    dir.data.set(m.dir, i * 3);
    rad.data[i] = m.radius;
    len.data[i] = m.length;
    fan.data[i] = m.fan;
    key.data[i] = m.key;
  });
  return out;
}

export interface WalkSurfaceOptions {
  /** The volume walked on (`volumeOf`), or the field itself. Default the surface's `field` volume. */
  volume?: string | SparseField;
  /** How far off the field's zero the walk is laid. Default 0.0006 (just off the world's triangles). */
  height?: number;
  /** The step, in metres. Default 0.008. */
  step?: number;
  /** A walk stops where the field is further than this from `height` (off the edge of what was read). Default 0.01. */
  edge?: number;
  /** Each step turns by up to half this, by chance, about the surface's normal. Default 0.4. */
  turn?: number;
  /** The chance a step forks, between a quarter and 85% of the way along. Default 0.06. */
  forkChance?: number;
  /** Forks of forks to this depth. Default 3. */
  maxDepth?: number;
  /** A fork leaves at 0.35 to 0.8 radians, to either side. */
  forkAngle?: [number, number];
  /** A fork's radius, as a share of the radius where it leaves. Default 0.8. */
  forkRadius?: number;
  /** A fork's length, as a share of what is left of its parent: 0.45 to 0.85 by chance. */
  forkLength?: [number, number];
  /** How much a walk thins to its end (0.7: to 30% of its start). Default 0.7. */
  taper?: number;
  /** No point thinner than this. Default 0.0006. */
  minRadius?: number;
  /** The growth front: a walk stops at this age, and thins to nothing over the `thinning` metres before it. Default none. */
  maxAge?: number;
  /** Default 0.12. */
  thinning?: number;
  /** Walks shorter than this many points are left out (their forks are not). Default 3. */
  minPoints?: number;
  /** At most this many walks, forks included. Default 3000. */
  maxWalks?: number;
  /** Settling steps onto the surface each step. Default 4. */
  settleSteps?: number;
  seed?: number;
}

/**
 * Curves walked over a field's surface from each start point (Houdini's VEX surface walk):
 * a step at a time, laid `height` off the field's zero, the heading kept along the surface (its normal taken out),
 * turned a little each step, forking now and then into a finer, shorter walk, to `maxDepth` deep, thinning to its end.
 * Starts are points with `direction`, and optionally `radius`, `length`, `age`, `depth`, `key`, `fan` and
 * `walkDistance` (`fanSeeds` makes them). Each walk is a polyline whose points carry their start's point attributes and
 * `normal` (the surface's), `radius`, `age` (the start's plus the distance walked), `curveu` (0 to 1 along it) and
 * `walkDistance` (from the first start, through forks); its primitive attributes are `depth`, `fan`, `key`,
 * `curvenum` (its number among the walks, left-out ones counted), `curvelength`, `walkEnd` (the `walkDistance` at its
 * end) and `endDirection` (the heading it ended on). Detail attributes are kept. `key` is an `i32`, wrapping past 2³¹,
 * which leaves every hash drawn from it the same (`hash` takes its numbers modulo 2³²).
 */
export function walkSurface(starts: Geometry, surface: Geometry | SparseField, options: WalkSurfaceOptions = {}): Geometry {
  const field =
    typeof options.volume === "object"
      ? options.volume
      : surface instanceof Geometry
        ? volumeOf(surface, options.volume ?? "field")
        : surface;
  if (!field) throw new Error(`walkSurface: no volume "${typeof options.volume === "string" ? options.volume : "field"}" on the surface`);
  const H = options.height ?? 0.0006;
  const STEP = options.step ?? 0.008;
  const edge = options.edge ?? 0.01;
  const turn = options.turn ?? 0.4;
  const forkChance = options.forkChance ?? 0.06;
  const maxDepth = options.maxDepth ?? 3;
  const [fa0, fa1] = options.forkAngle ?? [0.35, 0.8];
  const forkRadius = options.forkRadius ?? 0.8;
  const [fl0, fl1] = options.forkLength ?? [0.45, 0.85];
  const taper = options.taper ?? 0.7;
  const minRadius = options.minRadius ?? 0.0006;
  const F = options.maxAge ?? Infinity;
  const thinning = options.thinning ?? 0.12;
  const atFront = (age: number) => (Number.isFinite(F) ? smoothstep(F, F - thinning, age) : 1);
  const minPoints = options.minPoints ?? 3;
  const maxWalks = options.maxWalks ?? 3000;
  const settleSteps = options.settleSteps ?? 4;
  const seed = Math.round(options.seed ?? 1);
  const onto = (q: V3) => settle(field, q, H, settleSteps);
  const up = (q: V3): V3 => field.gradient(q[0], q[1], q[2]);

  const P = starts.get("point", "position");
  const D = starts.get("point", "direction");
  if (!P || !D || D.size !== 3) throw new Error("walkSurface: the starts need a point attribute `direction` (three numbers)");
  const one = (name: string, i: number, fallback: number) => {
    const a = starts.get("point", name);
    return a ? a.data[i * a.size]! : fallback;
  };
  type Walk = { start: number; at: V3; dir: V3; r: number; len: number; age: number; depth: number; key: number; fan: number; s0: number };
  const queue: Walk[] = [];
  for (let i = 0; i < starts.pointCount; i++)
    queue.push({
      start: i,
      at: v3(P, i, [0, 0, 0]),
      dir: v3(D, i, [1, 0, 0]),
      r: one("radius", i, 0.004),
      len: one("length", i, 0.2),
      age: one("age", i, 0),
      depth: one("depth", i, 0),
      key: starts.get("point", "key") ? one("key", i, i) : i,
      fan: starts.get("point", "fan") ? one("fan", i, i) : i,
      s0: one("walkDistance", i, 0),
    });

  const rb = new Rebuild(starts);
  const walks: { pts: V3[]; ups: V3[]; rs: number[]; ages: number[]; along: number[]; tw: Walk; no: number; end: V3 }[] = [];
  let no = 0;
  // A queue, first in first out: a fork walks after every walk queued before it.
  for (let head = 0; head < queue.length && no < maxWalks; head++) {
    const tw = queue[head]!;
    no++;
    const pts: V3[] = [], ups: V3[] = [], rs: number[] = [], ages: number[] = [];
    const steps = Math.max(2, Math.round(tw.len / STEP));
    let at: V3 = onto(tw.at), d = tw.dir;
    for (let i = 0; i <= steps; i++) {
      const age = tw.age + i * STEP;
      if (age > F) break;
      if (Math.abs(field.sample(at[0], at[1], at[2]) - H) > edge) break;
      const u = up(at);
      d = norm(sub(d, [u[0] * dot(d, u), u[1] * dot(d, u), u[2] * dot(d, u)]));
      pts.push(at);
      ups.push(u);
      rs.push(Math.max(minRadius, tw.r * (1 - taper * (i / steps)) * atFront(age)));
      ages.push(age);
      if (tw.depth < maxDepth && i > steps * 0.25 && i < steps * 0.85 && hash(tw.key * 7 + i, seed + 231) < forkChance) {
        const sgn = hash(tw.key * 7 + i, seed + 233) < 0.5 ? -1 : 1;
        queue.push({
          start: tw.start,
          at,
          dir: turnAbout(d, u, sgn * (fa0 + (fa1 - fa0) * hash(tw.key * 7 + i, seed + 235))),
          r: rs[rs.length - 1]! * forkRadius,
          len: (steps - i) * STEP * (fl0 + (fl1 - fl0) * hash(tw.key, seed + 237)),
          age,
          depth: tw.depth + 1,
          key: tw.key * 13 + i,
          fan: tw.fan,
          s0: tw.s0 + i * STEP,
        });
      }
      d = turnAbout(d, u, (hash(tw.key * 31 + i, seed + 239) - 0.5) * turn);
      at = onto([at[0] + d[0] * STEP, at[1] + d[1] * STEP, at[2] + d[2] * STEP]);
    }
    if (pts.length < minPoints) continue;
    walks.push({ pts, ups, rs, ages, along: pts.map((_, i) => tw.s0 + i * STEP), tw, no: no - 1, end: d });
  }

  for (const w of walks) {
    const first = rb.pointCount;
    for (let i = 0; i < w.pts.length; i++) rb.pointFrom([w.tw.start], [1]);
    for (let i = 0; i < w.pts.length; i++) rb.vertexFrom(first + i, [], []);
    rb.primitive(-1, { kind: "polyline", closed: false });
  }
  const out = rb.finish();
  // What the starts held to steer the walk (`up` was the fan's axis; the walk's own is `normal`).
  for (const name of ["direction", "length", "depth", "key", "fan", "side", "up"]) out.remove("point", name);
  const pos = out.get("point", "position") ? out.write("point", "position") : out.add("point", "position");
  const nrm = out.add("point", "normal");
  const rad = out.add("point", "radius");
  const age = out.add("point", "age");
  const cu = out.add("point", "curveu");
  const wd = out.add("point", "walkDistance");
  const depth = out.add("primitive", "depth", { storage: "i32" });
  const fan = out.add("primitive", "fan", { storage: "i32" });
  const key = out.add("primitive", "key", { storage: "i32" });
  const num = out.add("primitive", "curvenum", { storage: "i32" });
  const clen = out.add("primitive", "curvelength");
  const wend = out.add("primitive", "walkEnd");
  const edir = out.add("primitive", "endDirection", { meaning: "vector", size: 3 });
  let p = 0;
  walks.forEach((w, q) => {
    const n = w.pts.length;
    for (let i = 0; i < n; i++, p++) {
      pos.data.set(w.pts[i]!, p * 3);
      nrm.data.set(w.ups[i]!, p * 3);
      rad.data[p] = w.rs[i]!;
      age.data[p] = w.ages[i]!;
      cu.data[p] = n > 1 ? i / (n - 1) : 0;
      wd.data[p] = w.along[i]!;
    }
    depth.data[q] = w.tw.depth;
    fan.data[q] = w.tw.fan;
    key.data[q] = w.tw.key | 0;
    num.data[q] = w.no;
    clen.data[q] = (n - 1) * STEP;
    wend.data[q] = w.along[n - 1]!;
    edir.data.set(w.end, q * 3);
  });
  return out;
}

export interface TwigBulbsOptions {
  /** The volume walked on (`volumeOf`), or the field itself. Default the surface's `field` volume. */
  volume?: string | SparseField;
  /** A curve's chance of a bulb. Default 0.65. */
  chance?: number;
  /** A bulb's radius: from, to, by chance, times `scale`. Default [0.003, 0.007]. */
  size?: [number, number];
  /** Default 1. */
  scale?: number;
  /** How far off the field's zero the tip is laid, as the walk. Default 0.0006. */
  height?: number;
  /** The walk's step, for the tip's `walkDistance` and where its bead sits. Default 0.008. */
  step?: number;
  seed?: number;
}

/**
 * A bulb on twigs' tips:

 * a curve, by chance (by its primitive `key`), drawn on three points along its `endDirection`, each a bulb's radius
 * × 0.6 further and laid on the surface, at the tip's radius, its last point at 0.3 of it, so the bulb is the twig
 * swelling and rounding off. Writes primitive attributes for `beadCurves`: `bulb` (how much wider the bulb's bead is,
 * 0 for none; it sits 2.5 steps from the end) and `beadPoints` (the points before the tip, whose length the beads by
 * chance are spread over). The new points copy the tip's attributes, `walkDistance` going on a step each.
 */
export function twigBulbs(curves: Geometry, surface: Geometry | SparseField, options: TwigBulbsOptions = {}): Geometry {
  const field =
    typeof options.volume === "object" ? options.volume : surface instanceof Geometry ? volumeOf(surface, options.volume ?? "field") : surface;
  if (!field) throw new Error(`twigBulbs: no volume "${typeof options.volume === "string" ? options.volume : "field"}" on the surface`);
  const P = curves.get("point", "position")?.data;
  const R = curves.get("point", "radius");
  const E = curves.get("primitive", "endDirection");
  const K = curves.get("primitive", "key");
  if (!P || !R || !E) throw new Error("twigBulbs: the curves need point `radius` and primitive `endDirection` (as walkSurface writes)");
  const chance = options.chance ?? 0.65;
  const [z0, z1] = options.size ?? [0.003, 0.007];
  const scale = options.scale ?? 1;
  const H = options.height ?? 0.0006;
  const step = options.step ?? 0.008;
  const seed = Math.round(options.seed ?? 1);
  const r = new Rebuild(curves);
  const made: { q: number; tip: number; added: number[]; at: V3[]; rb: number }[] = [];
  const map = new Int32Array(curves.pointCount).fill(-1);
  const copy = (p: number) => (map[p]! >= 0 ? map[p]! : (map[p] = r.point(p)));
  for (let q = 0; q < curves.primitiveCount; q++) {
    const s = curves.primStart[q]!, e = curves.primStart[q + 1]!;
    for (let v = s; v < e; v++) r.vertex(copy(curves.pointOf[v]!), v);
    const key = K ? K.data[q]! : q;
    if (curves.kindOf(q) === "polyline" && e - s >= 2 && hash(key, seed + 47) < chance) {
      const tip = curves.pointOf[e - 1]!;
      const d: V3 = [E.data[q * 3]!, E.data[q * 3 + 1]!, E.data[q * 3 + 2]!];
      const rb = (z0 + (z1 - z0) * hash(key, seed + 48)) * scale;
      const t: V3 = [P[tip * 3]!, P[tip * 3 + 1]!, P[tip * 3 + 2]!];
      const added: number[] = [];
      const at: V3[] = [];
      for (let k = 1; k <= 3; k++) {
        const p = r.point(tip);
        added.push(p);
        at.push(settle(field, [t[0] + d[0] * rb * 0.6 * k, t[1] + d[1] * rb * 0.6 * k, t[2] + d[2] * rb * 0.6 * k], H, 4));
        r.vertex(p, e - 1);
      }
      made.push({ q, tip, added, at, rb });
    }
    r.primitive(q, { changed: true });
  }
  const out = r.finish({ topologyChanged: made.length > 0 });
  const pos = out.write("point", "position").data;
  const rad = out.write("point", "radius").data;
  const wd = out.get("point", "walkDistance") ? out.write("point", "walkDistance").data : undefined;
  const cu = out.get("point", "curveu") ? out.write("point", "curveu").data : undefined;
  const bulb = out.add("primitive", "bulb");
  const beadPoints = out.add("primitive", "beadPoints", { storage: "i32" });
  for (let q = 0; q < out.primitiveCount; q++) beadPoints.data[q] = out.primStart[q + 1]! - out.primStart[q]!;
  for (const m of made) {
    const tipOut = map[m.tip]!;
    const tr = R.data[m.tip * R.size]!;
    m.added.forEach((p, k) => {
      pos.set(m.at[k]!, p * 3);
      rad[p] = k === 2 ? tr * 0.3 : tr;
      if (wd) wd[p] = wd[tipOut]! + (k + 1) * step;
    });
    const n = out.primStart[m.q + 1]! - out.primStart[m.q]!;
    beadPoints.data[m.q] = n - 3;
    bulb.data[m.q] = m.rb / tr - 1;
    if (cu) for (let v = out.primStart[m.q]!, i = 0; v < out.primStart[m.q + 1]!; v++, i++) cu[out.pointOf[v]!] = i / (n - 1);
  }
  return out;
}
