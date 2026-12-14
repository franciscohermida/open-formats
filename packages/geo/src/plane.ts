// Geometry in the plane, for anything 2D: vectors, segments and their crossings, polygons, arcs given by a bulge, and
// the faces a set of segments encloses (a planar map). One place for these, so a package or app finds them here before
// writing its own. Reached as `@open-formats/geo/plane`, not from the package's index, whose vector names are 3D
// (vec.ts).
//
// A bulge is DXF's: the tangent of a quarter of the arc's angle. y may run either way; "clockwise" below is as seen
// on a sheet whose y runs down (a page, a canvas).


export type V2 = [number, number];
/** The same as `V2`, by the name the PDF die reader uses. */
export type Point = V2;

const EPS = 1e-6;
export const sub = (p: Point, q: Point): Point => [p[0] - q[0], p[1] - q[1]];
export const cross = (p: Point, q: Point) => p[0] * q[1] - p[1] * q[0];
export const dot = (p: Point, q: Point) => p[0] * q[0] + p[1] * q[1];
export const len = (p: Point) => Math.hypot(p[0], p[1]);
export const lerp = (p: Point, q: Point, t: number): Point => [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
export const add = (p: Point, q: Point): Point => [p[0] + q[0], p[1] + q[1]];
export const scale = (p: Point, k: number): Point => [p[0] * k, p[1] * k];
export const dist = (p: Point, q: Point) => Math.hypot(p[0] - q[0], p[1] - q[1]);
/** The vector a quarter turn anticlockwise on a y-up plane (clockwise on a y-down sheet). */
export const perp = (p: Point): Point => [-p[1], p[0]];

/** Twice a ring's signed area: positive when it runs clockwise on a sheet whose y runs down. */
export function area2(ring: Point[]): number {
  let a = 0;
  for (let i = 0; i < ring.length; i++) a += cross(ring[i]!, ring[(i + 1) % ring.length]!);
  return a;
}

/** Whether a point is inside a ring (even-odd). */
export function inside(p: Point, ring: Point[]): boolean {
  let c = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [xi, yi] = ring[i]!;
    const [xj, yj] = ring[j]!;
    if (yi > p[1] !== yj > p[1] && p[0] < ((xj - xi) * (p[1] - yi)) / (yj - yi) + xi) c = !c;
  }
  return c;
}

/** The point of the segment a–b nearest `p`, and how far along it lies (0 at a, 1 at b). */
export function nearestOnSegment(p: Point, a: Point, b: Point): { point: Point; t: number } {
  const d = sub(b, a);
  const l2 = dot(d, d);
  const t = l2 ? Math.max(0, Math.min(1, dot(sub(p, a), d) / l2)) : 0;
  return { point: lerp(a, b, t), t };
}

/** Distance from a point to the segment a–b. */
export function toSegment(p: Point, a: Point, b: Point): number {
  return len(sub(p, nearestOnSegment(p, a, b).point));
}

/**
 * The circle an edge of this bulge runs on: its centre and radius, the angle at its start and how far round it goes
 * (signed, the way it turns) to its end. The bulge is the tangent of a quarter of the arc's turn, positive when the
 * arc bows towards (-dy, dx) from the chord as it runs from p to q: to its left on a plane whose y runs up, to its right
 * on a sheet whose y runs down. Undefined when straight.
 */
