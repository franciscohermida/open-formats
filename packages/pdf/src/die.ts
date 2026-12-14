// A dieline as pieces: each piece's cut outline and cut-outs (curves kept as arcs), its slits and its folds, read from a
// die's cut and crease lines, or from a drawing of its panels, for a folding editor to fold. Its tolerances were
// learned on real dies (a display's ArtiosCAD die, cartons, printers' own inks, panel drawings).

import { type InkGroup, apply, mm, pageTurn } from "./dieline.ts";
import { commands, type PdfGeometry } from "./index.ts";
import { type Point, arcBetween, arcOf, area2, cross, dot, facesOf, inside, len, lerp, segmentCrossing, sub, toSegment, welder } from "@open-formats/geo/plane";

// the plane geometry the die is read with, for drawing what comes back (an edge's arc from its bulge)
export type { Point } from "@open-formats/geo/plane";
export { arcBetween, arcOf } from "@open-formats/geo/plane";

/** What a group of lines is in a die: cut, crease (fold), a drawing of the panels' outlines, or not part of it. */
export type DieRole = "cut" | "crease" | "outline";

/** A path of a die, in millimetres on the page as viewers show it (y down): each anchor with its incoming and outgoing handle. */
export interface DiePath {
  kind: DieRole;
  closed: boolean;
  pts: [Point, Point, Point][];
  /**
   * Where a line drawn twice keeps its better copy: `band` read back from a thin filled band as a line or arc,
   * `polyline` read back from one only as a polyline. A path as drawn has none.
   */
  outlined?: "band" | "polyline";
}

/** A ring: its corners in order, and the bulge of each edge from a corner to the next (0 straight; `arcOf`). */
export interface DieLoop {
  outline: Point[];
  bulges: number[];
}

/** An open line: its corners, and each edge's bulge (one fewer than the corners). */
export interface DieLine {
  points: Point[];
  bulges: number[];
}

/**
 * A fold: one straight line, however many pieces the die drew it in. A cut-crease folds with cuts along it; a perforation
 * is a line of short cuts and ties, with no crease (it folds, or tears).
 */
export interface DieCrease {
  a: Point;
  b: Point;
  kind: "crease" | "cut-crease" | "perforation";
}

export interface DiePiece extends DieLoop {
  /** In mm², from its corners (its curves as cut), its cut-outs taken away. */
  area: number;
  /** Cut-outs (windows), each a ring. */
  holes: DieLoop[];
  /** Cuts on it that enclose nothing (relief cuts, slits, a slot's three sides as one line). */
  slits: DieLine[];
  creases: DieCrease[];
}

/** Something the reading changed from what the file draws, for a person to see and check. */
export interface DieChange {
  kind:
    | "nick" // a cut stopping short of another, joined to it as the cutting would leave it
    | "joined" // a fold drawn in pieces (dashes, a cut-crease's cuts between them) made one line
    | "aligned" // a fold's pieces lying a little apart across its line, put on one line
    | "lined-up" // a panel drawing's corners moved onto their neighbours'
    | "doubled" // a cut drawn twice a little apart, one copy kept
    | "left-out"; // a line the reading can't use (a curved crease)
  /** Where, on the page in mm. */
  at: Point;
  /** How far, in mm: the gap closed, the widest gap joined, the furthest a piece or corner moved. */
  by: number;
  /** In words, for the person. */
  note: string;
}

export interface Die {
  /** Largest first. */
  pieces: DiePiece[];
  /** What lies on no piece: cuts outside every piece's outline, creases off the board. */
  stray: { cuts: DieLine[]; creases: DieCrease[] };
  changes: DieChange[];
}

/**
 * How the reading judges a die, in millimetres (and degrees). The defaults were learned on real dies
 * (`DIE_DEFAULTS`); none is a standard, so each can be changed.
 */
export interface DieTolerances {
  /** How far a Bézier's points may lie from the straight line or arc that replaces it. */
  tol: number;
  /** Corners closer than this are one. */
  join: number;
  /** The longest gap a cut's free end is joined across to a cut ahead of it (a nick). */
  nick: number;
  /** How far off the way a cut was going (degrees) the cut it is joined to may lie: further is a cut passing beside. */
  nickAngle: number;
  /** The longest gap a fold's pieces are joined across. */
  dash: number;
  /** A fold's pieces this far apart across its line are one fold. */
  across: number;
  /** ... and when their directions differ by this many degrees at most. */
  parallel: number;
  /** A cut ending this close to a fold's line stops the fold being joined across it. */
  stop: number;
  /** The longest straight cut, free at both ends, that a fold takes in as one of its cut-crease's cuts. */
  cutCrease: number;
  /** Cut lines closer than this all along are one line drawn twice. */
  double: number;
  /** Faces smaller than this (mm²) are no piece. */
  tiny: number;
  /** A filled shape read back as the line it was outlined from: at most this wide on average. */
  bandWidth: number;
  /** ... and at least this many times as long as it is wide. */
  bandRatio: number;
  /** How far the band's centre may stray from the straight line or arc that replaces it. */
  bandTol: number;
}

export const DIE_DEFAULTS: DieTolerances = {
  tol: 0.02,
  join: 0.05,
  nick: 3,
  nickAngle: 35,
  dash: 8,
  across: 0.15,
  parallel: 0.03,
  stop: 0.3,
  cutCrease: 15,
  double: 0.15,
  tiny: 1,
  bandWidth: 1,
  bandRatio: 4,
  bandTol: 0.05,
};

export type DieOptions = Partial<DieTolerances>;

export interface PanelOptions extends DieOptions {
  /** Corners whose x or y lie this close (mm) are lined up first: panel drawings are drawn loosely. */
  snap?: number;
  /**
   * Sides two panels share that are cut, not folded (a flap drawn touching its lid): each a segment on the page in mm.
   * A shared side lying along one of these (within 0.5 mm) is cut.
   */
  cutSides?: [Point, Point][];
}

// ---------------------------------------------------------------------------------------------------------------------
// From the PDF

// a score that doesn't cut through (kiss, half or partial cut) folds, so it is a crease here; `rill` only as a word's start
// (German Rillung, not Drill)
const CREASE = /crease|creas|hendido|\brill|fold|ritz|perf|score|kiss.?cut|half.?cut|partial.?cut/i;
const CUT = /cut|corte|knife|stanz|profile|kontur|\bdie\b/i;
// Lines in a die's inks that are no part of the cutting: ArtiosCAD's coating, bleed, copy and print areas, its unknifed
// lines, dimensions and notes; varnish-free areas; registration; a "Non Printing" ink of its own.
const NOT_DIE = /unknifed|annotation|dimension|text|coating|bleed|copy area|print images|registration|varnish|^non printing\b/i;

/** What an ink group is in a die, by its ink's name: cut, crease, or nothing (undefined). */
export function dieRole(group: InkGroup): DieRole | undefined {
  // stroked lines, or lines outlined into thin fills in a spot colour of their own
  if ((!group.color && !group.ink.endsWith("(filled)")) || NOT_DIE.test(group.ink)) return undefined;
  // several inks at once (DeviceN) is artwork, even when one of them is the die's
  if (group.ink.includes(" + ")) return undefined;
  if (CREASE.test(group.ink)) return "crease";
  if (CUT.test(group.ink)) return "cut";
  return undefined;
}

/**
 * Each group's role, guessed: by ink name (`dieRole`); when no group's ink says cut, a drawing of the panels (closed
 * outlines in a plain colour on a layer whose name says die or cut, as some cartons draw theirs), with its curved
 * sides in a cutter guide's ink as cuts. A person corrects the guess where it is wrong.
 */
export function guessRoles(groups: InkGroup[]): { group: InkGroup; role: DieRole }[] {
  const named = groups.flatMap((group) => {
    const role = dieRole(group);
    return role ? [{ group, role }] : [];
  });
  if (named.some((n) => n.role === "cut" && !/guide/i.test(n.group.ink))) return named;
  const outlines = groups
    .filter((g) => g.color && !g.color.names.length && /die|cut/i.test(g.layer) && g.paths.filter((p) => p.closed).length >= 3)
    .sort((a, b) => b.paths.length - a.paths.length);
  return outlines[0] ? [{ group: outlines[0], role: "outline" }, ...named] : named;
}

