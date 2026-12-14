//! Shapes: Bézier splines, as 3ds Max keeps them, stepped into polylines and turned into meshes
//! (a renderable spline's tube). Each is checked against 3ds Max through the `.max` reader's oracle
//! fixtures (splines-2027).

use crate::Mesh;

pub mod builders;
pub mod edit;
pub mod fill;
pub mod from_edges;
#[cfg(feature = "json")]
pub mod json;
pub mod loft;
pub mod sweep;

/// How a knot's handles behave. Only what the stored handles mean matters here: every kind keeps
/// its in and out handles as absolute points, already worked out for smooth knots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnotKind {
    Smooth,
    Corner,
    Bezier,
    BezierCorner,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knot {
    pub kind: KnotKind,
    /// The segment from this knot to the next is straight, whatever the handles say.
    pub line: bool,
    pub point: [f32; 3],
    /// The handle the segment arriving here leaves from, as a point.
    pub in_handle: [f32; 3],
    /// The handle the segment leaving here starts toward, as a point.
    pub out_handle: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spline {
    pub closed: bool,
    pub knots: Vec<Knot>,
}

/// How a spline is cut into straight pieces: `steps` points inside each curved segment; with
/// `optimize`, none inside a straight one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interpolation {
    pub steps: usize,
    pub optimize: bool,
}

/// A shape: its splines, how they are stepped and how they render.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub splines: Vec<Spline>,
    pub interpolation: Interpolation,
    /// When the shape renders as a mesh.
    pub render: Option<Render>,
}

/// A renderable spline's settings: its thickness, sides and angle (radians).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Render {
    pub thickness: f32,
    pub sides: usize,
    pub angle: f32,
}

impl Spline {
    /// The spline as points along it: each knot, and `steps` points evenly spaced in t inside each
    /// curved segment (splines-2027: a line of one straight and two curved segments at 6 steps
    /// gives 16 points, as Max's renderable mesh has 16 rings). A closed spline does not repeat its
    /// first point.
    pub fn points(&self, interpolation: Interpolation) -> Vec<[f32; 3]> {
        let n = self.knots.len();
        let mut out = Vec::new();
        if n == 0 {
            return out;
        }
        let segments = if self.closed { n } else { n - 1 };
        for s in 0..segments {
            let (a, b) = (&self.knots[s], &self.knots[(s + 1) % n]);
            out.push(a.point);
            let straight = a.line || (interpolation.optimize && is_straight(a, b));
            if !straight {
                for k in 1..=interpolation.steps {
                    let t = k as f32 / (interpolation.steps + 1) as f32;
                    out.push(bezier(a.point, a.out_handle, b.in_handle, b.point, t));
                }
            }
        }
        if !self.closed {
            out.push(self.knots[n - 1].point);
        }
        out
    }
}

/// A segment whose handles lie on the line between its ends draws straight.
fn is_straight(a: &Knot, b: &Knot) -> bool {
    let d = sub(b.point, a.point);
    let length = dot(d, d).sqrt();
    if length == 0.0 {
        return true;
    }
    let off_line = |p: [f32; 3]| {
        let v = sub(p, a.point);
        let c = cross(v, d);
        dot(c, c).sqrt() / length
    };
    off_line(a.out_handle) < 1e-5 * length.max(1.0) && off_line(b.in_handle) < 1e-5 * length.max(1.0)
}

pub(crate) fn bezier(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], p3: [f32; 3], t: f32) -> [f32; 3] {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [0, 1, 2].map(|k| a * p0[k] + b * p1[k] + c * p2[k] + d * p3[k])
}

/// A renderable spline's mesh: a ring of `sides` vertices around each point of each spline,
/// joined by quads, with the open ends capped. The first ring is a circle of radius
/// `thickness / 2` square to the first segment, its first vertex toward `direction × Z` (−Y for a
/// spline running along +X) turned by `angle` (radians) about the segment. Each later ring is the
/// previous one carried along its segment until it meets the plane halfway between that segment's
/// direction and the next one's (a mitre), so rings at bends are stretched; the last ring meets the
/// plane square to the last segment. Evidence: splines-2027's Renderable, ring by ring: exact to
/// the first bend, then within 0.02 of Max for a thickness of 2 (Max's rings turn slightly more
/// about the spline than a ring carried along it; fresh frames from Z, or rings square to the curve's
/// own tangent, come out further).
pub fn tube(splines: &[Spline], interpolation: Interpolation, thickness: f32, sides: usize, angle: f32) -> Mesh {
    let mut positions = Vec::new();
    let mut polygons: Vec<Vec<u32>> = Vec::new();
    // Which polygons are end caps.
    let mut caps: Vec<usize> = Vec::new();
    let sides = sides.max(3);
    let radius = thickness / 2.0;
    for spline in splines {
        let mut points = spline.points(interpolation);
        points.dedup_by(|a, b| dot(sub(*a, *b), sub(*a, *b)) < 1e-12);
        if points.len() < 2 {
            continue;
        }
        let closed = spline.closed;
        let count = points.len();
        // Segment directions; a closed spline's last segment runs back to its first point.
        let segments = if closed { count } else { count - 1 };
        let dirs: Vec<[f32; 3]> = (0..segments).map(|i| normalize(sub(points[(i + 1) % count], points[i]))).collect();
        let d0 = dirs[0];
        let mut normal = cross(d0, [0.0, 0.0, 1.0]);
        if dot(normal, normal) < 1e-10 {
            normal = cross(d0, [0.0, 1.0, 0.0]);
        }
        let normal = normalize(normal);
        let binormal = cross(d0, normal);
        let mut ring: Vec<[f32; 3]> = (0..sides)
            .map(|s| {
                let a = angle + std::f32::consts::TAU * s as f32 / sides as f32;
                let (sin, cos) = a.sin_cos();
                [0, 1, 2].map(|k| points[0][k] + radius * (normal[k] * cos + binormal[k] * sin))
            })
            .collect();
        // A closed spline's first ring sits in the mitre between its last and first segments.
        let carry = |ring: &[[f32; 3]], dir: [f32; 3], at: [f32; 3], plane: [f32; 3]| -> Vec<[f32; 3]> {
            let along = dot(dir, plane);
            ring.iter()
                .map(|&v| {
                    let t = if along.abs() > 1e-8 { dot(sub(at, v), plane) / along } else { 0.0 };
                    [0, 1, 2].map(|k| v[k] + dir[k] * t)
                })
                .collect()
        };
        if closed {
            let mitre = normalize([0, 1, 2].map(|k| dirs[segments - 1][k] + d0[k]));
            ring = carry(&ring, d0, points[0], mitre);
        }
        let base = positions.len() as u32;
        positions.extend(&ring);
        for i in 1..count {
            let incoming = dirs[i - 1];
            let plane = if i < segments { normalize([0, 1, 2].map(|k| incoming[k] + dirs[i][k])) } else { incoming };
            ring = carry(&ring, incoming, points[i], plane);
            positions.extend(&ring);
        }
        let at = |i: usize, s: usize| base + (i % count * sides + s % sides) as u32;
        let rings = if closed { count } else { count - 1 };
        for i in 0..rings {
            for s in 0..sides {
                // Facing out of the tube, as Max's do (a Line along +X, thickness 1, 16 sides: volume +7.654 in Max 2027;
                // these faced in, and the ends out, a chair frame rendering inside out in a path tracer, 2026-12-09).
                polygons.push(vec![at(i, s), at(i, s + 1), at(i + 1, s + 1), at(i + 1, s)]);
            }
        }
        if !closed {
            caps.push(polygons.len());
            polygons.push((0..sides).rev().map(|s| at(0, s)).collect());
            caps.push(polygons.len());
            polygons.push((0..sides).map(|s| at(count - 1, s)).collect());
        }
    }
    // Smooth round the tube; an end cap is hard against it (told by place: a 4-sided tube's caps are quads too, and
    // smoothed in with the sides when told by their corners, a review found, 2026-12-10).
    let mut mesh = Mesh::new(positions, polygons);
    mesh.smoothing = (0..mesh.polygons.len()).map(|f| if caps.contains(&f) { 2 } else { 1 }).collect();
    mesh
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    a.map(|c| c * s)
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt();
    if l > 0.0 { scale(v, 1.0 / l) } else { v }
}