export function arcOf(p: Point, q: Point, bulge: number): { centre: Point; r: number; a0: number; sweep: number } | undefined {
  const dx = q[0] - p[0];
  const dy = q[1] - p[1];
  const c = Math.hypot(dx, dy);
  if (c < EPS || !bulge) return undefined;
  const nx = -dy / c;
  const ny = dx / c;
  const sagitta = (bulge * c) / 2;
  const r = (c * c) / 4 / (2 * Math.abs(sagitta)) + Math.abs(sagitta) / 2;
  const mid: Point = [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
  // the centre: from the bow's top back across the chord by the radius
  const apex: Point = [mid[0] + nx * sagitta, mid[1] + ny * sagitta];
  const sign = Math.sign(sagitta);
  const centre: Point = [apex[0] - nx * sign * r, apex[1] - ny * sign * r];
  const a0 = Math.atan2(p[1] - centre[1], p[0] - centre[0]);
  const a1 = Math.atan2(q[1] - centre[1], q[0] - centre[0]);
  const aApex = Math.atan2(apex[1] - centre[1], apex[0] - centre[0]);
  // the way round from p to q that passes the bow's top
  const norm = (a: number) => (((a % (2 * Math.PI)) + 3 * Math.PI) % (2 * Math.PI)) - Math.PI;
  let sweep = norm(a1 - a0);
  const towardApex = norm(aApex - a0);
  if (Math.sign(towardApex) !== Math.sign(sweep) || Math.abs(towardApex) > Math.abs(sweep)) sweep = sweep > 0 ? sweep - 2 * Math.PI : sweep + 2 * Math.PI;
  return { centre, r, a0, sweep };
}

/** The points strictly between two corners on the arc of this bulge, one every 5° at most (four at least). */
export function arcBetween(p: Point, q: Point, bulge: number): Point[] {
  const arc = arcOf(p, q, bulge);
  if (!arc) return [];
  const { centre, r, a0, sweep } = arc;
  const n = Math.max(4, Math.ceil(Math.abs(sweep) / (Math.PI / 36)));
  const pts: Point[] = [];
  for (let k = 1; k < n; k++) {
    const a = a0 + (sweep * k) / n;
    pts.push([centre[0] + Math.cos(a) * r, centre[1] + Math.sin(a) * r]);
  }
  return pts;
}

/**
 * Points made one where they lie within `tol` of one seen before: each gets the number of the first it lies near.
 * Rounding onto a grid instead parts two points a thousandth apart that straddle a grid line (a PDF's coordinates, in
 * points turned to millimetres, do: the display's body outline didn't close).
 */
export function welder(tol: number): (p: Point) => number {
  const cells = new Map<string, { p: Point; id: number }[]>();
  // a point asked again gets its first answer, even when a nearer one was seen since
  const known = new Map<string, number>();
  let next = 0;
  return (p) => {
    const exact = `${p[0]},${p[1]}`;
    const seen = known.get(exact);
    if (seen != null) return seen;
    const id = find(p);
    known.set(exact, id);
    return id;
  };
  function find(p: Point): number {
    const cx = Math.round(p[0] / tol);
    const cy = Math.round(p[1] / tol);
    let best: { p: Point; id: number } | undefined;
    let bestD = tol;
    for (let dx = -1; dx <= 1; dx++)
      for (let dy = -1; dy <= 1; dy++)
        for (const e of cells.get(`${cx + dx},${cy + dy}`) ?? []) {
          const d = len(sub(e.p, p));
          if (d <= bestD) {
            bestD = d;
            best = e;
          }
        }
    if (best) return best.id;
    const id = next++;
    const key = `${cx},${cy}`;
    (cells.get(key) ?? cells.set(key, []).get(key)!).push({ p, id });
    return id;
  }
}

/**
 * Where two segments cross or touch (within `tol`, ends included: at `tol` 0 a touch exactly at an end counts, as a
 * fold's line through an outline's corner meets the edges there): each one's parameter there, clamped to 0 to 1, or
 * undefined. Parallel segments give undefined, judged by the angle between them, not by their length (short segments
 * crossing are not parallel).
 */
export function segmentCrossing(a: Point, b: Point, c: Point, d: Point, tol: number): [number, number] | undefined {
  const r = sub(b, a);
  const q = sub(d, c);
  const den = cross(r, q);
  const lr = len(r);
  const lq = len(q);
  if (!lr || !lq || Math.abs(den) <= 1e-12 * lr * lq) return undefined;
  const t = cross(sub(c, a), q) / den;
  const u = cross(sub(c, a), r) / den;
  const et = tol / lr;
  const eu = tol / lq;
  return t >= -et && t <= 1 + et && u >= -eu && u <= 1 + eu ? [Math.max(0, Math.min(1, t)), Math.max(0, Math.min(1, u))] : undefined;
}

/**
 * **The faces a set of segments encloses** (a planar map, as CAD dieline tools find panels): every segment split where
 * another crosses it or ends on it, corners within `tol` made one, loose ends taken away, then each face traced by
 * turning as far as it can at each corner. Only the bounded faces, each a ring of corners, clockwise on the sheet. A
 * closed ring touching nothing (an island) is a face of its own here but no hole in the face around it: `faceMap` gives
 * the holes.
 */
export function facesOf(segments: [Point, Point][], tol: number): Point[][] {
  return planarMap(segments, tol).faces.map((f) => f.ring);
}

/** A face of a planar map with the islands inside it: its ring, clockwise on the sheet, and its holes' boundaries. */
export interface MapFace {
  ring: Point[];
  /** Each island's outer boundary, running the other way round (anticlockwise on the sheet). */
  holes: Point[][];
  /** Its area, its holes taken away. */
  area: number;
}

/**
 * The faces of a planar map with their holes (`facesOf`'s faces, each island assigned to the smallest face it lies
 * in: a window drawn as a closed ring inside a panel, a bevel ring around it). An island's own faces are faces too.
 */
export function faceMap(segments: [Point, Point][], tol: number): MapFace[] {
  const { faces, outsides } = planarMap(segments, tol);
  const out: MapFace[] = faces.map((f) => ({ ring: f.ring, holes: [], area: area2(f.ring) / 2 }));
  for (const boundary of outsides) {
    // the smallest face of another part of the map that holds it (one of its corners: parts that don't touch are
    // wholly inside or outside each other)
    let best = -1;
    faces.forEach((f, i) => {
      if (f.part === boundary.part || !inside(boundary.ring[0]!, f.ring)) return;
      if (best < 0 || out[i]!.area < out[best]!.area) best = i;
    });
    if (best < 0) continue;
    out[best]!.holes.push(boundary.ring);
  }
  for (const f of out) f.area -= f.holes.reduce((t, h) => t + Math.abs(area2(h)) / 2, 0);
  return out;
}

/** A set of segments as a graph: their ends and crossings the vertices, the lengths between them the edges. */
export interface PlaneGraph {
  /** Each vertex's point. */
  points: Point[];
  /** The same as x, y, z (z 0), as geo's graph operators read positions (`shortestPaths`, `growNetwork`). */
  pos: Float32Array;
  /** Each vertex's neighbours, as compressed rows (geo's `Graph`). */
  graph: { n: number; offsets: Uint32Array; adj: Uint32Array };
}

/**
 * **Lines as a graph to walk or grow along** (a lattice's curves, a street map, a die's cut lines): every segment split
 * where another crosses it or ends on it, corners within `tol` made one, as `facesOf` does, and nothing taken away
 * (loose ends stay: growth can run out along them). Curves go in as their points (`flattenBezier`, `arcBetween`), a
 * segment between each pair; feed `graph` and `pos` to `shortestPaths` or `growNetwork` (`@open-formats/geo/graph`).
 */
export function planarGraph(segments: [Point, Point][], tol: number): PlaneGraph {
  const { pts, adj } = splitWeld(segments, tol);
  const n = pts.length;
  const offsets = new Uint32Array(n + 1);
  for (let v = 0; v < n; v++) offsets[v + 1] = offsets[v]! + (adj.get(v)?.size ?? 0);
  const list = new Uint32Array(offsets[n]!);
  for (let v = 0; v < n; v++) {
    let k = offsets[v]!;
    for (const w of adj.get(v) ?? []) list[k++] = w;
  }
  const pos = new Float32Array(n * 3);
  pts.forEach((p, v) => {
    pos[v * 3] = p[0];
    pos[v * 3 + 1] = p[1];
  });
  return { points: pts, pos, graph: { n, offsets, adj: list } };
}

/**
 * A cubic Bézier as points, the first and last its ends, each span halved until its middle lies within `tol` of the
 * chord: as few points as the curve needs for that.
 */
export function flattenBezier(p0: Point, c0: Point, c1: Point, p3: Point, tol: number): Point[] {
  const out: Point[] = [p0];
  const go = (a: Point, b: Point, c: Point, d: Point, depth: number) => {
    const m: Point = [(a[0] + 3 * b[0] + 3 * c[0] + d[0]) / 8, (a[1] + 3 * b[1] + 3 * c[1] + d[1]) / 8];
    const flat = toSegment(b, a, d) <= tol && toSegment(c, a, d) <= tol;
    if (flat || depth > 16) {
      out.push(d);
      return;
    }
    const ab = lerp(a, b, 0.5);
    const bc = lerp(b, c, 0.5);
    const cd = lerp(c, d, 0.5);
    const abc = lerp(ab, bc, 0.5);
    const bcd = lerp(bc, cd, 0.5);
    go(a, ab, abc, m, depth + 1);
    go(m, bcd, cd, d, depth + 1);
  };
  go(p0, c0, c1, p3, 0);
  return out;
}

/**
 * The planar map's cycles: its bounded faces (clockwise on the sheet) and each connected part's outside boundary
 * (anticlockwise), each with the part it traces.
 *
 * Splitting: a segment is split wherever another's end lies within `tol` of it, whatever the angle between them, and
 * where two cross through each other. A line lying along another a hair off it (a crease 0.00007 rad off square, its
 * neighbour's end 0.00004 mm off it) shares the other's corners within `tol`, and the two become one edge; a test of
 * parallel by their cross product left them apart, and the faces beside them were lost.
 */
function splitWeld(segments: [Point, Point][], tol: number): { pts: Point[]; adj: Map<number, Set<number>> } {
  const at: number[][] = segments.map(() => [0, 1]);
  // each segment's extent, widened by tol: two whose extents don't meet can't cross or touch (most pairs)
  const box = segments.map(([a, b]) => [Math.min(a[0], b[0]) - tol, Math.max(a[0], b[0]) + tol, Math.min(a[1], b[1]) - tol, Math.max(a[1], b[1]) + tol] as const);
  /** Where `p` lies along a–b (0 to 1), when it is within `tol` of it and not at an end. */
  const onto = (p: Point, a: Point, b: Point) => {
    const { point, t } = nearestOnSegment(p, a, b);
    return t > 0 && t < 1 && len(sub(p, point)) <= tol ? t : undefined;
  };
  for (let i = 0; i < segments.length; i++) {
    const [a, b] = segments[i]!;
    const [x0, x1, y0, y1] = box[i]!;
    for (let j = i + 1; j < segments.length; j++) {
      const o = box[j]!;
      if (o[0] > x1 || o[1] < x0 || o[2] > y1 || o[3] < y0) continue;
      const [c, d] = segments[j]!;
      // each one's ends that lie on the other (a T, or lines along each other)
      const onI = [onto(c, a, b), onto(d, a, b)];
      const onJ = [onto(a, c, d), onto(b, c, d)];
      for (const t of onI) if (t != null) at[i]!.push(t);
      for (const u of onJ) if (u != null) at[j]!.push(u);
      // a crossing through both, unless one lies along the other (its ends both on it): their lines then meet at a
      // shallow angle somewhere that is no corner
      if ((onI[0] != null && onI[1] != null) || (onJ[0] != null && onJ[1] != null)) continue;
      const hit = segmentCrossing(a, b, c, d, 0);
      if (hit && hit[0] > 0 && hit[0] < 1 && hit[1] > 0 && hit[1] < 1) {
        at[i]!.push(hit[0]);
        at[j]!.push(hit[1]);
      }
    }
  }
  // corners, one per spot
  const pts: Point[] = [];
  const weld = welder(tol);
  const corner = (p: Point) => {
    const n = weld(p);
    if (n === pts.length) pts.push(p);
    return n;
  };
  const adj = new Map<number, Set<number>>();
  const link = (u: number, v: number) => {
    if (u === v) return;
    (adj.get(u) ?? adj.set(u, new Set()).get(u)!).add(v);
    (adj.get(v) ?? adj.set(v, new Set()).get(v)!).add(u);
  };
  segments.forEach(([a, b], i) => {
    const ts = [...new Set(at[i]!)].sort((x, y) => x - y);
    const ids = ts.map((t) => corner(lerp(a, b, t)));
    for (let k = 1; k < ids.length; k++) link(ids[k - 1]!, ids[k]!);
  });
  return { pts, adj };
}

/** The planar map's cycles (`splitWeld`, loose ends taken away, each face traced). */
function planarMap(segments: [Point, Point][], tol: number): { faces: { ring: Point[]; part: number }[]; outsides: { ring: Point[]; part: number }[] } {
  const { pts, adj } = splitWeld(segments, tol);
  // loose ends (a line that stops short of meeting another) enclose nothing
  for (let pruned = true; pruned; ) {
    pruned = false;
    for (const [v, ns] of adj) {
      if (ns.size > 1) continue;
      for (const n of ns) adj.get(n)?.delete(v);
      adj.delete(v);
      pruned = true;
    }
  }
  // each corner's neighbours in order of direction
  const around = new Map<number, number[]>();
  for (const [v, ns] of adj) {
    const p = pts[v]!;
    around.set(v, [...ns].sort((x, y) => Math.atan2(pts[x]![1] - p[1], pts[x]![0] - p[0]) - Math.atan2(pts[y]![1] - p[1], pts[y]![0] - p[0])));
  }
  // the connected parts
  const part = new Map<number, number>();
  for (const start of adj.keys()) {
    if (part.has(start)) continue;
    const stack = [start];
    part.set(start, start);
    while (stack.length) for (const n of adj.get(stack.pop()!)!) if (!part.has(n)) part.set(n, start), stack.push(n);
  }
  const seen = new Set<string>();
  const faces: { ring: Point[]; part: number }[] = [];
  const outsides: { ring: Point[]; part: number }[] = [];
  for (const [u, ns] of around) {
    for (const v0 of ns) {
      if (seen.has(`${u}>${v0}`)) continue;
      const ring: number[] = [];
      let a = u;
      let b = v0;
      for (let guard = 0; guard < 1_000_000 && !seen.has(`${a}>${b}`); guard++) {
        seen.add(`${a}>${b}`);
        ring.push(a);
        // at b, the next edge after the one back to a, turning the same way every time
        const list = around.get(b)!;
        const back = list.indexOf(a);
        const c = list[(back - 1 + list.length) % list.length]!;
        a = b;
        b = c;
      }
      const poly = ring.map((n) => pts[n]!);
      // bounded faces turn one way (clockwise on the sheet); a part's outside boundary the other
      const area = area2(poly);
      if (poly.length >= 3 && area > tol * tol) faces.push({ ring: poly, part: part.get(u)! });
      else if (poly.length >= 3 && area < -tol * tol) outsides.push({ ring: poly, part: part.get(u)! });
    }
  }
  return { faces, outsides };
}