/** The groups' paths as a die's, in millimetres on the page as viewers show it (`pageTurn`). */
export function diePaths(geometry: PdfGeometry, roles: { group: InkGroup; role: DieRole }[], options: DieOptions = {}): DiePath[] {
  const o = { ...DIE_DEFAULTS, ...options };
  const { matrix } = pageTurn(geometry);
  const at = (x: number, y: number): Point => apply(matrix, [x, y]).map(mm) as Point;
  const out: DiePath[] = [];
  for (const { group, role } of roles) {
    for (const path of group.paths) {
      // a filled shape is a line outlined into a thin band: its centre line, when it is one
      const subpaths: DiePath[] = [];
      let pts: [Point, Point, Point][] = [];
      const flush = (closed: boolean) => {
        if (closed && pts.length > 1 && len(sub(pts[0]![0], pts[pts.length - 1]![0])) < 1e-6) {
          // closed on its start: the last anchor is the first, and its incoming handle the first's
          pts[0]![1] = pts[pts.length - 1]![1];
          pts.pop();
        }
        if (pts.length > 1) subpaths.push({ kind: role, closed: closed && pts.length > 2, pts });
        pts = [];
      };
      for (const c of commands(path.d)) {
        if (c[0] === "M") {
          flush(false);
          const p = at(c[1], c[2]);
          pts.push([p, p, p]);
        } else if (c[0] === "L") {
          const p = at(c[1], c[2]);
          pts.push([p, p, p]);
        } else if (c[0] === "C") {
          const last = pts[pts.length - 1];
          if (last) last[2] = at(c[1], c[2]);
          const p = at(c[5], c[6]);
          pts.push([p, at(c[3], c[4]), p]);
        } else {
          const start = pts[0]?.[0];
          flush(true);
          if (start) pts = [[start, start, start]];
        }
      }
      flush(false);
      if (path.stroke) out.push(...subpaths);
      else if (subpaths.length === 1 && subpaths[0]!.closed) {
        const line = bandLine(subpaths[0]!, o);
        if (line) out.push(line);
      }
    }
  }
  return out;
}

/**
 * **The line a thin filled band was outlined from** (Illustrator's Outline Stroke turns a die's lines into fills): its
 * two ends found as the band's farthest-apart points with the cap around each, its two long sides walked from cap to
 * cap and averaged. The centre comes back as one straight line or one arc (as Béziers, which `readDie` reads back as
 * an arc) when it lies within 0.05 mm of one, else as a polyline simplified to that. Undefined for anything that isn't
 * a band: wider than a millimetre, or not at least three times as long as it is wide (outlined type, a glue area).
 */
function bandLine(ring: DiePath, o: DieTolerances): DiePath | undefined {
  // the outline as points, each Bézier span sampled
  const r: Point[] = [];
  const n = ring.pts.length;
  for (let i = 0; i < n; i++) {
    const [a, , aOut] = ring.pts[i]!;
    const [b, bIn] = ring.pts[(i + 1) % n]!;
    r.push(a);
    if (!same(aOut, a, 1e-9) || !same(bIn, b, 1e-9)) for (let k = 1; k < 16; k++) r.push(bezierAt(a, aOut, bIn, b, k / 16));
  }
  const area = Math.abs(area2(r)) / 2;
  let perimeter = 0;
  for (let i = 0; i < r.length; i++) perimeter += len(sub(r[(i + 1) % r.length]!, r[i]!));
  const width = (2 * area) / perimeter;
  if (!(width > 0) || width > o.bandWidth || perimeter / 2 < o.bandRatio * width) return undefined;
  // the ends: the farthest-apart pair, each with the cap around it (the points within a little over the width of it)
  let [i0, j0, far] = [0, 0, 0];
  for (let i = 0; i < r.length; i++)
    for (let j = i + 1; j < r.length; j++) {
      const d = len(sub(r[i]!, r[j]!));
      if (d > far) [i0, j0, far] = [i, j, d];
    }
  const at = (k: number) => r[((k % r.length) + r.length) % r.length]!;
  const cap = (k: number): [number, number] => {
    let [back, fwd] = [k, k];
    while (fwd - back < r.length - 2 && len(sub(at(back - 1), at(k))) <= 1.2 * width) back--;
    while (fwd - back < r.length - 2 && len(sub(at(fwd + 1), at(k))) <= 1.2 * width) fwd++;
    return [back, fwd];
  };
  const [b1, f1] = cap(i0);
  const [b2, f2] = cap(j0);
  // the two sides, cap to cap
  const side = (from: number, to: number) => {
    const pts: Point[] = [];
    for (let k = from; pts.length <= r.length; k++) {
      pts.push(at(k));
      if ((((k - to) % r.length) + r.length) % r.length === 0) return pts;
    }
    return undefined;
  };
  const sideA = side(f1, b2);
  const sideB = side(f2, b1);
  if (!sideA || !sideB || sideA.length < 2 || sideB.length < 2) return undefined;
  const lengthOf = (pts: Point[]) => pts.slice(1).reduce((t, p, k) => t + len(sub(p, pts[k]!)), 0);
  const steps = Math.min(400, Math.max(8, Math.ceil(lengthOf(sideA) / 0.25)));
  // a side as points at even steps along it
  const resample = (pts: Point[]) => {
    const total = lengthOf(pts);
    const out: Point[] = [];
    let k = 0;
    let walked = 0;
    for (let s = 0; s <= steps; s++) {
      const want = (total * s) / steps;
      while (k < pts.length - 2 && walked + len(sub(pts[k + 1]!, pts[k]!)) < want) {
        walked += len(sub(pts[k + 1]!, pts[k]!));
        k++;
      }
      const seg = len(sub(pts[k + 1]!, pts[k]!)) || 1;
      out.push(lerp(pts[k]!, pts[k + 1]!, Math.min(1, Math.max(0, (want - walked) / seg))));
    }
    return out;
  };
  const a = resample(sideA);
  const b = resample(sideB).reverse();
  const centre = a.map((p, k) => lerp(p, b[k]!, 0.5));
  const start = centre[0]!;
  const end = centre[centre.length - 1]!;
  const mid = centre[Math.floor(centre.length / 2)]!;
  const corner = (p: Point): [Point, Point, Point] => [p, p, p];
  if (centre.every((p) => toSegment(p, start, end) <= o.bandTol)) return { kind: ring.kind, closed: false, pts: [corner(start), corner(end)], outlined: "band" };
  // an arc through its ends and middle
  const circle = circleThrough(start, mid, end);
  if (circle && centre.every((p) => Math.abs(len(sub(p, circle.centre)) - circle.r) <= o.bandTol)) {
    const angle = (p: Point) => Math.atan2(p[1] - circle.centre[1], p[0] - circle.centre[0]);
    const norm = (x: number) => (((x % (2 * Math.PI)) + 3 * Math.PI) % (2 * Math.PI)) - Math.PI;
    const a0 = angle(start);
    // the way round that passes the middle
    let sweep = norm(angle(end) - a0);
    const toMid = norm(angle(mid) - a0);
    if (Math.sign(toMid) !== Math.sign(sweep) || Math.abs(toMid) > Math.abs(sweep)) sweep = sweep > 0 ? sweep - 2 * Math.PI : sweep + 2 * Math.PI;
    return { kind: ring.kind, closed: false, pts: arcBeziers(circle.centre, circle.r, a0, sweep), outlined: "band" };
  }
  return { kind: ring.kind, closed: false, pts: simplify(centre, o.bandTol).map(corner), outlined: "polyline" };
}

function circleThrough(p: Point, q: Point, s: Point): { centre: Point; r: number } | undefined {
  const d = 2 * (p[0] * (q[1] - s[1]) + q[0] * (s[1] - p[1]) + s[0] * (p[1] - q[1]));
  if (Math.abs(d) < 1e-12) return undefined;
  const sq = (v: Point) => v[0] * v[0] + v[1] * v[1];
  const centre: Point = [
    (sq(p) * (q[1] - s[1]) + sq(q) * (s[1] - p[1]) + sq(s) * (p[1] - q[1])) / d,
    (sq(p) * (s[0] - q[0]) + sq(q) * (p[0] - s[0]) + sq(s) * (q[0] - p[0])) / d,
  ];
  return { centre, r: len(sub(p, centre)) };
}