/// Which smoothly running piece of a spline each stepped edge belongs to, as one of three smoothing
/// bits: a knot where the spline turns sharply starts a new piece, and neighbours never share a bit.
/// One entry per edge of [`Spline::points`].
pub fn edge_groups(spline: &Spline, interpolation: Interpolation) -> Vec<u32> {
    edge_groups_of(&spline.points(interpolation), spline.closed)
}

/// Smoothing bits for pieces in a row, `piece` one entry per edge: neighbouring pieces never share a bit. A closed
/// spline's pieces close a ring; with `wraps` its last piece runs on into its first (its first knot is smooth), so
/// the ring is one piece shorter. The ring's last piece never takes the first's bit (five pieces wrapping gave the
/// fourth and the merged last both bit 1, smoothing across the corner between them). A ring
/// of one piece (a single corner, its first knot smooth) cannot be made hard at its corner by smoothing bits, so it is
/// not wrapped: its first knot becomes a seam instead.
fn ring_bits(piece: &[u32], pieces: u32, closed: bool, wraps: bool) -> Vec<u32> {
    let wraps = wraps && pieces > 2;
    let ring = if wraps { pieces - 1 } else { pieces };
    piece
        .iter()
        .map(|&p| {
            let p = if wraps && p == pieces - 1 { 0 } else { p };
            // The ring's last piece meets its first: when the cycle would give it the first's bit, it takes another
            // that neither neighbour has (its other neighbour, ring − 2, has bit 1 << ((ring − 2) % 3) = 4).
            if closed && ring > 1 && p == ring - 1 && (ring - 1).is_multiple_of(3) {
                return 1 << 1;
            }
            1 << (p % 3)
        })
        .collect()
}

/// Smoothing bits by the spline's knots, one entry per edge of [`Spline::points`]: a corner or Bezier corner knot
/// starts a new piece, a smooth or Bezier knot carries the piece on whatever angle its sides meet at (a Lathe's,
/// shape-maps-2027's MapLatheBase: a line into a curve at 45° through a Bezier knot shades as one). Neighbouring
/// pieces never share a bit, as in [`edge_groups`].
pub fn knot_groups(spline: &Spline, interpolation: Interpolation) -> Vec<u32> {
    let n = spline.knots.len();
    let segments = if spline.closed { n } else { n.saturating_sub(1) };
    let sharp = |k: &Knot| matches!(k.kind, KnotKind::Corner | KnotKind::BezierCorner);
    let mut piece = Vec::new();
    let mut current = 0u32;
    for s in 0..segments {
        let (a, b) = (&spline.knots[s], &spline.knots[(s + 1) % n]);
        if s > 0 && sharp(a) {
            current += 1;
        }
        let straight = a.line || (interpolation.optimize && is_straight(a, b));
        let edges = if straight { 1 } else { interpolation.steps + 1 };
        piece.extend(std::iter::repeat_n(current, edges));
    }
    // A closed spline whose first knot is smooth runs its last piece on into its first.
    let wraps = spline.closed && !sharp(&spline.knots[0]);
    ring_bits(&piece, current + 1, spline.closed, wraps)
}

/// [`edge_groups`] for points already stepped (and perhaps turned round), one entry per edge between them.
#[allow(clippy::needless_range_loop)]
pub fn edge_groups_of(points: &[[f32; 3]], closed: bool) -> Vec<u32> {
    let edges = if closed { points.len() } else { points.len().saturating_sub(1) };
    let mut piece = vec![0u32; edges];
    if edges == 0 {
        return piece;
    }
    let direction = |k: usize| normalize(sub(points[(k + 1) % points.len()], points[k]));
    let mut current = 0;
    for k in 1..edges {
        if dot(direction(k - 1), direction(k)) < 0.9 {
            current += 1;
        }
        piece[k] = current;
    }
    let wraps = closed && dot(direction(edges - 1), direction(0)) >= 0.9;
    ring_bits(&piece, current + 1, closed, wraps)
}