/** An arc as a path's anchors with their Bézier handles, a span per quarter turn at most. */
function arcBeziers(c: Point, r: number, a0: number, sweep: number): [Point, Point, Point][] {
  const spans = Math.max(1, Math.ceil(Math.abs(sweep) / (Math.PI / 2) - 1e-9));
  const step = sweep / spans;
  const h = (4 / 3) * Math.tan(step / 4) * r;
  const pts: [Point, Point, Point][] = [];
  for (let s = 0; s <= spans; s++) {
    const a = a0 + step * s;
    const p: Point = [c[0] + Math.cos(a) * r, c[1] + Math.sin(a) * r];
    const t: Point = [-Math.sin(a), Math.cos(a)];
    const handleIn: Point = s === 0 ? p : [p[0] - t[0] * h, p[1] - t[1] * h];
    const handleOut: Point = s === spans ? p : [p[0] + t[0] * h, p[1] + t[1] * h];
    pts.push([p, handleIn, handleOut]);
  }
  return pts;
}

/** A polyline with the points that lie within `tol` of the line between their neighbours taken out (Douglas–Peucker). */
function simplify(pts: Point[], tol: number): Point[] {
  if (pts.length < 3) return pts;
  let [at, far] = [0, 0];
  for (let k = 1; k < pts.length - 1; k++) {
    const d = toSegment(pts[k]!, pts[0]!, pts[pts.length - 1]!);
    if (d > far) [at, far] = [k, d];
  }
  if (far <= tol) return [pts[0]!, pts[pts.length - 1]!];
  return [...simplify(pts.slice(0, at + 1), tol).slice(0, -1), ...simplify(pts.slice(at), tol)];
}

/** A page's die, from the groups' roles: through `readPanels` when one is a drawing of the panels, else `readDie`. */
export function dieOf(geometry: PdfGeometry, roles: { group: InkGroup; role: DieRole }[], options: DieOptions & PanelOptions = {}): Die {
  const paths = diePaths(geometry, roles, options);
  return paths.some((p) => p.kind === "outline") ? readPanels(paths, options) : readDie(paths, options);
}

// ---------------------------------------------------------------------------------------------------------------------
// Curves

interface Edge {
  a: Point;
  b: Point;
  bulge: number;
  /** How good a copy it is of a line drawn twice: 2 drawn, 1 a band read as a line or arc, 0 a band read as a polyline. */
  rank?: number;
}

const same = (p: Point, q: Point, tol: number) => len(sub(p, q)) <= tol;

function bezierAt(p0: Point, c0: Point, c1: Point, p3: Point, t: number): Point {
  const u = 1 - t;
  return [
    u * u * u * p0[0] + 3 * u * u * t * c0[0] + 3 * u * t * t * c1[0] + t * t * t * p3[0],
    u * u * u * p0[1] + 3 * u * u * t * c0[1] + 3 * u * t * t * c1[1] + t * t * t * p3[1],
  ];
}

/**
 * A Bézier span as edges: straight, an arc, or halved until each half is one. A span is an arc when its quarter points
 * and its middle lie within `tol` of the circle and its middle is the arc's own (its apex): the other way round the
 * same circle passes the points-on-circle test too.
 */
function spanEdges(p0: Point, c0: Point, c1: Point, p3: Point, tol: number, depth = 0): Edge[] {
  const samples = [0.25, 0.5, 0.75].map((t) => bezierAt(p0, c0, c1, p3, t));
  if (samples.every((p) => toSegment(p, p0, p3) <= tol)) return [{ a: p0, b: p3, bulge: 0 }];
  // on a circle: the turn from the chord to the start's tangent is half the arc's (a quarter for the bulge)
  const chord = sub(p3, p0);
  const tangent = same(c0, p0, 1e-9) ? sub(c1, p0) : sub(c0, p0);
  const half = Math.atan2(cross(chord, tangent), dot(chord, tangent));
  for (const bulge of [Math.tan(half / 2), -Math.tan(half / 2)]) {
    const arc = arcOf(p0, p3, bulge);
    if (!arc) continue;
    const onCircle = samples.every((p) => Math.abs(len(sub(p, arc.centre)) - arc.r) <= tol);
    const c = len(chord);
    const apex: Point = [(p0[0] + p3[0]) / 2 - (chord[1] / c) * ((bulge * c) / 2), (p0[1] + p3[1]) / 2 + (chord[0] / c) * ((bulge * c) / 2)];
    if (onCircle && same(apex, samples[1]!, tol * 2)) return [{ a: p0, b: p3, bulge }];
  }
  if (depth > 10) return [{ a: p0, b: p3, bulge: 0 }];
  // de Casteljau at the middle
  const a = lerp(p0, c0, 0.5);
  const b = lerp(c0, c1, 0.5);
  const c = lerp(c1, p3, 0.5);
  const d = lerp(a, b, 0.5);
  const e = lerp(b, c, 0.5);
  const m = lerp(d, e, 0.5);
  return [...spanEdges(p0, a, d, m, tol, depth + 1), ...spanEdges(m, e, c, p3, tol, depth + 1)];
}

function pathEdges(p: DiePath, tol: number): Edge[] {
  const n = p.closed ? p.pts.length : p.pts.length - 1;
  const out: Edge[] = [];
  for (let i = 0; i < n; i++) {
    const [a, , aOut] = p.pts[i]!;
    const [b, bIn] = p.pts[(i + 1) % p.pts.length]!;
    if (same(a, b, 1e-6)) continue;
    out.push(...spanEdges(a, aOut, bIn, b, tol));
  }
  const rank = p.outlined === "polyline" ? 0 : p.outlined === "band" ? 1 : 2;
  return out.map((e) => ({ ...e, rank }));
}

/** The same edge drawn twice (dies often are) kept once. */
function unique(edges: Edge[]): Edge[] {
  const r = (v: number) => Math.round(v * 20);
  const key = (e: Edge) => `${r(e.a[0])},${r(e.a[1])},${r(e.b[0])},${r(e.b[1])},${Math.round(e.bulge * 1000)}`;
  const seen = new Set<string>();
  return edges.filter((e) => {
    const k = key(e);
    if (seen.has(k) || seen.has(key({ a: e.b, b: e.a, bulge: -e.bulge }))) return false;
    seen.add(k);
    return true;
  });
}

const flatten = (e: Edge): Point[] => [e.a, ...arcBetween(e.a, e.b, e.bulge), e.b];
const round = (v: number) => Math.round(v * 1000) / 1000;
/** To the thousandth of a millimetre, as the corners are: a crease ending on a corner lands on it exactly. */
const roundPoint = (p: Point): Point => [round(p[0]), round(p[1])];

// ---------------------------------------------------------------------------------------------------------------------
// Folds

/**
 * Straight pieces lying on one line, joined where they meet or nearly (`gap` apart at most): each run its two ends, put
 * on the line its pieces share, so a fold's pieces drawn a few hundredths apart come out exactly on one line. `crease`
 * says which pieces are creases. A run of creases takes in the cut pieces between them when there are two or more (a
 * cut-crease's cut dashes); one cut alone between creases is a slot on the fold's line and stays a cut. A run of three
 * or more cut pieces and no crease is a perforation (a cut-and-tie line), whose ties a nick must not close. A gap where a
 * cut meets the line (`stops`) is never bridged: a lid's and a dust flap's creases either side of a relief notch stay
 * two folds.
 *
 * Pieces are one line's when their directions differ by `parallel` degrees at most (a vertical line's pieces leaning
 * either way among them) and they lie within `across` of each other; the line is the one their pieces fit, each weighed
 * by its length, so a short piece a little off can't tilt a long fold.
 */