/// Extrude: each spline's points copied `segments + 1` times up the Z axis to `amount`, joined
/// into quads, and closed splines capped at the start (facing down) and the end (facing up): one
/// polygon each, or triangles when another closed spline sits inside as a hole (even-odd, so a
/// spline inside a hole is an outline again). Each outline runs anticlockwise and each hole
/// clockwise, a spline going the other way reversed first, so the sides face out of the solid.
/// Material ids, as Max generates them: end cap 0, start cap 1, sides 2 (shapes-2027's ExtrudedClockwise
/// and spline-ops-2027's Beveled, whose caps differ in size, show which). Evidence: splines-2027's
/// Extruded (a 20 by 10 Rectangle, 15 up in 2 segments: Max's 12 vertices and its ids by area);
/// shapes-2027's ExtrudedClockwise (the reversal), ExtrudedDonut and ExtrudedNested (the holes).
pub fn extrude(splines: &[Spline], interpolation: Interpolation, amount: f32, segments: usize, cap_start: bool, cap_end: bool) -> Mesh {
    extrude_mapped(splines, interpolation, amount, segments, cap_start, cap_end, ShapeMapping::None)
}

/// How Extrude and Lathe lay map channel 1: Max's Generate Mapping Coords, and its Real-World Map Size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeMapping {
    /// No map channel.
    #[default]
    None,
    /// 0 to 1 along each spline and up the extrusion (or round the turn); caps 0 to 1 across the shape's box.
    Unit,
    /// The same in the shape's own units: lengths along, heights up, a cap's distances from its box's corner.
    RealWorld,
}

/// [`extrude`] with Max's Generate Mapping Coords (shape-maps-2027, corner by corner). On the sides U runs along each
/// spline by the length of its stepped points, 0 at the first point of the spline as it is extruded (a spline turned
/// round to face out starts from what was its last point) to 1 at its end, each spline of a shape on its own; a closed
/// spline comes back to its first point at 1, so that point has two map vertices. V runs from 0 at the lowest ring to
/// 1 at the highest, whichever way the amount goes. Both caps are mapped flat, looking down Z ([`cap_mapping`]). With
/// Real-World Map Size U is the length along the spline, V the height above the lowest ring (below 0 for a downward
/// amount: MapArcDownReal's top ring reads −5), and a cap's the distances from its box's corner.
///
/// A negative amount is the same mesh built upward from below (MapRectDown, MapArcDown): its faces look the same way
/// as a positive amount's, and the lowest ring is the start's (its cap faces down with material id 1).
pub fn extrude_mapped(
    splines: &[Spline],
    interpolation: Interpolation,
    amount: f32,
    segments: usize,
    cap_start: bool,
    cap_end: bool,
    mapping: ShapeMapping,
) -> Mesh {
    let segments = segments.max(1);
    let levels: Vec<(f32, f32)> = vec![(amount.abs() / segments as f32, 0.0); segments];
    swept_up(splines, interpolation, 0.0, &levels, (cap_start, cap_end), mapping, amount.min(0.0))
}

/// A cap's mapping, for Extrude and Lathe alike: flat across the box of the closed splines, x as U and y as V, 0 to 1
/// (in the shape's units from the box's corner with Real-World Map Size). The box is the closed splines' alone, all
/// of them together: shape-maps-2027's MapMixed has an open line beside its square, which the caps' mapping leaves
/// out, and MapPair's two outlines share one box.
fn cap_mapping<'a>(closed: impl Iterator<Item = &'a [f32; 3]>, real: bool) -> impl Fn([f32; 3]) -> [f32; 2] {
    let (mut low, mut high) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in closed {
        for k in 0..2 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    move |p| {
        [0, 1].map(|k| {
            if real {
                p[k] - low[k]
            } else if high[k] > low[k] {
                (p[k] - low[k]) / (high[k] - low[k])
            } else {
                0.0
            }
        })
    }
}

/// How far along a run of points each one is, the first at 0; with `closed`, one more for the way back to the first.
fn lengths_along(points: &[[f32; 3]], closed: bool) -> Vec<f32> {
    let mut along = Vec::with_capacity(points.len() + 1);
    let mut sum = 0.0f32;
    along.push(0.0);
    for k in 1..points.len() + usize::from(closed) {
        let (a, b) = (points[k - 1], points[k % points.len()]);
        sum += ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
        along.push(sum);
    }
    along
}

/// Bevel: the splines' outlines stepped through levels, each `(height, outline)` a rise and a push
/// out from the level before, starting `start` out from the spline, with the ends capped. Each
/// level is one ring of the stepped points pushed along their mitred side normals. Evidence:
/// spline-ops-2027's Beveled and BeveledCircle, by vertices, faces and volume.
pub fn bevel(splines: &[Spline], interpolation: Interpolation, start: f32, levels: &[(f32, f32)], cap_start: bool, cap_end: bool) -> Mesh {
    let mut mesh = swept_up(splines, interpolation, start, levels, (cap_start, cap_end), ShapeMapping::None, 0.0);
    // Levels ending below where they start build the solid downward, and it faces in as built: turned round, as Max's
    // faces out (a Rectangle 20 × 10 under Bevel with Level 1 Height −5: volume +1000 in Max 2027, −1000 here before: a
    // review, 2026-12-10).
    if levels.iter().map(|l| l.0).sum::<f32>() < 0.0 {
        for p in mesh.polygons.iter_mut() {
            p.reverse();
        }
        if let Some(uvs) = mesh.uvs.as_mut() {
            uvs.faces.iter_mut().for_each(|f| f.reverse());
        }
    }
    mesh
}

/// What Extrude and Bevel share: rings of each spline up the Z axis from `floor`, sides joining them, caps at the
/// ends with holes where closed splines nest.
fn swept_up(
    splines: &[Spline],
    interpolation: Interpolation,
    start: f32,
    levels: &[(f32, f32)],
    (cap_start, cap_end): (bool, bool),
    mapping: ShapeMapping,
    floor: f32,
) -> Mesh {
    let stepped: Vec<(Vec<[f32; 3]>, bool)> = splines.iter().map(|s| (s.points(interpolation), s.closed)).filter(|(p, _)| p.len() >= 2).collect();
    let closed: Vec<usize> = (0..stepped.len()).filter(|&i| stepped[i].1).collect();
    let loops: Vec<Vec<[f32; 3]>> = closed.iter().map(|&i| stepped[i].0.clone()).collect();
    let depth = fill::depths(&loops);
    let rings = levels.len() + 1;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut polygons: Vec<Vec<u32>> = Vec::new();
    let mut materials: Vec<u16> = Vec::new();
    let mut smoothing: Vec<u32> = Vec::new();
    let mut starts = Vec::with_capacity(stepped.len());
    let mut counts = Vec::with_capacity(stepped.len());
    // Map channel 1, when asked for: a face of map vertices beside every polygon, in step.
    let mapped = mapping != ShapeMapping::None;
    let real = mapping == ShapeMapping::RealWorld;
    let mut coords: Vec<[f32; 2]> = Vec::new();
    let mut map_faces: Vec<Vec<u32>> = Vec::new();
    // Each ring's height, and V from it: 0 at the lowest ring to 1 at the highest (a negative amount goes down).
    let heights: Vec<f32> = std::iter::once(0.0)
        .chain(levels.iter().scan(0.0f32, |h, l| {
            *h += l.0;
            Some(*h)
        }))
        .collect();
    let lowest = heights.iter().copied().fold(f32::INFINITY, f32::min);
    let rise = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max) - lowest;
    let v_of = |level: usize| {
        if real {
            (heights[level] - lowest) * if floor < 0.0 { -1.0 } else { 1.0 }
        } else if rise > 0.0 {
            (heights[level] - lowest) / rise
        } else {
            0.0
        }
    };
    for (i, (points, is_closed)) in stepped.iter().enumerate() {
        let mut points = points.clone();
        if *is_closed {
            let at = closed.iter().position(|&c| c == i).unwrap();
            let wants_anticlockwise = depth[at].is_multiple_of(2);
            if (fill::signed_area(&points) >= 0.0) != wants_anticlockwise {
                points.reverse();
            }
        }
        let count = points.len();
        // The way out of the area at each point: right of the direction of travel, mitred.
        let pushed = start != 0.0 || levels.iter().any(|l| l.1 != 0.0);
        let normals: Vec<[f32; 3]> = (0..count)
            .map(|k| {
                if !pushed {
                    return [0.0; 3];
                }
                let before = if k > 0 {
                    Some(points[k - 1])
                } else if *is_closed {
                    Some(points[count - 1])
                } else {
                    None
                };
                let after = if k + 1 < count {
                    Some(points[k + 1])
                } else if *is_closed {
                    Some(points[0])
                } else {
                    None
                };
                let side = |a: [f32; 3], b: [f32; 3]| {
                    let d = normalize(sub(b, a));
                    [d[1], -d[0], 0.0]
                };
                let (n1, n2) = match (before, after) {
                    (Some(p), Some(q)) => (side(p, points[k]), side(points[k], q)),
                    (Some(p), None) => (side(p, points[k]), side(p, points[k])),
                    (None, Some(q)) => (side(points[k], q), side(points[k], q)),
                    (None, None) => ([0.0; 3], [0.0; 3]),
                };
                let denominator = 1.0 + dot(n1, n2);
                if denominator < 1e-3 { n1 } else { scale([n1[0] + n2[0], n1[1] + n2[1], 0.0], 1.0 / denominator) }
            })
            .collect();
        let base = positions.len() as u32;
        starts.push(base);
        counts.push(count);
        let (mut height, mut out) = (0.0, start);
        for level in 0..rings {
            if level > 0 {
                height += levels[level - 1].0;
                out += levels[level - 1].1;
            }
            for k in 0..count {
                positions.push([points[k][0] + normals[k][0] * out, points[k][1] + normals[k][1] * out, points[k][2] + floor + height]);
            }
        }
        let at = |level: usize, k: usize| base + (level * count + k % count) as u32;
        let edges = if *is_closed { count } else { count - 1 };
        // Sides smooth along a piece of the spline; a Bevel's levels apart (an Extrude's segments together).
        // By angle, on the points as built (a spline turned round to face out is grouped turned round; reading the
        // groups of the spline as drawn back to front was a place off, and wrong for holes).
        let groups = edge_groups_of(&points, *is_closed);
        // A column of map vertices for each point, and one more where a closed spline comes back to its first.
        let columns = count + usize::from(*is_closed);
        let map_base = coords.len() as u32;
        if mapped {
            let along = lengths_along(&points, *is_closed);
            let whole = along[columns - 1];
            for level in 0..rings {
                for &a in &along {
                    coords.push([
                        if real {
                            a
                        } else if whole > 0.0 {
                            a / whole
                        } else {
                            0.0
                        },
                        v_of(level),
                    ]);
                }
            }
        }
        let map_at = |level: usize, column: usize| map_base + (level * columns + column) as u32;
        for level in 0..rings - 1 {
            for k in 0..edges {
                if mapped {
                    map_faces.push(vec![map_at(level, k), map_at(level, k + 1), map_at(level + 1, k + 1), map_at(level + 1, k)]);
                }
                polygons.push(vec![at(level, k), at(level, k + 1), at(level + 1, k + 1), at(level + 1, k)]);
                materials.push(2);
                let band = if pushed { (level % 3) as u32 * 3 } else { 0 };
                let group = groups.get(k).copied().unwrap_or(1);
                smoothing.push(group << band);
            }
        }
    }
    let ring = |l: usize, level: usize| -> Vec<u32> {
        let i = closed[l];
        (0..counts[i]).map(|k| starts[i] + (level * counts[i] + k) as u32).collect()
    };
    let at_level =
        |level: usize| -> Vec<Vec<[f32; 3]>> { (0..closed.len()).map(|l| ring(l, level).iter().map(|&v| positions[v as usize]).collect()).collect() };
    // A cap's map vertices: one for each of its points.
    let flat = cap_mapping(loops.iter().flatten(), real);
    for (on, level, id, flip) in [(cap_start, 0, 1u16, true), (cap_end, rings - 1, 0u16, false)] {
        if !on {
            continue;
        }
        // Where each of this cap's points has its map vertex, by the point's number.
        let mut cap_map = std::collections::HashMap::new();
        if mapped {
            for (l, &i) in closed.iter().enumerate() {
                for (k, v) in ring(l, level).into_iter().enumerate() {
                    cap_map.insert(v, coords.len() as u32);
                    // The first ring's point, which under Extrude is the spline's own (it pushes nothing out).
                    coords.push(flat(positions[(starts[i] + k as u32) as usize]));
                }
            }
        }
        let mut cap = |polygon: Vec<u32>| {
            if mapped {
                map_faces.push(polygon.iter().map(|v| cap_map[v]).collect());
            }
            polygons.push(polygon);
            materials.push(id);
            smoothing.push(1 << 9);
        };
        for region in fill::regions(&at_level(level)) {
            let outline = ring(region.outline, level);
            if region.holes.is_empty() {
                cap(if flip { outline.iter().rev().copied().collect() } else { outline });
            } else {
                let holes: Vec<Vec<u32>> = region.holes.iter().map(|&h| ring(h, level)).collect();
                for t in fill::triangulate(&positions, &outline, &holes) {
                    cap(if flip { vec![t[2], t[1], t[0]] } else { t.to_vec() });
                }
            }
        }
    }
    let mut mesh = Mesh::new(positions, polygons);
    mesh.materials = materials;
    mesh.smoothing = smoothing;
    if mapped {
        mesh.uvs = Some(crate::MapChannel { coords, faces: map_faces });
    }
    mesh
}