function joinRuns(
  pieces: { a: Point; b: Point; crease: boolean; i: number }[],
  gap: number,
  o: DieTolerances,
  changes: DieChange[] | undefined,
  stops: Point[] = [],
): { a: Point; b: Point; members: number[]; kind: DieCrease["kind"] }[] {
  // each piece's direction as an angle in [0, π): a line has no way round
  const lines = pieces
    .map((p) => {
      const d = sub(p.b, p.a);
      const angle = (((Math.atan2(d[1], d[0]) % Math.PI) + Math.PI) % Math.PI) as number;
      return { p, angle, length: len(d) };
    })
    .filter((x) => x.length > 0)
    .sort((x, y) => x.angle - y.angle);
  // by direction: runs of angles within `parallel` of the one before, the last run joining the first across π
  const tolerance = (o.parallel * Math.PI) / 180;
  const byAngle: (typeof lines)[] = [];
  for (const x of lines) {
    const last = byAngle[byAngle.length - 1];
    if (last && x.angle - last[last.length - 1]!.angle <= tolerance) last.push(x);
    else byAngle.push([x]);
  }
  if (byAngle.length > 1 && byAngle[0]![0]!.angle + Math.PI - byAngle[byAngle.length - 1]!.at(-1)!.angle <= tolerance) byAngle[0]!.push(...byAngle.pop()!);
  const runs: { a: Point; b: Point; members: number[]; kind: DieCrease["kind"] }[] = [];
  for (const alike of byAngle) {
    // the direction they share: their doubled angles averaged, each weighed by its length (a direction and its reverse
    // are one line)
    const [cx, cy] = alike.reduce(([sx, sy], x) => [sx + Math.cos(2 * x.angle) * x.length, sy + Math.sin(2 * x.angle) * x.length], [0, 0]);
    const theta = Math.atan2(cy, cx) / 2;
    const dir: Point = [Math.cos(theta), Math.sin(theta)];
    const normal: Point = [-dir[1], dir[0]];
    const along = (p: Point) => dot(p, dir);
    const across = (p: Point) => cross(dir, p);
    // then by how far across: pieces within `across` of each other
    const placed = alike.map((x) => ({ ...x, offset: across(lerp(x.p.a, x.p.b, 0.5)) })).sort((x, y) => x.offset - y.offset);
    const groups: (typeof placed)[] = [];
    for (const x of placed) {
      const last = groups[groups.length - 1];
      if (last && x.offset - last[last.length - 1]!.offset <= o.across) last.push(x);
      else groups.push([x]);
    }
    for (const group of groups) {
      const weight = group.reduce((t, x) => t + x.length, 0);
      const offset = group.reduce((t, x) => t + x.offset * x.length, 0) / weight;
      const onLine = (p: Point): Point => {
        const k = offset - across(p);
        return [p[0] + normal[0] * k, p[1] + normal[1] * k];
      };
      // where other cuts meet this line, as distances along it
      const blocked = stops.filter((p) => Math.abs(across(p) - offset) <= o.stop).map(along);
      const spans = group
        .map((x) => {
          const [s, e] = [along(x.p.a), along(x.p.b)].sort((u, v) => u - v) as [number, number];
          return { s, e, p: x.p, offset: x.offset };
        })
        .sort((x, y) => x.s - y.s);
      const emit = (ps: typeof spans, kind: DieCrease["kind"], widest: number) => {
        const ends = ps.flatMap((x) => [x.p.a, x.p.b]);
        const lo = ends.reduce((m, p) => (along(p) < along(m) ? p : m));
        const hi = ends.reduce((m, p) => (along(p) > along(m) ? p : m));
        const run = { a: onLine(lo), b: onLine(hi), members: ps.map((x) => x.p.i), kind };
        runs.push(run);
        if (!changes) return;
        const middle = roundPoint(lerp(run.a, run.b, 0.5));
        const what = kind === "perforation" ? "a perforation" : "a fold";
        if (ps.length > 1) changes.push({ kind: "joined", at: middle, by: round(widest), note: `${what} drawn in ${ps.length} pieces made one line (widest gap ${widest.toFixed(2)} mm)` });
        const moved = Math.max(...ps.map((x) => Math.abs(x.offset - offset)));
        if (moved > 0.01) changes.push({ kind: "aligned", at: middle, by: round(moved), note: `${what}'s pieces up to ${moved.toFixed(3)} mm off its line put on it` });
      };
      const flush = (cur: { ps: typeof spans; widest: number } | undefined) => {
        if (!cur) return;
        const ps = [...cur.ps];
        if (!ps.some((x) => x.p.crease)) {
          if (ps.length >= 3) emit(ps, "perforation", cur.widest);
          return;
        }
        while (!ps[0]!.p.crease) ps.shift();
        while (!ps[ps.length - 1]!.p.crease) ps.pop();
        const cuts = ps.filter((x) => !x.p.crease).length;
        if (cuts >= 2) return emit(ps, "cut-crease", cur.widest);
        // one cut between creases is a slot: the creases either side of it are folds of their own
        let part: typeof spans = [];
        const done = () => {
          if (part.length) emit(part, "crease", widestOf(part));
          part = [];
        };
        for (const x of ps) {
          if (x.p.crease) part.push(x);
          else done();
        }
        done();
      };
      const widestOf = (ps: typeof spans) => ps.slice(1).reduce((w, x, k) => Math.max(w, x.s - ps[k]!.e), 0);
      let cur: { e: number; ps: typeof spans; widest: number } | undefined;
      for (const sp of spans) {
        const bridged = cur && sp.s <= cur.e + gap && !blocked.some((t) => t >= cur!.e - o.join && t <= sp.s + o.join);
        if (cur && bridged) {
          cur.widest = Math.max(cur.widest, sp.s - cur.e);
          cur.e = Math.max(cur.e, sp.e);
          cur.ps.push(sp);
        } else {
          flush(cur);
          cur = { e: sp.e, ps: [sp], widest: 0 };
        }
      }
      flush(cur);
    }
  }
  return runs;
}

/** The nearest point to `p` on an edge given as its points (`flatten`), its curve as cut. */
function nearestOn(pts: Point[], p: Point): Point {
  let best: Point = pts[0]!;
  let bestD = Infinity;
  for (let i = 0; i + 1 < pts.length; i++) {
    const a = pts[i]!;
    const d = sub(pts[i + 1]!, a);
    const l2 = dot(d, d);
    const t = l2 ? Math.max(0, Math.min(1, dot(sub(p, a), d) / l2)) : 0;
    const q = lerp(a, pts[i + 1]!, t);
    const dq = len(sub(p, q));
    if (dq < bestD) {
      bestD = dq;
      best = q;
    }
  }
  return best;
}

// ---------------------------------------------------------------------------------------------------------------------
// A cutting die

/** A corner's number: corners within `join` of each other share one (`welder`). */
type Spot = (p: Point) => number;

/**
 * **A die's cut and crease lines as pieces.** Each Bézier span that runs on a circle becomes one edge with its bulge
 * (a CAD die draws arcs); a fold drawn in pieces (dashes; a cut-crease's cut dashes of 15 mm or less between crease
 * dashes) becomes one line; a cut stopping short of another ahead of it (within 35° of its way and `nick` of it, as
 * ArtiosCAD's nicks are) is joined to it. The faces the cut lines enclose are nested: the outermost a piece, inside it
 * its cut-outs, inside a cut-out another piece. Cuts that enclose nothing are the slits of the piece they lie on.
 */