/// The shape as one flat surface, facing +Z: every closed spline capped, holes round what they
/// hold. What Max makes of a shape under a modifier that needs a mesh (Edit Poly, Turn to Poly).
pub fn surface(shape: &Shape) -> Mesh {
    let levels = [(0.0, 0.0)];
    let flat = swept_up(&shape.splines, shape.interpolation, 0.0, &levels, (false, true), ShapeMapping::None, 0.0);
    let keep = (0..flat.polygons.len()).filter(|&f| flat.materials[f] == 0);
    let polygons: Vec<Vec<u32>> = keep.map(|f| flat.polygons[f].clone()).collect();
    let mut used = vec![u32::MAX; flat.positions.len()];
    let mut positions = Vec::new();
    let polygons = polygons
        .into_iter()
        .map(|p| {
            p.into_iter()
                .map(|v| {
                    if used[v as usize] == u32::MAX {
                        used[v as usize] = positions.len() as u32;
                        positions.push(flat.positions[v as usize]);
                    }
                    used[v as usize]
                })
                .collect()
        })
        .collect();
    Mesh::new(positions, polygons)
}

/// Lathe: each spline's points turned about the axis through `origin` along `axis` (a unit
/// vector), through `degrees` in `segments` steps, positive by the right hand about the axis. A
/// full turn does not repeat its first ring. Evidence: splines-2027's Lathed (a three-point profile
/// 65 from the axis, 8 segments: Max's 24 vertices).
pub fn lathe(splines: &[Spline], interpolation: Interpolation, degrees: f32, segments: usize, origin: [f32; 3], axis: [f32; 3]) -> Mesh {
    lathe_with(splines, interpolation, degrees, segments, origin, axis, LatheOptions::default())
}

/// A Lathe's capping and mapping, beside its turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatheOptions {
    /// Cap Start and Cap End: the ends of a turn that stops short of all the way round closed over, where the
    /// splines are closed (holes where they nest, as Extrude's caps).
    pub cap_start: bool,
    pub cap_end: bool,
    pub mapping: ShapeMapping,
    /// Weld Core: points on the axis made one vertex each rather than one per ring, so the faces round the axis are
    /// triangles and a side lying along it leaves none (lathe-weld-2027, below). Off by default, as in Max.
    pub weld_core: bool,
}

/// Weld Core's reach (lathe-weld-2027, bisected in Max 2027): a point is on the axis when it lies nearer it than 1 %
/// of the farthest point's distance, and never 0.01 or more. Neither the profile's height nor the segments change it.
fn weld_reach(farthest: f32) -> f32 {
    0.01 * farthest.min(1.0)
}