export function readDie(paths: DiePath[], options: DieOptions = {}): Die {
  const o = { ...DIE_DEFAULTS, ...options };
  const { tol, nick, dash } = o;
  const { join } = o;
  const changes: DieChange[] = [];
  const spot = welder(join);
  const cuts = withoutDoubles(unique(paths.filter((p) => p.kind === "cut").flatMap((p) => pathEdges(p, tol))), spot, o.double, changes);
  const creaseAll = unique(paths.filter((p) => p.kind === "crease").flatMap((p) => pathEdges(p, tol)));
  const creaseEdges = creaseAll.filter((e) => !e.bulge);
  for (const e of creaseAll.filter((e) => e.bulge)) {
    const mid = flatten(e)[Math.floor(flatten(e).length / 2)]!;
    changes.push({ kind: "left-out", at: roundPoint(mid), by: 0, note: "a curved crease, which folds on no straight line" });
  }

  // how many cut edges end at each spot
  const degree = new Map<number, number>();
  for (const e of cuts) for (const p of [e.a, e.b]) degree.set(spot(p), (degree.get(spot(p)) ?? 0) + 1);
  const free = (p: Point) => (degree.get(spot(p)) ?? 0) === 1;

  // folds, with a cut-crease's cut dashes (free at both ends, on a crease's line) taken into them
  const dashes = cuts.flatMap((e, i) => (!e.bulge && free(e.a) && free(e.b) && len(sub(e.b, e.a)) <= o.cutCrease ? [i] : []));
  const dashSet = new Set(dashes);
  const runs = joinRuns(
    [...creaseEdges.map((e, i) => ({ a: e.a, b: e.b, crease: true, i: -1 - i })), ...dashes.map((i) => ({ a: cuts[i]!.a, b: cuts[i]!.b, crease: false, i }))],
    dash,
    o,
    changes,
    cuts.flatMap((e, i) => (dashSet.has(i) ? [] : [e.a, e.b])),
  );
  const taken = new Set(runs.flatMap((r) => r.members.filter((m) => m >= 0)));
  const cutLines = cuts.filter((_, i) => !taken.has(i));
  const creases = runs.map((r): DieCrease => ({ a: roundPoint(r.a), b: roundPoint(r.b), kind: r.kind }));

  // nicks: a free end joined to the nearest cut ahead of it within reach
  degree.clear();
  for (const e of cutLines) for (const p of [e.a, e.b]) degree.set(spot(p), (degree.get(spot(p)) ?? 0) + 1);
  const bridges: Edge[] = [];
  // an end lying on another cut, not at its end (a flap's curve ending on the fold's cut line), is joined already: the
  // faces split the other cut there. Bridged on to the next cut, it cut a sliver off the corner.
  const flatLines = cutLines.map(flatten);
  const touches = (p: Point, i: number) => flatLines.some((o, j) => j !== i && len(sub(nearestOn(o, p), p)) <= join);
  const unjoined = (p: Point, i: number) => free(p) && !touches(p, i);
  // each free end with the way its cut was going there
  const ends = cutLines.flatMap((e, i) => {
    const flatE = flatten(e);
    return (
      [
        [e.a, flatE[1]!],
        [e.b, flatE[flatE.length - 2]!],
      ] as [Point, Point][]
    ).flatMap(([p, before]) => {
      if (!unjoined(p, i)) return [];
      const way = sub(p, before);
      const l = len(way) || 1;
      return [{ p, way: [way[0] / l, way[1] / l] as Point, edge: i }];
    });
  });
  // a corner both its lines stop short of (a tuck lid's top corners): both carried on to where they meet, where a nick
  // from each would have cut a sliver off the corner. Not when another cut lies ahead of either end nearer than where
  // they meet: a rounded corner both straight cuts stop short of, whose arc the nicks join them to (carried on to the
  // sharp corner beyond it, they made a piece of their own out of the arc's outside).
  const closed = new Set<Point>();
  const nicked = new Set<string>();
  const cone = Math.cos((o.nickAngle * Math.PI) / 180);
  const nearestAhead = (p: Point, way: Point, own: number) =>
    Math.min(
      Infinity,
      ...flatLines.flatMap((pts, j) => {
        if (j === own) return [];
        const q = nearestOn(pts, p);
        const d = len(sub(q, p));
        return d > join && dot(sub(q, p), way) / d > cone ? [d] : [];
      }),
    );
  for (const [k, e] of ends.entries()) {
    if (closed.has(e.p)) continue;
    for (const o of ends.slice(k + 1)) {
      if (closed.has(o.p) || o.edge === e.edge) continue;
      const den = cross(e.way, o.way);
      if (Math.abs(den) < 0.2) continue; // nearly parallel: no corner between them
      const t = cross(sub(o.p, e.p), o.way) / den;
      const s = cross(sub(o.p, e.p), e.way) / den;
      if (t <= 0 || s <= 0 || t > nick || s > nick) continue;
      if (nearestAhead(e.p, e.way, e.edge) < t - join || nearestAhead(o.p, o.way, o.edge) < s - join) continue;
      const corner: Point = [e.p[0] + e.way[0] * t, e.p[1] + e.way[1] * t];
      bridges.push({ a: e.p, b: corner, bulge: 0 }, { a: o.p, b: corner, bulge: 0 });
      closed.add(e.p).add(o.p);
      changes.push({ kind: "nick", at: roundPoint(corner), by: round(Math.max(t, s)), note: `a corner both its cuts stop short of (by ${t.toFixed(2)} and ${s.toFixed(2)} mm) closed where they meet` });
      break;
    }
  }
  cutLines.forEach((e, i) => {
    const flatE = flatten(e);
    for (const [p, before] of [
      [e.a, flatE[1]!],
      [e.b, flatE[flatE.length - 2]!],
    ] as [Point, Point][]) {
      if (!unjoined(p, i) || closed.has(p)) continue;
      // the way the cut was going where it stops: a nick carries on that way; a cut beside it is another passing
      // (joining one beside it closed a relief cut onto the panel's edge)
      const way = sub(p, before);
      const wl = len(way) || 1;
      let best: Point | undefined;
      let bestD = nick;
      flatLines.forEach((pts, j) => {
        if (j === i) return;
        const q = nearestOn(pts, p);
        const d = len(sub(q, p));
        const ahead = d > 0 && dot(sub(q, p), way) / (d * wl) > Math.cos((o.nickAngle * Math.PI) / 180);
        if (ahead && d > join && d < bestD) {
          bestD = d;
          best = q;
        }
      });
      // the gap closed once: from the other side too, it would be the same nick again
      const pair = best && [spot(p), spot(best)].sort((x, y) => x - y).join("|");
      if (best && !nicked.has(pair!)) {
        nicked.add(pair!);
        bridges.push({ a: p, b: best, bulge: 0 });
        changes.push({ kind: "nick", at: roundPoint(p), by: round(bestD), note: `a cut stopping ${bestD.toFixed(2)} mm short of another joined to it` });
      }
    }
  });
  const edges = [...cutLines, ...bridges];

  // the faces, each corner traced back to the edge it lies on, so an arc comes back as one edge with its bulge
  const flat = edges.map(flatten);
  const on = cornersOn(flat, spot);
  const faces = facesOf(
    flat.flatMap((pts) => pts.slice(1).map((p, k): [Point, Point] => [pts[k]!, p])),
    join,
  );
  const loops = faces.map((ring) => asLoop(ring, flat, edges, on, spot));

  // nesting: the smallest larger face that holds each
  const order = faces.map((r, i) => ({ i, area: Math.abs(area2(r)) / 2 })).sort((x, y) => y.area - x.area);
  const parent = new Map<number, number>();
  for (const { i, area: own } of order) {
    let best = -1;
    for (const { i: j, area } of order) {
      if (j === i || area <= own) continue;
      if (faces[i]!.every((p) => inside(p, faces[j]!) || onRing(p, faces[j]!, join))) best = j;
    }
    if (best >= 0) parent.set(i, best);
  }
  const depth = (i: number): number => (parent.has(i) ? 1 + depth(parent.get(i)!) : 0);
  const pieces: DiePiece[] = [];
  const pieceOf = new Map<number, number>();
  faces.forEach((r, i) => {
    if (depth(i) % 2) return;
    pieceOf.set(i, pieces.length);
    pieces.push({ ...loops[i]!, area: Math.abs(area2(r)) / 2, holes: [], slits: [], creases: [] });
  });
  faces.forEach((_, i) => {
    if (depth(i) % 2 === 0) return;
    const piece = pieceOf.get(parent.get(i)!);
    if (piece == null) return;
    // a cut-out under `tiny` is a speck (lettering, a sliver between two lines), not a window
    const area = Math.abs(area2(faces[i]!)) / 2;
    if (area < o.tiny) {
      changes.push({ kind: "left-out", at: loops[i]!.outline[0]!, by: round(area), note: `a cut-out of ${area.toFixed(2)} mm², too small to be one` });
      return;
    }
    pieces[piece]!.holes.push(loops[i]!);
    pieces[piece]!.area -= area;
  });

  // the piece a point lies on (not in one of its cut-outs)
  const homeOf = (p: Point) =>
    [...pieceOf.entries()].filter(([f]) => inside(p, faces[f]!) && !faces.some((h, k) => parent.get(k) === f && inside(p, h))).map(([, i]) => i)[0];
  // each fold on the pieces it crosses: split where it crosses a piece's outline or a cut-out's, each length on the
  // piece its middle lies on (a fold drawn straight through a window folds on both sides of it); what runs past the
  // board is trimmed, and a fold on no piece at all is stray
  const rings = faces.filter((_, i) => pieceOf.has(i) || pieceOf.has(parent.get(i)!));
  const strayCreases: DieCrease[] = [];
  for (const c of creases) {
    const ts = [0, 1];
    for (const r of rings)
      r.forEach((p, k) => {
        const hit = segmentCrossing(c.a, c.b, p, r[(k + 1) % r.length]!, join);
        if (hit) ts.push(hit[0]);
      });
    ts.sort((u, v) => u - v);
    const length = len(sub(c.b, c.a));
    const parts: { home: number; a: Point; b: Point }[] = [];
    for (let k = 0; k + 1 < ts.length; k++) {
      if ((ts[k + 1]! - ts[k]!) * length <= join) continue;
      const home = homeOf(lerp(c.a, c.b, (ts[k]! + ts[k + 1]!) / 2));
      if (home == null) continue;
      const [a, b] = [lerp(c.a, c.b, ts[k]!), lerp(c.a, c.b, ts[k + 1]!)];
      const last = parts[parts.length - 1];
      if (last && last.home === home && len(sub(last.b, a)) <= join) last.b = b;
      else parts.push({ home, a, b });
    }
    if (!parts.length) strayCreases.push(c);
    // a fold wholly on one piece keeps its ends as drawn (rounded onto the corners it lands on)
    else if (parts.length === 1 && len(sub(parts[0]!.a, c.a)) <= join && len(sub(parts[0]!.b, c.b)) <= join) pieces[parts[0]!.home]!.creases.push(c);
    else for (const part of parts) pieces[part.home]!.creases.push({ a: roundPoint(part.a), b: roundPoint(part.b), kind: c.kind });
  }

  // the cuts' lengths on no face's edge: each cut split where the others cross or meet it, and each piece kept whose
  // middle lies on no face's edge. A whole cut can't be judged by one point: a lock tab's 2 mm relief cut crosses the
  // panel's edge at its middle, its outer half the outline and its inner half a slit the tab's fold lands on; its ends
  // alone miss a cut joined to a face by a nick or a tolerance (a band's end 0.07 mm short of the curve it meets).
  const faceBox = faces.map((r) => [Math.min(...r.map((p) => p[0])), Math.max(...r.map((p) => p[0])), Math.min(...r.map((p) => p[1])), Math.max(...r.map((p) => p[1]))] as const);
  const onFace = (p: Point) =>
    faces.some((r, f) => {
      const [x0, x1, y0, y1] = faceBox[f]!;
      return p[0] >= x0 - join && p[0] <= x1 + join && p[1] >= y0 - join && p[1] <= y1 + join && onRing(p, r, 2 * join);
    });
  // split by the nicks too: a nick ending partway along a cut parts it there
  const loose = offFaces(cutLines, flatLines, [...flatLines, ...bridges.map(flatten)], onFace, join);
  const byPiece = new Map<number, Edge[]>();
  const strayCuts: Edge[] = [];
  for (const e of loose) {
    const flatE = flatten(e);
    // its middle, or a point a little along it when the middle lies on an edge (a relief cut crossing the cut line)
    const home = [0.5, 0.75, 0.25, 0.9].map((t) => homeOf(flatE[Math.min(flatE.length - 1, Math.round(t * (flatE.length - 1)))]!)).find((h) => h != null) ?? homeOf(lerp(e.a, e.b, 0.75));
    if (home == null) strayCuts.push(e);
    else (byPiece.get(home) ?? byPiece.set(home, []).get(home)!).push(e);
  }
  for (const [home, list] of byPiece) pieces[home]!.slits = chained(list, spot);
  pieces.sort((a, b) => b.area - a.area);
  // no board piece is under a square millimetre: such a face is lettering or a sliver between two lines
  const kept = pieces.filter((p) => {
    if (p.area >= o.tiny) return true;
    changes.push({ kind: "left-out", at: p.outline[0]!, by: round(p.area), note: `a face of ${p.area.toFixed(2)} mm², too small to be a piece` });
    return false;
  });
  return { pieces: kept, stray: { cuts: chained(strayCuts, spot), creases: strayCreases }, changes };
}

/**
 * The lengths of the cuts that lie on no face's edge (`onFace`), as edges: each cut split where one of `others` crosses
 * it or ends on it (within `join`, the corners' join), each length kept whose middle is off every face. An arc's lengths keep their curve.
 */
function offFaces(edges: Edge[], flat: Point[][], others: Point[][], onFace: (p: Point) => boolean, join: number): Edge[] {
  const bounds = (pts: Point[]) => [Math.min(...pts.map((p) => p[0])), Math.max(...pts.map((p) => p[0])), Math.min(...pts.map((p) => p[1])), Math.max(...pts.map((p) => p[1]))] as const;
  const otherBox = others.map(bounds);
  const box = flat.map((pts) => [Math.min(...pts.map((p) => p[0])), Math.max(...pts.map((p) => p[0])), Math.min(...pts.map((p) => p[1])), Math.max(...pts.map((p) => p[1]))] as const);
  const out: Edge[] = [];
  edges.forEach((e, i) => {
    const pts = flat[i]!;
    const steps = pts.length - 1;
    // where along it (0 to 1, by its flattened steps) the others cross or meet it
    const cuts = new Set<number>([0, 1]);
    const [x0, x1, y0, y1] = box[i]!;
    others.forEach((other, j) => {
      if (other === pts) return;
      const [u0, u1, v0, v1] = otherBox[j]!;
      if (u0 > x1 + join || u1 < x0 - join || v0 > y1 + join || v1 < y0 - join) return;
      for (let s = 0; s < steps; s++) {
        const [a, b] = [pts[s]!, pts[s + 1]!];
        const d = sub(b, a);
        const l2 = dot(d, d);
        if (!l2) continue;
        for (let k = 0; k + 1 < other.length; k++) {
          const hit = segmentCrossing(a, b, other[k]!, other[k + 1]!, join);
          if (hit) cuts.add((s + hit[0]) / steps);
        }
        // the other's ends lying on it (a T-junction)
        for (const p of [other[0]!, other[other.length - 1]!]) {
          const t = Math.max(0, Math.min(1, dot(sub(p, a), d) / l2));
          if (len(sub(p, lerp(a, b, t))) <= join) cuts.add((s + t) / steps);
        }
      }
    });
    const ts = [...cuts].sort((u, v) => u - v);
    const at = (t: number): Point => {
      const x = t * steps;
      const s = Math.min(steps - 1, Math.floor(x));
      return lerp(pts[s]!, pts[s + 1]!, x - s);
    };
    // the sweep of an arc's lengths: each its share of the whole
    const arc = e.bulge ? arcOf(e.a, e.b, e.bulge) : undefined;
    // runs of lengths off every face, each one edge: a cut stays whole unless part of it lies on a face's edge
    const piece = (t0: number, t1: number) => {
      const [p, q] = [t0 === 0 ? e.a : at(t0), t1 === 1 ? e.b : at(t1)];
      if (len(sub(q, p)) > join) out.push({ a: p, b: q, bulge: arc ? Math.sign(e.bulge) * Math.tan((Math.abs(arc.sweep) * (t1 - t0)) / 4) : 0, rank: e.rank });
    };
    let start: number | undefined;
    for (let k = 0; k + 1 < ts.length; k++) {
      const [t0, t1] = [ts[k]!, ts[k + 1]!];
      const off = !onFace(at((t0 + t1) / 2));
      if (off && start == null) start = t0;
      if (!off && start != null) {
        piece(start, t0);
        start = undefined;
      }
    }
    if (start != null) piece(start, 1);
  });
  return out;
}