/// [`lathe`] with Max's caps and its Generate Mapping Coords, and the rest of what shape-maps-2027 shows of Max's Lathe
/// (corner by corner, and by which way every mesh faces).
///
/// The turn is from 0 to 360 degrees: Max builds a negative one as no turn at all (MapLatheNegative: every ring where
/// the shape is), and so does this.
///
/// Closed splines are turned round as Extrude turns them, outlines anticlockwise in the shape's plane and holes
/// clockwise, a spline going the other way starting from what was its last point (MapLatheClockwise).
///
/// Facing: with the shape on the side of the axis from which the turn leaves toward −Z of the shape's plane (the
/// usual side: x above the axis for an axis along Y), an outline's sides face out of the solid and an open spline
/// drawn upward faces away from the axis. On the other side every side face is wound the other way (MapLatheFarSide,
/// still out of the solid; MapLatheFarOpen, toward the axis). Which side is asked of the middle of the whole shape.
///
/// Mapping: U runs along each spline by the length of its stepped points, 0 at its first point to 1 at its last (a
/// closed spline back at its first at 1), and V round the turn, 0 at the first ring to 1 at the last, which on a full
/// turn is the first ring again with map vertices of its own. With Real-World Map Size, as Max writes it, U is the
/// length along the spline and V is 0 everywhere (MapLatheReal): kept so a file reads as Max shows it, and not offered
/// as a setting.
///
/// Caps (MapLatheClosedPart, a rectangle turned 90°): each end of a part turn closed over its closed splines, the
/// start facing back against the turn with material id 1 and the end facing on with id 0, both in smoothing group 5,
/// each mapped flat ([`cap_mapping`]). The shape is taken to lie in its own XY plane, as a shape does.
///
/// Weld Core (lathe-weld-2027): a point within [`weld_reach`] of the axis keeps its first ring's vertex, where the shape
/// has it (not moved onto the axis), and the later rings leave it out; a side face loses the corners that repeat the one
/// before it, so one point on the axis makes it a triangle and two (a closed spline's side along the axis) none.
pub fn lathe_with(
    splines: &[Spline],
    interpolation: Interpolation,
    degrees: f32,
    segments: usize,
    origin: [f32; 3],
    axis: [f32; 3],
    options: LatheOptions,
) -> Mesh {
    let real = options.mapping == ShapeMapping::RealWorld;
    let mapping = options.mapping != ShapeMapping::None;
    let segments = segments.max(1);
    let degrees = degrees.clamp(0.0, 360.0);
    let full = (degrees - 360.0).abs() < 1e-3;
    let rings = if full { segments } else { segments + 1 };
    // Each spline's points, closed ones turned to run anticlockwise as outlines and clockwise as holes.
    let kept: Vec<&Spline> = splines.iter().filter(|s| s.points(interpolation).len() >= 2).collect();
    let mut stepped: Vec<(Vec<[f32; 3]>, bool)> = kept.iter().map(|s| (s.points(interpolation), s.closed)).collect();
    let closed: Vec<usize> = (0..stepped.len()).filter(|&i| stepped[i].1 && stepped[i].0.len() >= 3).collect();
    let depth = fill::depths(&closed.iter().map(|&i| stepped[i].0.clone()).collect::<Vec<_>>());
    let mut turned = vec![false; stepped.len()];
    for (at, &i) in closed.iter().enumerate() {
        let wants_anticlockwise = depth[at].is_multiple_of(2);
        if (fill::signed_area(&stepped[i].0) >= 0.0) != wants_anticlockwise {
            stepped[i].0.reverse();
            turned[i] = true;
        }
    }
    // Which way the turn leaves the first ring, by the middle of the shape: toward +Z of its plane, or −Z.
    let all = stepped.iter().flat_map(|(points, _)| points);
    let middle = scale(all.clone().fold([0.0f32; 3], |m, p| [m[0] + p[0], m[1] + p[1], m[2] + p[2]]), 1.0 / all.count().max(1) as f32);
    let leaves_up = cross(axis, sub(middle, origin))[2] > 0.0;
    // Each point's distance from the axis, for Weld Core.
    let off_axis = |p: [f32; 3]| {
        let v = sub(p, origin);
        let along = dot(axis, v);
        let r = [v[0] - axis[0] * along, v[1] - axis[1] * along, v[2] - axis[2] * along];
        dot(r, r).sqrt()
    };
    let reach = weld_reach(stepped.iter().flat_map(|(points, _)| points).map(|&p| off_axis(p)).fold(0.0, f32::max));
    let mut coords: Vec<[f32; 2]> = Vec::new();
    let mut map_faces: Vec<Vec<u32>> = Vec::new();
    let mut positions = Vec::new();
    let mut polygons: Vec<Vec<u32>> = Vec::new();
    let mut starts = Vec::with_capacity(stepped.len());
    // Each spline's vertex for each ring and point, ring by ring.
    let mut vertices: Vec<Vec<u32>> = Vec::with_capacity(stepped.len());
    let mut smoothing: Vec<u32> = Vec::new();
    for (spline, (points, is_closed)) in stepped.iter().enumerate() {
        let count = points.len();
        let base = positions.len() as u32;
        starts.push(base);
        let welded: Vec<bool> = points.iter().map(|&p| options.weld_core && off_axis(p) < reach).collect();
        // Each ring's vertex for each point: a welded point's is its first ring's.
        let mut vertex = Vec::with_capacity(rings * count);
        for r in 0..rings {
            let angle = (degrees * r as f32 / segments as f32).to_radians();
            let (sin, cos) = angle.sin_cos();
            for (i, p) in points.iter().enumerate() {
                if r > 0 && welded[i] {
                    vertex.push(vertex[i]);
                    continue;
                }
                // Rodrigues: v cos + (k × v) sin + k (k · v)(1 − cos), about the axis through origin.
                let v = sub(*p, origin);
                let kv = cross(axis, v);
                let along = dot(axis, v) * (1.0 - cos);
                vertex.push(positions.len() as u32);
                positions.push([0, 1, 2].map(|j| origin[j] + v[j] * cos + kv[j] * sin + axis[j] * along));
            }
        }
        let at = |r: usize, i: usize| vertex[(r % rings) * count + i % count];
        let edges = if *is_closed { count } else { count - 1 };
        // A row of map vertices for every ring and one more for the turn's end, a column for every point and one
        // more where a closed spline comes back to its first.
        let columns = count + usize::from(*is_closed);
        let map_base = coords.len() as u32;
        if mapping {
            let along = lengths_along(points, *is_closed);
            let whole = along[columns - 1];
            for r in 0..=segments {
                for &a in &along {
                    coords.push(if real { [a, 0.0] } else { [if whole > 0.0 { a / whole } else { 0.0 }, r as f32 / segments as f32] });
                }
            }
        }
        let map_at = |r: usize, column: usize| map_base + (r * columns + column) as u32;
        // A side face and its map face, wound the other way on the far side of the axis.
        let wind = |face: [u32; 4]| if leaves_up { vec![face[0], face[3], face[2], face[1]] } else { face.to_vec() };
        // Smooth round the turn, and along the profile up to a corner knot: Max starts a group at each knot and shares
        // one across a smooth or Bezier knot, so the faces that shade together are the same (shape-maps-2027's lathes;
        // which bit each takes is Max's own). A spline turned round has its edges the other way: edge k was edge
        // n − 2 − k of the spline as drawn.
        let drawn = knot_groups(kept[spline], interpolation);
        let groups: Vec<u32> = if turned[spline] { (0..edges).map(|k| drawn[(2 * edges - 2 - k) % edges]).collect() } else { drawn };
        for r in 0..segments {
            for i in 0..edges {
                let face = wind([at(r, i), at(r + 1, i), at(r + 1, i + 1), at(r, i + 1)]);
                // Weld Core: a corner repeating the one before it goes, with its map corner.
                let keep: Vec<bool> = (0..4).map(|k| face[k] != face[(k + 3) % 4]).collect();
                if keep.iter().filter(|&&k| k).count() < 3 {
                    continue;
                }
                let kept = |corners: Vec<u32>| corners.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(c, _)| c).collect::<Vec<u32>>();
                if mapping {
                    map_faces.push(kept(wind([map_at(r, i), map_at(r + 1, i), map_at(r + 1, i + 1), map_at(r, i + 1)])));
                }
                polygons.push(kept(face));
                smoothing.push(groups.get(i).copied().unwrap_or(1));
            }
        }
        vertices.push(vertex);
    }
    // The sides take material id 2, as Extrude's do (splines-2027's Lathed).
    let mut materials = vec![2u16; polygons.len()];
    if !full && (options.cap_start || options.cap_end) && !closed.is_empty() {
        let loops: Vec<Vec<[f32; 3]>> = closed.iter().map(|&i| stepped[i].0.clone()).collect();
        // A loop's vertices at the first ring, which are the shape's own points: the plane's triangulation is the cap's.
        let ring = |l: usize| -> Vec<u32> { (0..loops[l].len() as u32).map(|k| starts[closed[l]] + k).collect() };
        // Every cap polygon at the first ring, facing +Z of the shape's plane.
        let mut faces: Vec<Vec<u32>> = Vec::new();
        for region in fill::regions(&loops) {
            if region.holes.is_empty() {
                faces.push(ring(region.outline));
            } else {
                let holes: Vec<Vec<u32>> = region.holes.iter().map(|&h| ring(h)).collect();
                faces.extend(fill::triangulate(&positions, &ring(region.outline), &holes).into_iter().map(|t| t.to_vec()));
            }
        }
        // A first-ring vertex at another ring (the same vertex where Weld Core welded it).
        let at_ring = |v: u32, r: usize| {
            let l = (0..loops.len()).find(|&l| v >= starts[closed[l]] && v < starts[closed[l]] + loops[l].len() as u32).expect("a cap's vertex is a loop's");
            vertices[closed[l]][r * loops[l].len() + (v - starts[closed[l]]) as usize]
        };
        let flat = cap_mapping(loops.iter().flatten(), real);
        // The start cap faces back against the turn, the end cap on with it.
        for (on, r, id, faces_up) in [(options.cap_start, 0, 1u16, !leaves_up), (options.cap_end, rings - 1, 0u16, leaves_up)] {
            if !on {
                continue;
            }
            // A map vertex for each of the cap's points, by its first-ring number.
            let mut cap_map = std::collections::HashMap::new();
            if mapping {
                for (l, points) in loops.iter().enumerate() {
                    for (v, p) in ring(l).into_iter().zip(points) {
                        cap_map.insert(v, coords.len() as u32);
                        coords.push(flat(*p));
                    }
                }
            }
            for face in &faces {
                let face: Vec<u32> = if faces_up { face.clone() } else { face.iter().rev().copied().collect() };
                if mapping {
                    map_faces.push(face.iter().map(|v| cap_map[v]).collect());
                }
                polygons.push(face.iter().map(|&v| at_ring(v, r)).collect());
                materials.push(id);
                smoothing.push(1 << 4);
            }
        }
    }
    let mut mesh = Mesh::new(positions, polygons);
    mesh.materials = materials;
    mesh.smoothing = smoothing;
    if mapping {
        mesh.uvs = Some(crate::MapChannel { coords, faces: map_faces });
    }
    mesh
}