/**
 * A cut drawn twice, a little apart (once stroked and once outlined into a band, 0.05 to 0.15 mm off): one copy kept,
 * the better (drawn, then a band read as a line or arc, then one read only as a polyline), then the one joined to other
 * cuts at more of its ends, then the longer. A copy goes when the kept cuts cover it all along, in pieces or whole. Kept both, one closed the outline and the other
 * came back as a slit along it.
 */
function withoutDoubles(edges: Edge[], spot: Spot, double: number, changes: DieChange[]): Edge[] {
  const degree = new Map<number, number>();
  for (const e of edges) for (const p of [e.a, e.b]) degree.set(spot(p), (degree.get(spot(p)) ?? 0) + 1);
  const flat = edges.map(flatten);
  const length = flat.map((pts) => pts.slice(1).reduce((t, p, k) => t + len(sub(p, pts[k]!)), 0));
  const joined = edges.map((e) => Number((degree.get(spot(e.a)) ?? 0) > 1) + Number((degree.get(spot(e.b)) ?? 0) > 1));
  const box = flat.map((pts) => [Math.min(...pts.map((p) => p[0])), Math.max(...pts.map((p) => p[0])), Math.min(...pts.map((p) => p[1])), Math.max(...pts.map((p) => p[1]))] as const);
  const order = edges.map((_, i) => i).sort((i, j) => (edges[j]!.rank ?? 2) - (edges[i]!.rank ?? 2) || joined[j]! - joined[i]! || length[j]! - length[i]!);
  const kept: number[] = [];
  const ends = edges.map((e) => [spot(e.a), spot(e.b)] as const);
  for (const i of order) {
    // too short to tell from its neighbours: a curve drawn as tenth-of-a-millimetre segments, a 0.2 mm chamfer
    if (length[i]! <= 2 * double) {
      kept.push(i);
      continue;
    }
    const [x0, x1, y0, y1] = box[i]!;
    // the kept cuts near it (its twin may be drawn in several pieces along it), but not the one it carries on from: a
    // neighbour sharing one of its ends runs on from it, not alongside (two sharing both ends are one cut drawn twice)
    const [ia, ib] = ends[i]!;
    const near = kept.filter((k) => {
      const [u0, u1, v0, v1] = box[k]!;
      if (u0 > x1 + double || u1 < x0 - double || v0 > y1 + double || v1 < y0 - double) return false;
      const [ka, kb] = ends[k]!;
      const shared = Number(ka === ia || ka === ib) + Number(kb === ia || kb === ib);
      return shared !== 1;
    });
    const gap = (p: Point) => Math.min(Infinity, ...near.flatMap((k) => flat[k]!.slice(1).map((q, s) => toSegment(p, flat[k]![s]!, q))));
    // along the whole line, a point every half millimetre: its ends alone touch the cuts it joins
    const along = flat[i]!.slice(1).flatMap((q, s) => {
      const p = flat[i]![s]!;
      const n = Math.max(2, Math.ceil(len(sub(q, p)) / 0.5));
      return Array.from({ length: n + 1 }, (_, k) => lerp(p, q, k / n));
    });
    const by = near.length ? Math.max(...along.map(gap)) : Infinity;
    if (by > double) kept.push(i);
    else changes.push({ kind: "doubled", at: roundPoint(flat[i]![Math.floor(flat[i]!.length / 2)]!), by: round(by), note: `a cut drawn twice, up to ${by.toFixed(2)} mm apart: one kept` });
  }
  return kept.sort((a, b) => a - b).map((i) => edges[i]!);
}

/** Each spot's appearances along the flattened edges: which edge, at which of its points. */
function cornersOn(flat: Point[][], spot: Spot): Map<number, { e: number; k: number }[]> {
  const on = new Map<number, { e: number; k: number }[]>();
  flat.forEach((pts, e) =>
    pts.forEach((p, k) => {
      const key = spot(p);
      (on.get(key) ?? on.set(key, []).get(key)!).push({ e, k });
    }),
  );
  return on;
}

/**
 * Edges joined into lines where they run on end to end: a line goes on through a corner two of them share, and stops
 * where none or three or more meet (a junction keeps its branches as lines of their own).
 */
function chained(edges: Edge[], spot: Spot): DieLine[] {
  const at = new Map<number, number[]>();
  edges.forEach((e, i) => {
    for (const p of [e.a, e.b]) (at.get(spot(p)) ?? at.set(spot(p), []).get(spot(p))!).push(i);
  });
  const done = new Set<number>();
  const lines: DieLine[] = [];
  const onward = (p: Point, from: number) => {
    const here = at.get(spot(p)) ?? [];
    return here.length === 2 ? here.find((i) => i !== from && !done.has(i)) : undefined;
  };
  const walk = (start: number) => {
    done.add(start);
    const e = edges[start]!;
    const points: Point[] = [e.a, e.b];
    const bulges = [e.bulge];
    for (let i = onward(e.b, start); i != null; ) {
      done.add(i);
      const n = edges[i]!;
      const forward = spot(n.a) === spot(points[points.length - 1]!);
      points.push(forward ? n.b : n.a);
      bulges.push(forward ? n.bulge : -n.bulge);
      i = onward(points[points.length - 1]!, i);
    }
    for (let i = onward(e.a, start); i != null; ) {
      done.add(i);
      const n = edges[i]!;
      const forward = spot(n.b) === spot(points[0]!);
      points.unshift(forward ? n.a : n.b);
      bulges.unshift(forward ? n.bulge : -n.bulge);
      i = onward(points[0]!, i);
    }
    lines.push({ points: points.map(roundPoint), bulges: bulges.map((b) => Math.round(b * 1e6) / 1e6) });
  };
  // from the ends first, so a line is walked from one end; then whatever is left (a closed run of cuts)
  edges.forEach((e, i) => {
    if (!done.has(i) && [e.a, e.b].some((p) => (at.get(spot(p)) ?? []).length !== 2)) walk(i);
  });
  edges.forEach((_, i) => {
    if (!done.has(i)) walk(i);
  });
  return lines;
}

function onRing(p: Point, ring: Point[], tol: number): boolean {
  return ring.some((a, i) => toSegment(p, a, ring[(i + 1) % ring.length]!) <= tol);
}

/**
 * A face's ring as a cut line: where a run of its corners is a whole arc edge, end to end, one corner with that edge's
 * bulge (turned round when the ring runs the other way); everything else straight.
 */
function asLoop(ring: Point[], flat: Point[][], edges: Edge[], on: Map<number, { e: number; k: number }[]>, spot: Spot): DieLoop {
  const n = ring.length;
  // start on a corner that ends an edge, so no arc is cut in two by the ring's start
  const isEnd = (p: Point) => (on.get(spot(p)) ?? []).some(({ e, k }) => k === 0 || k === flat[e]!.length - 1);
  const start = Math.max(0, ring.findIndex(isEnd));
  const r = [...ring.slice(start), ...ring.slice(0, start)];
  const outline: Point[] = [];
  const bulges: number[] = [];
  let i = 0;
  while (i < n) {
    const p = r[i]!;
    let arc: { bulge: number; steps: number } | undefined;
    for (const { e, k } of on.get(spot(p)) ?? []) {
      const pts = flat[e]!;
      if (!edges[e]!.bulge || (k !== 0 && k !== pts.length - 1)) continue;
      const forward = k === 0;
      const steps = pts.length - 1;
      if (i + steps > n) continue;
      let whole = true;
      for (let s = 1; s <= steps && whole; s++) whole = spot(r[(i + s) % n]!) === spot(pts[forward ? s : steps - s]!);
      if (whole) {
        arc = { bulge: forward ? edges[e]!.bulge : -edges[e]!.bulge, steps };
        break;
      }
    }
    outline.push(roundPoint(p));
    bulges.push(arc ? Math.round(arc.bulge * 1e6) / 1e6 : 0);
    i += arc ? arc.steps : 1;
  }
  return { outline, bulges };
}

// ---------------------------------------------------------------------------------------------------------------------
// A drawing of the panels

/**
 * **A die drawn as its panels**: each panel a closed outline, a flap's curved side an open line closing on its panel's
 * edge (in a cutter guide's ink). Where two panels meet is a fold; the sides nothing else shares are the cut line. The
 * drawing is loose (panels 0.2 mm apart, curves stopping 0.1 mm short), so corners are lined up within `snap` first. A
 * panel drawn wholly inside another is a window cut out of it; one apart from the rest is a piece of its own. A side two
 * panels share is a fold unless `cutSides` says it is cut (only a person can say: a flap drawn touching its lid).
 */
export function readPanels(paths: DiePath[], { snap = 0.3, cutSides = [], ...options }: PanelOptions = {}): Die {
  const o = { ...DIE_DEFAULTS, ...options };
  const { tol } = o;
  const { join } = o;
  const changes: DieChange[] = [];
  const spot = welder(join);
  const lined = snapped(paths, snap, changes);
  const edges = unique(lined.flatMap((p) => pathEdges(p, tol)));
  const flat = edges.map(flatten);
  const on = cornersOn(flat, spot);
  const allFaces = facesOf(
    flat.flatMap((pts) => pts.slice(1).map((p, k): [Point, Point] => [pts[k]!, p])),
    join,
  );
  // each face's sides, by their two ends: a side two faces share is a fold, one only a face has is cut
  const side = (a: Point, b: Point) => [spot(a), spot(b)].sort((x, y) => x - y).join("|");
  // an opening the panels surround (a frame's window) is enclosed by their sides but drawn as no panel: a face whose
  // every side another face shares, and which lies in no outline drawn closed, is no panel (a flap closed by its curved
  // side has that side to itself, so it stays one)
  const drawn = lined.filter((p) => p.closed).map((p) => pathEdges(p, tol).flatMap((e, k) => (k ? flatten(e).slice(1) : flatten(e))));
  const sideCount = new Map<string, number>();
  for (const r of allFaces) r.forEach((p, k) => sideCount.set(side(p, r[(k + 1) % r.length]!), (sideCount.get(side(p, r[(k + 1) % r.length]!)) ?? 0) + 1));
  const faces = allFaces.filter((r) => {
    if (!r.every((p, k) => (sideCount.get(side(p, r[(k + 1) % r.length]!)) ?? 0) > 1)) return true;
    const point = pointInside(r, join);
    return !point || drawn.some((outline) => inside(point, outline));
  });
  const facesAt = new Map<string, number[]>();
  faces.forEach((r, i) => r.forEach((p, k) => {
    const key = side(p, r[(k + 1) % r.length]!);
    (facesAt.get(key) ?? facesAt.set(key, []).get(key)!).push(i);
  }));
  const isCut = (p: Point, q: Point) => cutSides.some(([s, t]) => toSegment(p, s, t) <= 0.5 && toSegment(q, s, t) <= 0.5);
  // the faces in connected groups (a group is a piece): two faces sharing a folded side are of one
  const group = faces.map((_, i) => i);
  const find = (i: number): number => (group[i] === i ? i : (group[i] = find(group[i]!)));
  faces.forEach((r, i) =>
    r.forEach((p, k) => {
      const q = r[(k + 1) % r.length]!;
      if (isCut(p, q)) return;
      for (const o of facesAt.get(side(p, q))!) if (o !== i) group[find(o)] = find(i);
    }),
  );
  const members = new Map<number, number[]>();
  faces.forEach((_, i) => (members.get(find(i)) ?? members.set(find(i), []).get(find(i))!).push(i));
  const pieces: DiePiece[] = [];
  for (const list of members.values()) {
    // the cut line: sides only one face of the piece has, chained into a ring; a cut side inside the piece is a slit
    const cut: [Point, Point][] = [];
    const folds: [Point, Point][] = [];
    const inner: Edge[] = [];
    for (const i of list) {
      const r = faces[i]!;
      r.forEach((p, k) => {
        const q = r[(k + 1) % r.length]!;
        const sharing = facesAt.get(side(p, q))!.filter((f) => find(f) === find(i));
        if (sharing.length === 1) cut.push([p, q]);
        else if (spot(p) < spot(q)) (isCut(p, q) ? inner.push({ a: p, b: q, bulge: 0 }) : folds.push([p, q])); // once per shared side
      });
    }
    // the outline is the largest ring; rings inside it are where the panels surround an open area (a frame's window)
    const [ring, ...inner2] = facesOf(cut, join).sort((a, b) => Math.abs(area2(b)) - Math.abs(area2(a)));
    if (!ring) continue;
    const openings = inner2.filter((r) => r.every((p) => inside(p, ring) || onRing(p, ring, join)));
    const runs = joinRuns(
      folds.map(([a, b], i) => ({ a, b, crease: true, i })),
      join,
      o,
      undefined,
    );
    pieces.push({
      ...asLoop(ring, flat, edges, on, spot),
      area: (Math.abs(area2(ring)) - openings.reduce((t, r) => t + Math.abs(area2(r)), 0)) / 2,
      holes: openings.map((r) => asLoop(r, flat, edges, on, spot)),
      slits: chained(inner, spot),
      creases: runs.map((r): DieCrease => ({ a: roundPoint(r.a), b: roundPoint(r.b), kind: "crease" })),
    });
  }
  pieces.sort((a, b) => b.area - a.area);
  // a piece drawn wholly inside another is a window cut out of it
  const kept: DiePiece[] = [];
  for (const p of [...pieces].reverse()) {
    const host = pieces.find((q) => q !== p && q.area > p.area && p.outline.every((v) => inside(v, q.outline)));
    if (host) {
      host.holes.push({ outline: p.outline, bulges: p.bulges });
      host.area -= p.area;
    }
    else kept.unshift(p);
  }
  return { pieces: kept, stray: { cuts: [], creases: [] }, changes };
}

/** A point a little inside a ring: in from the middle of its longest edge, on whichever side is inside. */
function pointInside(ring: Point[], step: number): Point | undefined {
  const sides = ring.map((p, k) => [p, ring[(k + 1) % ring.length]!] as [Point, Point]).sort(([a, b], [c, d]) => len(sub(d, c)) - len(sub(b, a)));
  for (const [a, b] of sides.slice(0, 6)) {
    const l = len(sub(b, a));
    if (l < 4 * step) continue;
    const mid = lerp(a, b, 0.5);
    const n: Point = [(-(b[1] - a[1]) / l) * 2 * step, ((b[0] - a[0]) / l) * 2 * step];
    for (const p of [[mid[0] + n[0], mid[1] + n[1]] as Point, [mid[0] - n[0], mid[1] - n[1]] as Point]) if (inside(p, ring)) return p;
  }
  return undefined;
}

/**
 * Every anchor's x and y lined up with the others within `snap` of it (each run of close values made their middle),
 * its handles moving with it.
 */
function snapped(paths: DiePath[], snap: number, changes: DieChange[]): DiePath[] {
  const axis = (k: 0 | 1) => {
    const values = [...new Set(paths.flatMap((p) => p.pts.map(([a]) => a[k])))].sort((x, y) => x - y);
    const to = new Map<number, number>();
    for (let i = 0; i < values.length; ) {
      let j = i;
      while (j + 1 < values.length && values[j + 1]! - values[j]! <= snap && values[j + 1]! - values[i]! <= snap * 2) j++;
      const run = values.slice(i, j + 1);
      const mid = run.reduce((s, v) => s + v, 0) / run.length;
      for (const v of run) to.set(v, mid);
      i = j + 1;
    }
    return to;
  };
  const [xs, ys] = [axis(0), axis(1)];
  let most = { by: 0, at: [0, 0] as Point };
  let moved = 0;
  const out = paths.map((p) => ({
    ...p,
    pts: p.pts.map(([a, i, o]) => {
      const d: Point = [xs.get(a[0])! - a[0], ys.get(a[1])! - a[1]];
      const by = len(d);
      if (by > 1e-6) moved++;
      if (by > most.by) most = { by, at: a };
      return [
        [a[0] + d[0], a[1] + d[1]],
        [i[0] + d[0], i[1] + d[1]],
        [o[0] + d[0], o[1] + d[1]],
      ] as [Point, Point, Point];
    }),
  }));
  if (moved) changes.push({ kind: "lined-up", at: roundPoint(most.at), by: round(most.by), note: `${moved} corners lined up with their neighbours, the furthest by ${most.by.toFixed(2)} mm` });
  return out;
}