/// Max's handle length for a quarter circle of radius 1 (splines-2027's Circle: 4.13839626 for a
/// radius of 7.5).
pub(crate) const QUARTER: f32 = 0.551_786_2;

/// Max's handle length for an arc of `angle` radians and radius 1: the one whose curve is as long as
/// the arc, measured over 200 straight pieces (0.5517864 for a quarter circle against [`QUARTER`];
/// shapes-2027's arcs of 56.67, 72 and 115 degrees agree to 1e-5).
pub(crate) fn arc_handle(angle: f32) -> f32 {
    let a = f64::from(angle);
    let (s, c) = a.sin_cos();
    let length = |l: f64| {
        let p = [[1.0, 0.0], [1.0, l], [c + l * s, s - l * c], [c, s]];
        let mut last = p[0];
        let mut sum = 0.0;
        for i in 1..=200 {
            let t = f64::from(i) / 200.0;
            let u = 1.0 - t;
            let q = [0, 1].map(|k| u * u * u * p[0][k] + 3.0 * u * u * t * p[1][k] + 3.0 * u * t * t * p[2][k] + t * t * t * p[3][k]);
            sum += (q[0] - last[0]).hypot(q[1] - last[1]);
            last = q;
        }
        sum
    };
    let (mut low, mut high) = (0.0, 2.0);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if length(middle) < a {
            low = middle;
        } else {
            high = middle;
        }
    }
    low as f32
}

/// A Circle shape: four Bézier knots from +X round anticlockwise, as Max builds it.
pub fn circle(radius: f32) -> Spline {
    let h = radius * QUARTER;
    let knot = |p: [f32; 2], t: [f32; 2]| Knot {
        kind: KnotKind::Bezier,
        line: false,
        point: [p[0], p[1], 0.0],
        in_handle: [p[0] - t[0] * h, p[1] - t[1] * h, 0.0],
        out_handle: [p[0] + t[0] * h, p[1] + t[1] * h, 0.0],
    };
    Spline {
        closed: true,
        knots: vec![knot([radius, 0.0], [0.0, 1.0]), knot([0.0, radius], [-1.0, 0.0]), knot([-radius, 0.0], [0.0, -1.0]), knot([0.0, -radius], [1.0, 0.0])],
    }
}

/// A Rectangle shape, `width` along X and `length` along Y, centred: four corners from (+X, +Y)
/// round anticlockwise; with a corner radius, eight Bézier-corner knots, two per corner, from
/// (+X, +Y − r) round anticlockwise (splines-2027's Rect and Extruded).
pub fn rectangle(width: f32, length: f32, corner: f32) -> Spline {
    let (w, l) = (width / 2.0, length / 2.0);
    let r = corner.clamp(0.0, w.min(l));
    let straight =
        |p: [f32; 2]| Knot { kind: KnotKind::Corner, line: true, point: [p[0], p[1], 0.0], in_handle: [p[0], p[1], 0.0], out_handle: [p[0], p[1], 0.0] };
    if r <= 0.0 {
        let mut plain = Spline { closed: true, knots: vec![straight([w, l]), straight([-w, l]), straight([-w, -l]), straight([w, -l])] };
        plain.update_handles();
        return plain;
    }
    let h = r * QUARTER;
    // Each knot with the direction the outline runs through it.
    let knot = |p: [f32; 2], along: [f32; 2]| Knot {
        kind: KnotKind::BezierCorner,
        line: false,
        point: [p[0], p[1], 0.0],
        in_handle: [p[0] - along[0] * h, p[1] - along[1] * h, 0.0],
        out_handle: [p[0] + along[0] * h, p[1] + along[1] * h, 0.0],
    };
    Spline {
        closed: true,
        knots: vec![
            knot([w, l - r], [0.0, 1.0]),
            knot([w - r, l], [-1.0, 0.0]),
            knot([-w + r, l], [-1.0, 0.0]),
            knot([-w, l - r], [0.0, -1.0]),
            knot([-w, -l + r], [0.0, -1.0]),
            knot([-w + r, -l], [1.0, 0.0]),
            knot([w - r, -l], [1.0, 0.0]),
            knot([w, -l + r], [0.0, 1.0]),
        ],
    }
}

#[cfg(test)]
mod smoothing_tests {
    use super::*;

    fn corner(p: [f32; 2], kind: KnotKind) -> Knot {
        let point = [p[0], p[1], 0.0];
        Knot { kind, line: true, point, in_handle: point, out_handle: point }
    }

    /// Every pair of neighbouring edges across a sharp knot shares no bit, and across a smooth knot shares one.
    fn holds(spline: &Spline) -> Result<(), String> {
        let groups = knot_groups(spline, Interpolation { steps: 0, optimize: true });
        let n = spline.knots.len();
        // With straight segments and no steps, edge k runs from knot k to knot k + 1.
        for k in 0..n {
            let (before, after) = (groups[(k + n - 1) % n], groups[k]);
            let sharp = matches!(spline.knots[k].kind, KnotKind::Corner | KnotKind::BezierCorner);
            let shared = before & after != 0;
            // A ring of one piece (one corner, its first knot smooth) makes its first knot the seam instead.
            if sharp == shared {
                return Err(format!("knot {k}: groups {groups:?}"));
            }
        }
        Ok(())
    }

    /// A closed spline whose first knot is smooth and the rest corners, five pieces
    /// wrapping, gave the fourth and the merged last piece the same bit across a corner. Every count of corners from
    /// two to ten, with the first knot smooth and with it a corner.
    #[test]
    fn neighbouring_pieces_never_share_a_bit_across_a_corner() {
        for corners in 2..=10 {
            for first_smooth in [true, false] {
                let n = corners + usize::from(first_smooth);
                let knots: Vec<Knot> = (0..n)
                    .map(|k| {
                        let a = k as f32 / n as f32 * std::f32::consts::TAU;
                        corner([a.cos() * 10.0, a.sin() * 10.0], if k == 0 && first_smooth { KnotKind::Smooth } else { KnotKind::Corner })
                    })
                    .collect();
                let spline = Spline { closed: true, knots };
                holds(&spline).unwrap_or_else(|e| panic!("{corners} corners, first knot smooth {first_smooth}: {e}"));
            }
        }
    }
}

/// Lathe's Weld Core against Max 2027 (lathe-weld-2027: a four-point profile, two of its points on the axis, turned
/// 360° in 8 segments, read back with polyop): its vertex count, polygon count, and the polygons round the axis.
#[cfg(test)]
mod lathe_weld_tests {
    use super::*;

    fn profile(points: &[[f32; 2]], closed: bool) -> Spline {
        let knots = points
            .iter()
            .map(|p| {
                let point = [p[0], p[1], 0.0];
                Knot { kind: KnotKind::Corner, line: true, point, in_handle: point, out_handle: point }
            })
            .collect();
        Spline { closed, knots }
    }

    fn turned(spline: Spline, weld_core: bool) -> Mesh {
        let options = LatheOptions { weld_core, ..LatheOptions::default() };
        lathe_with(&[spline], Interpolation { steps: 0, optimize: true }, 360.0, 8, [0.0; 3], [0.0, 1.0, 0.0], options)
    }

    const PAWN: [[f32; 2]; 4] = [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 30.0]];

    #[test]
    fn weld_core_off_keeps_a_vertex_per_ring() {
        let m = turned(profile(&PAWN, false), false);
        assert_eq!((m.positions.len(), m.polygons.len()), (32, 24));
    }

    #[test]
    fn weld_core_makes_maxs_triangles_round_the_axis() {
        let m = turned(profile(&PAWN, false), true);
        assert_eq!((m.positions.len(), m.polygons.len()), (18, 24));
        // Max's first two rings' polygons, 0-based (polyop's f 1 to 6).
        let max: [&[u32]; 6] = [&[0, 4, 1], &[1, 4, 5, 2], &[2, 5, 3], &[0, 6, 4], &[4, 6, 7, 5], &[5, 7, 3]];
        for (k, want) in max.iter().enumerate() {
            assert_eq!(m.polygons[k], want.to_vec(), "polygon {k}");
        }
        assert_eq!(m.polygons.iter().filter(|p| p.len() == 3).count(), 16);
    }

    #[test]
    fn a_side_along_the_axis_leaves_no_faces() {
        let m = turned(profile(&PAWN, true), true);
        assert_eq!((m.positions.len(), m.polygons.len()), (18, 24));
    }

    #[test]
    fn weld_core_reaches_one_percent_and_never_a_hundredth() {
        // Bisected in Max: a profile reaching 0.1 welds up to 0.001, one reaching 10 up to 0.01.
        for (scale, near, far) in [(0.01f32, 0.0009, 0.0011), (1.0, 0.0099, 0.0101), (100.0, 0.0099, 0.0101)] {
            let at = |d: f32| {
                let points: Vec<[f32; 2]> = PAWN.iter().enumerate().map(|(i, p)| if i == 0 { [d, 0.0] } else { [p[0] * scale, p[1] * scale] }).collect();
                turned(profile(&points, false), true).positions.len()
            };
            assert_eq!((at(near), at(far)), (18, 25), "scale {scale}");
        }
    }
}
