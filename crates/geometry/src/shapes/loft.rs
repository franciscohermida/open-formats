//! Loft: shapes placed at levels along a path, skinned, as 3ds Max 2027 builds its Loft compound object. Checked against
//! 19 Lofts made by hand in Max: 15 have Max's vertex and triangle counts and every vertex within 0.036 of
//! Max's on a path 120 long (the largest a ring's roll at a Bezier knot, below), with Max's material ids, cap groups and
//! map. What is still not Max's is marked `unchecked:` where it is made.
//!
//! - The path is the first spline of the shape the Loft sits on. It is cut into main divisions at its knots and, with
//!   Adaptive Path Steps, at each shape's level and each deformation point; Path Steps puts that many points inside
//!   each division, evenly in the curve's parameter (straight segments left bare with Optimize Path).
//! - A level (and the share of the path every ring blends shapes and deformations by) is measured as Max measures it:
//!   each segment's length on the path drawn at its own steps, and within a segment linearly in t.
//! - Each shape lies in its own XY plane, its pivot on the path, its X along Z × the path (to the path's left) and its
//!   Y up, so a shape drawn anticlockwise faces on along the path. Shape Steps puts that many points inside every
//!   segment of it (unless Optimize Shapes, on straight ones).
//! - Between two shapes the skin runs straight (Linear Interpolation) or eased, 3τ² − 2τ³, leaving and reaching each
//!   shape flat; before the first shape's level and past the last, that shape holds.
//! - Each ring faces along the curve's own tangent where the path runs smooth; at a corner knot along the bisector,
//!   widened across the turn (Constant Cross-Section). Contour off keeps the first ring's facing; Banking carries the
//!   shape by the least rotation from ring to ring (unchecked: Max rolls a ring at a Bezier knot slightly toward the
//!   climb after it, 0.9° on loft-2027's path, 0.03 at the default steps and 0.19 with one); off, each keeps its Y up.
//! - Deformations, each a curve over the path (0 to 1): Scale (percent, in X and Y, Y as X when it has no curve of its
//!   own), Twist (degrees about the path), Teeter (degrees about the shape's X and Y, Y as X: Make Symmetrical, Max's
//!   default), Bevel (an outline taken in by the amount).
//! - Not Max's yet: unequal shapes (Max grows each ring's point count from one shape's to the other's, 24, 27, 31 …,
//!   stitched with triangles; here both are refined to the larger count and paired), Grid caps (built as Morph), the
//!   sides' smoothing bits (Max's are per shape segment and per path stretch; here one group), a Helix as the path (Max
//!   lofts it with 4 divisions a turn, as the Helix object draws itself; a Helix built as a spline here has 40 knots a
//!   turn, so 10 times the rings).

use super::fill;
use super::{KnotKind, Shape, Spline, bezier, cross, dot, is_straight, normalize, sub};
use crate::{MapChannel, Mesh};

/// A point of a deformation curve: where along the path (0 to 1) and its value, with Bezier handles as offsets from it
/// (along, value) when it has them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    pub at: f32,
    pub value: f32,
    pub in_handle: Option<[f32; 2]>,
    pub out_handle: Option<[f32; 2]>,
}

/// A deformation curve: points in order along the path.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curve {
    pub points: Vec<CurvePoint>,
}

impl Curve {
    /// A curve of corner points.
    pub fn corners(points: &[(f32, f32)]) -> Curve {
        Curve { points: points.iter().map(|&(at, value)| CurvePoint { at, value, in_handle: None, out_handle: None }).collect() }
    }

    /// Its value at `t` along the path: the first point's before it, the last's past it, straight between corners and
    /// on the Bezier between handles.
    pub fn value(&self, t: f32) -> f32 {
        let points = &self.points;
        let (Some(first), Some(last)) = (points.first(), points.last()) else { return 0.0 };
        if t <= first.at {
            return first.value;
        }
        if t >= last.at {
            return last.value;
        }
        let k = points.windows(2).position(|w| t >= w[0].at && t <= w[1].at).unwrap_or(0);
        let (a, b) = (points[k], points[k + 1]);
        let span = (b.at - a.at).max(1e-9);
        if a.out_handle.is_none() && b.in_handle.is_none() {
            return a.value + (b.value - a.value) * (t - a.at) / span;
        }
        // The Bezier through the handles, its along-coordinate solved for `t` by halving.
        let p0 = [a.at, a.value];
        let p1 = a.out_handle.map_or(p0, |h| [a.at + h[0], a.value + h[1]]);
        let p3 = [b.at, b.value];
        let p2 = b.in_handle.map_or(p3, |h| [b.at + h[0], b.value + h[1]]);
        let at = |u: f32, k: usize| {
            let v = 1.0 - u;
            v * v * v * p0[k] + 3.0 * v * v * u * p1[k] + 3.0 * v * u * u * p2[k] + u * u * u * p3[k]
        };
        let (mut low, mut high) = (0.0f32, 1.0f32);
        for _ in 0..40 {
            let mid = 0.5 * (low + high);
            if at(mid, 0) < t {
                low = mid;
            } else {
                high = mid;
            }
        }
        at(0.5 * (low + high), 1)
    }

    /// Where its points are along the path.
    fn levels(&self) -> impl Iterator<Item = f32> + '_ {
        self.points.iter().map(|p| p.at)
    }
}

/// A shape at a level along the path (0 to 1 of its length).
#[derive(Debug, Clone, PartialEq)]
pub struct LoftShape {
    pub at: f32,
    pub shape: Shape,
}

/// Cap Type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapType {
    Morph,
    Grid,
}

/// A shape's splines as flat points, each with whether it closes.
type Loops = Vec<(Vec<[f32; 2]>, bool)>;

/// The path's points, how far along each is (0 to 1), and the curve's own way at each where it runs smooth.
type PathPoints = (Vec<[f32; 3]>, Vec<f32>, Vec<Option<[f32; 3]>>);

/// A Loft's settings, Max's defaults from [`Loft::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct Loft {
    pub shapes: Vec<LoftShape>,
    /// The steps the path shape is drawn with (its own interpolation, 6 by default): its segments' lengths, which say where
    /// a level falls, are measured on it.
    pub path_length_steps: usize,
    pub shape_steps: usize,
    pub path_steps: usize,
    pub optimize_shapes: bool,
    pub optimize_path: bool,
    pub adaptive_path: bool,
    pub contour: bool,
    pub banking: bool,
    pub constant_cross_section: bool,
    pub linear: bool,
    pub flip_normals: bool,
    pub quad_sides: bool,
    pub cap_start: bool,
    pub cap_end: bool,
    pub cap_type: CapType,
    pub smooth_length: bool,
    pub smooth_width: bool,
    pub map_coords: bool,
    pub length_repeat: f32,
    pub width_repeat: f32,
    pub normalize: bool,
    pub material_ids: bool,
    pub scale_x: Option<Curve>,
    pub scale_y: Option<Curve>,
    pub twist: Option<Curve>,
    pub teeter_x: Option<Curve>,
    pub teeter_y: Option<Curve>,
    pub bevel: Option<Curve>,
}

impl Loft {
    /// Max's defaults (its Skin and Surface rollouts as a new Loft opens them).
    pub fn new(shapes: Vec<LoftShape>) -> Loft {
        Loft {
            shapes,
            path_length_steps: 6,
            shape_steps: 5,
            path_steps: 5,
            optimize_shapes: false,
            optimize_path: false,
            adaptive_path: true,
            contour: true,
            banking: true,
            constant_cross_section: true,
            linear: false,
            flip_normals: false,
            quad_sides: true,
            cap_start: true,
            cap_end: true,
            cap_type: CapType::Morph,
            smooth_length: true,
            smooth_width: true,
            map_coords: false,
            length_repeat: 1.0,
            width_repeat: 1.0,
            normalize: true,
            material_ids: true,
            scale_x: None,
            scale_y: None,
            twist: None,
            teeter_x: None,
            teeter_y: None,
            bevel: None,
        }
    }

    /// The skin over `path`'s first spline. No shapes, or a path of fewer than two points, make an empty mesh; shapes
    /// with different numbers of splines are refused, as Max refuses them.
    pub fn apply(&self, path: &[Spline]) -> Result<Mesh, String> {
        let empty = || Mesh::new(Vec::new(), Vec::new());
        let Some(spline) = path.iter().find(|s| s.knots.len() >= 2) else { return Ok(empty()) };
        if self.shapes.is_empty() {
            return Ok(empty());
        }
        let mut shapes = self.shapes.clone();
        shapes.sort_by(|a, b| a.at.total_cmp(&b.at));
        let loops = self.matched_loops(&shapes)?;
        if loops[0].is_empty() {
            return Ok(empty());
        }
        let (points, along, smooth) = self.path_points(spline);
        if points.len() < 2 {
            return Ok(empty());
        }
        let closed_path = spline.closed;
        let frames = self.frames(&points, closed_path, &smooth);
        let levels: Vec<f32> = shapes.iter().map(|s| s.at).collect();
        let width: usize = loops[0].iter().map(|(l, _)| l.len()).sum();
        let mut positions: Vec<[f32; 3]> = Vec::with_capacity(points.len() * width);
        // Each ring's shape as flat points, kept for the caps.
        let mut flats: Vec<Vec<Vec<[f32; 2]>>> = Vec::with_capacity(points.len());
        for (i, &s) in along.iter().enumerate() {
            let flat = self.deformed(&self.between(&loops, &levels, s), &loops[0], s);
            // Teeter's Y follows its X when it has no curve of its own, as Scale's does (Make Symmetrical).
            let (teeter_x, teeter_y) = (
                self.teeter_x.as_ref().map_or(0.0, |c| c.value(s).to_radians()),
                self.teeter_y.as_ref().or(self.teeter_x.as_ref()).map_or(0.0, |c| c.value(s).to_radians()),
            );
            let f = &frames[i];
            for l in &flat {
                for q in l {
                    // Teeter turns the shape about its own X, then its Y (loft-2027's Loft_Teeter, X and Y alike: within 0.036).
                    let (x, y, z) = (q[0], q[1], 0.0f32);
                    let (y, z) = (y * teeter_x.cos() - z * teeter_x.sin(), y * teeter_x.sin() + z * teeter_x.cos());
                    let (x, z) = (x * teeter_y.cos() + z * teeter_y.sin(), -x * teeter_y.sin() + z * teeter_y.cos());
                    let offset = [0, 1, 2].map(|k| x * f.u[k] + y * f.v[k] + z * f.t[k]);
                    // Constant Cross-Section: the part of the offset across the bend widened by 1 / cos(half the turn).
                    let widened = match f.bend {
                        Some((k, stretch)) => {
                            let across = dot(offset, k);
                            [0, 1, 2].map(|c| offset[c] + k[c] * across * (stretch - 1.0))
                        }
                        None => offset,
                    };
                    positions.push([0, 1, 2].map(|k| points[i][k] + widened[k]));
                }
            }
            flats.push(flat);
        }
        let count = points.len() as u32;
        let at = |r: u32, s: u32| (r % count) * width as u32 + s;
        let segments = if closed_path { count } else { count - 1 };
        let mut polygons: Vec<Vec<u32>> = Vec::new();
        let mut materials: Vec<u16> = Vec::new();
        let mut smoothing: Vec<u32> = Vec::new();
        let mut coords: Vec<[f32; 2]> = Vec::new();
        let mut map_faces: Vec<Vec<u32>> = Vec::new();
        // Map rows: V along the path by length (Normalize) or by ring (unchecked: which of the two Normalize means),
        // times Length Repeat; a closed path's last row comes back at its full length.
        let rows: Vec<f32> = {
            let n = count as usize + usize::from(closed_path);
            (0..n).map(|r| if self.normalize { if r < along.len() { along[r] } else { 1.0 } } else { r as f32 / (n - 1).max(1) as f32 }).collect()
        };
        let columns: Vec<Vec<f32>> = loops[0]
            .iter()
            .map(|(l, closed)| {
                let n = l.len() + usize::from(*closed);
                if self.normalize { along_loop(l, *closed) } else { (0..n).map(|c| c as f32 / (n - 1).max(1) as f32).collect() }
            })
            .collect();
        let row_width: u32 = columns.iter().map(|c| c.len() as u32).sum();
        if self.map_coords {
            for v in &rows {
                for c in &columns {
                    coords.extend(c.iter().map(|&u| [u * self.width_repeat, v * self.length_repeat]));
                }
            }
        }
        let map_at = |r: u32, c: u32| r * row_width + c;
        let mut first = 0u32;
        let mut map_first = 0u32;
        for (part, (l, closed)) in loops[0].iter().enumerate() {
            let n = l.len() as u32;
            let edges = if *closed { n } else { n - 1 };
            for r in 0..segments {
                for e in 0..edges {
                    let corners = [at(r, first + e), at(r + 1, first + e), at(r + 1, first + (e + 1) % n), at(r, first + (e + 1) % n)];
                    let map = [map_at(r, map_first + e), map_at(r + 1, map_first + e), map_at(r + 1, map_first + e + 1), map_at(r, map_first + e + 1)];
                    // Smoothing (unchecked: Max's bits): one group over the sides with both on; with one off, faces
                    // take turns across what is not smoothed.
                    let group = match (self.smooth_length, self.smooth_width) {
                        (true, true) => 1,
                        (false, true) => 1 << (r % 3),
                        (true, false) => 1 << (3 + (e + part as u32) % 3),
                        (false, false) => 0,
                    };
                    let faces: Vec<[usize; 3]> = if self.quad_sides { vec![] } else { vec![[0, 1, 2], [0, 2, 3]] };
                    if faces.is_empty() {
                        polygons.push(corners.to_vec());
                        if self.map_coords {
                            map_faces.push(map.to_vec());
                        }
                        materials.push(0);
                        smoothing.push(group);
                    } else {
                        for t in faces {
                            polygons.push(t.iter().map(|&k| corners[k]).collect());
                            if self.map_coords {
                                map_faces.push(t.iter().map(|&k| map[k]).collect());
                            }
                            materials.push(0);
                            smoothing.push(group);
                        }
                    }
                }
            }
            first += n;
            map_first += columns[part].len() as u32;
        }
        if !closed_path {
            // Caps over the closed splines, as Max 2027's Lofts have them (loft-2027): the start id 1, the end id 0, both in
            // smoothing group 32, every corner on the map's (0, 0). Grid caps are built as Morph.
            for (on, r, id) in [(self.cap_start, 0u32, 1u16), (self.cap_end, count - 1, 0u16)] {
                if !on {
                    continue;
                }
                let flat = &flats[r as usize];
                let caps = cap_polygons(&loops[0], flat);
                // Max maps every cap corner to (0, 0): the map's first vertex, which is that.
                for corners in caps {
                    // As if a shape drawn anticlockwise faced back (turned round below): the start cap as drawn, the end turned.
                    let ordered: Vec<u32> = if r == 0 { corners.clone() } else { corners.iter().rev().copied().collect() };
                    if self.map_coords {
                        map_faces.push(vec![0; ordered.len()]);
                    }
                    polygons.push(ordered.iter().map(|&s| at(r, s)).collect());
                    materials.push(id);
                    smoothing.push(1 << 31);
                }
            }
        }
        if !self.material_ids {
            materials.iter_mut().for_each(|m| *m = 0);
        }
        // Winding: everything above is built as if a shape drawn anticlockwise faced back along the path; in Max's frame it faces
        // on, so every polygon is turned round to face out of the solid, unless Flip Normals.
        if !self.flip_normals {
            for p in polygons.iter_mut().chain(map_faces.iter_mut()) {
                p.reverse();
            }
        }
        let mut mesh = Mesh::new(positions, polygons);
        mesh.materials = materials;
        mesh.smoothing = smoothing;
        if self.map_coords {
            mesh.uvs = Some(MapChannel { coords, faces: map_faces });
        }
        Ok(mesh)
    }

    /// The path's points and how far along its length each is, 0 to 1 (a closed path does not repeat its first point).
    /// The path is cut into main divisions at its knots and, with Adaptive Path Steps, at each shape's level and each
    /// deformation point; Path Steps puts that many points inside every division, evenly in the curve's parameter
    /// (straight segments left bare with Optimize Path). loft-2027: Loft_Three's shape at 50 % gives 3 divisions of 6
    /// pieces, 19 rings, Loft_Bottle's at 60 and 82 % gives 25, as Max's.
    fn path_points(&self, spline: &Spline) -> PathPoints {
        let n = spline.knots.len();
        let segments = if spline.closed { n } else { n - 1 };
        // How far along the path a point is, as Max measures a level (loft-2027's Loft_Bottle, its rings' centres at
        // t 0.2036 and 0.6416 of the second segment for 60 % and 82 %): each segment's length, taken on the path drawn at
        // its own steps, and within a segment the share of it linear in t (not in length: that gives 0.2297 and 0.6725).
        let steps = self.path_length_steps.max(1);
        let lengths: Vec<f32> = (0..segments)
            .map(|s| {
                (1..=steps)
                    .map(|k| {
                        let (a, b) = (segment_point(spline, s, (k - 1) as f32 / steps as f32), segment_point(spline, s, k as f32 / steps as f32));
                        dot(sub(b, a), sub(b, a)).sqrt()
                    })
                    .sum()
            })
            .collect();
        let before: Vec<f32> = lengths.iter().scan(0.0, |sum, &l| Some(std::mem::replace(sum, *sum + l))).collect();
        let total = lengths.iter().sum::<f32>().max(1e-30);
        let fraction = |s: usize, t: f32| -> f32 { (before[s] + t * lengths[s]) / total };
        let param = |w: f32| -> (usize, f32) {
            let length = w * total;
            let s = (0..segments).rfind(|&s| before[s] <= length).unwrap_or(0);
            (s, ((length - before[s]) / lengths[s].max(1e-30)).clamp(0.0, 1.0))
        };
        // Each segment's cuts inside it.
        let mut cuts: Vec<Vec<f32>> = vec![Vec::new(); segments];
        if self.adaptive_path {
            let mut wanted: Vec<f32> = self.shapes.iter().map(|s| s.at).collect();
            for curve in [&self.scale_x, &self.scale_y, &self.twist, &self.teeter_x, &self.teeter_y, &self.bevel].into_iter().flatten() {
                wanted.extend(curve.levels());
            }
            for w in wanted.into_iter().filter(|&w| w > 1e-4 && w < 1.0 - 1e-4) {
                let (s, t) = param(w);
                if t > 1e-4 && t < 1.0 - 1e-4 {
                    cuts[s].push(t);
                }
            }
        }
        let mut params: Vec<(usize, f32)> = Vec::new();
        for (s, inside) in cuts.iter_mut().enumerate() {
            inside.sort_by(f32::total_cmp);
            inside.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
            let (a, b) = (&spline.knots[s], &spline.knots[(s + 1) % n]);
            let bare = self.optimize_path && (a.line || is_straight(a, b));
            let bounds: Vec<f32> = std::iter::once(0.0).chain(inside.iter().copied()).chain(std::iter::once(1.0)).collect();
            for w in bounds.windows(2) {
                params.push((s, w[0]));
                if !bare {
                    params.extend((1..=self.path_steps).map(|k| (s, w[0] + (w[1] - w[0]) * k as f32 / (self.path_steps + 1) as f32)));
                }
            }
        }
        if !spline.closed && segments > 0 {
            params.push((segments - 1, 1.0));
        }
        params.dedup_by(|a, b| {
            let d = sub(segment_point(spline, a.0, a.1), segment_point(spline, b.0, b.1));
            dot(d, d) < 1e-12
        });
        let points: Vec<[f32; 3]> = params.iter().map(|&(s, t)| segment_point(spline, s, t)).collect();
        let along: Vec<f32> = params.iter().map(|&(s, t)| fraction(s, t)).collect();
        // The curve's own way at each point where it runs smooth; none at a corner knot, where the frames take the
        // bisector of the pieces either side and Constant Cross-Section widens across the turn.
        let n = spline.knots.len();
        let tangents = params
            .iter()
            .map(|&(s, t)| {
                let at_knot = t <= 1e-6;
                let k = &spline.knots[s % n];
                let open_end = !spline.closed && (s == 0 || s + 1 >= n) && at_knot;
                if at_knot && !matches!(k.kind, KnotKind::Smooth | KnotKind::Bezier) && !open_end {
                    return None;
                }
                let d = segment_tangent(spline, s, t);
                (dot(d, d) > 1e-20).then(|| normalize(d))
            })
            .collect();
        (points, along, tangents)
    }

    /// Each shape's splines stepped with Shape Steps, as flat points: outlines anticlockwise and holes clockwise (by the
    /// first shape's nesting), every shape's spline `k` given as many points as the most any has.
    fn matched_loops(&self, shapes: &[LoftShape]) -> Result<Vec<Loops>, String> {
        let mut all: Vec<Loops> = shapes
            .iter()
            .map(|s| {
                s.shape
                    .splines
                    .iter()
                    .filter(|sp| sp.knots.len() >= 2)
                    .map(|sp| {
                        let mut p = stepped(sp, self.shape_steps, self.optimize_shapes);
                        if sp.closed && p.len() > 2 && p.first() == p.last() {
                            p.pop();
                        }
                        (p.iter().map(|q| [q[0], q[1]]).collect(), sp.closed)
                    })
                    .collect()
            })
            .collect();
        let splines = all[0].len();
        if all.iter().any(|s| s.len() != splines) {
            return Err("every shape of a Loft needs as many splines as the first".into());
        }
        // Outlines anticlockwise, holes clockwise, by the first shape's nesting (unchecked: Max may keep each spline as
        // drawn and face the skin by its own rule, as its Lathe does).
        let closed: Vec<usize> = (0..splines).filter(|&k| all[0][k].1).collect();
        let first_loops: Vec<Vec<[f32; 3]>> = closed.iter().map(|&k| all[0][k].0.iter().map(|q| [q[0], q[1], 0.0]).collect()).collect();
        let depth = fill::depths(&first_loops);
        for shape in &mut all {
            for (at, &k) in closed.iter().enumerate() {
                let flat: Vec<[f32; 3]> = shape[k].0.iter().map(|q| [q[0], q[1], 0.0]).collect();
                if (fill::signed_area(&flat) >= 0.0) != depth[at].is_multiple_of(2) {
                    // Turned round, keeping its first point first.
                    shape[k].0[1..].reverse();
                }
            }
        }
        for k in 0..splines {
            let most = all.iter().map(|s| s[k].0.len()).max().unwrap_or(0);
            for shape in &mut all {
                let closed = shape[k].1;
                refine(&mut shape[k].0, closed, most);
            }
        }
        Ok(all)
    }

    /// The flat shape at `s` along the path: the two shapes either side of it blended, straight (Linear Interpolation) or
    /// eased, 3τ² − 2τ³ of the way from one to the next, the skin leaving and reaching each shape flat. Max's, measured on
    /// loft-2027's Loft_Two in the engine's frames: rings at 0.0830, 0.2489 and 0.4977 of the path blend 0.0195, 0.1550
    /// and 0.4977. So equal shapes have a straight skin between them, as the Bottle's does (0.016 from Max).
    fn between(&self, loops: &[Loops], levels: &[f32], s: f32) -> Vec<Vec<[f32; 2]>> {
        let n = levels.len();
        let pick = |k: usize| loops[k].iter().map(|(l, _)| l.clone()).collect::<Vec<_>>();
        if n == 1 || s <= levels[0] {
            return pick(0);
        }
        if s >= levels[n - 1] {
            return pick(n - 1);
        }
        let k = (0..n - 1).find(|&k| s >= levels[k] && s <= levels[k + 1]).unwrap_or(0);
        let h = (levels[k + 1] - levels[k]).max(1e-9);
        let t = (s - levels[k]) / h;
        let w = if self.linear { t } else { t * t * (3.0 - 2.0 * t) };
        loops[k]
            .iter()
            .enumerate()
            .map(|(part, (l, _))| {
                (0..l.len())
                    .map(|i| {
                        [0, 1].map(|c| {
                            let (a, b) = (loops[k][part].0[i][c], loops[k + 1][part].0[i][c]);
                            a + (b - a) * w
                        })
                    })
                    .collect()
            })
            .collect()
    }

    /// Scale, Twist and Bevel at `s` on a flat shape.
    fn deformed(&self, flat: &[Vec<[f32; 2]>], loops: &[(Vec<[f32; 2]>, bool)], s: f32) -> Vec<Vec<[f32; 2]>> {
        let sx = self.scale_x.as_ref().map_or(1.0, |c| c.value(s) / 100.0);
        let sy = self.scale_y.as_ref().map_or(sx, |c| c.value(s) / 100.0);
        let twist = self.twist.as_ref().map_or(0.0, |c| c.value(s).to_radians());
        let bevel = self.bevel.as_ref().map_or(0.0, |c| c.value(s));
        let (sin, cos) = twist.sin_cos();
        flat.iter()
            .zip(loops)
            .map(|(l, (_, closed))| {
                let scaled: Vec<[f32; 2]> = l.iter().map(|q| [q[0] * sx, q[1] * sy]).collect();
                // Bevel takes the outline in by its amount: to the left of an outline drawn anticlockwise, as every outline is
                // here (unchecked against Max: no Loft in loft-2027 uses Bevel; nor how its corners are met).
                let beveled = if bevel != 0.0 { offset(&scaled, *closed, bevel) } else { scaled };
                beveled.into_iter().map(|q| [q[0] * cos - q[1] * sin, q[0] * sin + q[1] * cos]).collect()
            })
            .collect()
    }

    /// Each ring's frame: the shape's X and Y in the world and the way the path runs, and with Constant Cross-Section
    /// the widening across a bend.
    fn frames(&self, points: &[[f32; 3]], closed: bool, smooth: &[Option<[f32; 3]>]) -> Vec<Frame> {
        let count = points.len();
        let segments = if closed { count } else { count - 1 };
        let dirs: Vec<[f32; 3]> = (0..segments).map(|i| normalize(sub(points[(i + 1) % count], points[i]))).collect();
        // A shape's X along Z × the path (to its left, seen from above) and its Y up (loft-2027's Loft_One: its first point,
        // (3, 5), at (0.456, 2.965, 5) from a path leaving along (0.988, −0.152, 0)); a shape drawn anticlockwise faces on.
        let start = |d: [f32; 3]| {
            let mut u = cross([0.0, 0.0, 1.0], d);
            if dot(u, u) < 1e-10 {
                u = cross([0.0, 1.0, 0.0], d);
            }
            let u = normalize(u);
            (u, cross(d, u))
        };
        let tangent = |i: usize| -> ([f32; 3], Option<[f32; 3]>) {
            // Where the curve runs smooth, its own way, and no widening.
            if let Some(&Some(t)) = smooth.get(i) {
                return (t, None);
            }
            let incoming = if i > 0 {
                Some(dirs[i - 1])
            } else if closed {
                Some(dirs[segments - 1])
            } else {
                None
            };
            let outgoing = if i < segments { Some(dirs[i]) } else { None };
            match (incoming, outgoing) {
                (Some(a), Some(b)) => {
                    let sum = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
                    if dot(sum, sum) < 1e-10 { (b, None) } else { (normalize(sum), Some(a)) }
                }
                (Some(a), None) => (a, None),
                (None, Some(b)) => (b, None),
                (None, None) => ([0.0, 0.0, 1.0], None),
            }
        };
        let mut frames = Vec::with_capacity(count);
        let (t0, _) = tangent(0);
        let (mut u, _) = start(t0);
        let mut previous = t0;
        let (u0, v0) = start(t0);
        for i in 0..count {
            let (t, incoming) = tangent(i);
            if !self.contour {
                frames.push(Frame { u: u0, v: v0, t: t0, bend: None });
                continue;
            }
            if self.banking {
                // Carried: turned by the least rotation from the last tangent to this one.
                u = normalize(rotate_onto(u, previous, t));
            } else {
                u = start(t).0;
            }
            previous = t;
            let v = cross(t, u);
            let bend = incoming.filter(|_| self.constant_cross_section).and_then(|a| {
                let cos_half = dot(a, t);
                let across = sub(a, [t[0] * cos_half, t[1] * cos_half, t[2] * cos_half]);
                (dot(across, across) > 1e-10 && cos_half > 1e-3).then(|| (normalize(across), 1.0 / cos_half))
            });
            frames.push(Frame { u, v, t, bend });
        }
        frames
    }
}

/// Where a ring's shape is drawn: its X and Y in the world, the path's way, and the widening across a bend.
struct Frame {
    u: [f32; 3],
    v: [f32; 3],
    t: [f32; 3],
    bend: Option<([f32; 3], f32)>,
}

/// `v` turned as the least rotation takes `from` onto `to` (both of length 1).
fn rotate_onto(v: [f32; 3], from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    let axis = cross(from, to);
    let sin = dot(axis, axis).sqrt();
    let cos = dot(from, to);
    if sin < 1e-8 {
        return v;
    }
    let k = [axis[0] / sin, axis[1] / sin, axis[2] / sin];
    let kv = cross(k, v);
    let kdv = dot(k, v) * (1.0 - cos);
    [0, 1, 2].map(|c| v[c] * cos + kv[c] * sin + k[c] * kdv)
}

/// The point at `t` on segment `s` of `spline`.
fn segment_point(spline: &Spline, s: usize, t: f32) -> [f32; 3] {
    let n = spline.knots.len();
    let (a, b) = (&spline.knots[s % n], &spline.knots[(s + 1) % n]);
    if a.line { [0, 1, 2].map(|c| a.point[c] + (b.point[c] - a.point[c]) * t) } else { bezier(a.point, a.out_handle, b.in_handle, b.point, t) }
}

/// The way segment `s` runs at `t` (not of unit length): the curve's derivative, or, where a handle lies on its knot and
/// the derivative vanishes, the way to a point a little further on.
fn segment_tangent(spline: &Spline, s: usize, t: f32) -> [f32; 3] {
    let n = spline.knots.len();
    let (a, b) = (&spline.knots[s % n], &spline.knots[(s + 1) % n]);
    if a.line {
        return sub(b.point, a.point);
    }
    let (p0, p1, p2, p3) = (a.point, a.out_handle, b.in_handle, b.point);
    let u = 1.0 - t;
    let d = [0, 1, 2].map(|c| 3.0 * u * u * (p1[c] - p0[c]) + 6.0 * u * t * (p2[c] - p1[c]) + 3.0 * t * t * (p3[c] - p2[c]));
    if dot(d, d) > 1e-12 * dot(sub(p3, p0), sub(p3, p0)).max(1e-30) {
        return d;
    }
    let (t0, t1) = if t < 0.5 { (t, t + 1e-3) } else { (t - 1e-3, t) };
    sub(segment_point(spline, s, t1), segment_point(spline, s, t0))
}

/// A spline's points with `steps` inside every segment, straight ones too unless `optimize`.
fn stepped(spline: &Spline, steps: usize, optimize: bool) -> Vec<[f32; 3]> {
    let n = spline.knots.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let segments = if spline.closed { n } else { n - 1 };
    for s in 0..segments {
        let (a, b) = (&spline.knots[s], &spline.knots[(s + 1) % n]);
        out.push(a.point);
        let straight = a.line || is_straight(a, b);
        if optimize && straight {
            continue;
        }
        for k in 1..=steps {
            let t = k as f32 / (steps + 1) as f32;
            out.push(if a.line {
                [0, 1, 2].map(|c| a.point[c] + (b.point[c] - a.point[c]) * t)
            } else {
                bezier(a.point, a.out_handle, b.in_handle, b.point, t)
            });
        }
    }
    if !spline.closed {
        out.push(spline.knots[n - 1].point);
    }
    out
}

/// How far round a flat loop each point is by length, 0 to 1, a closed loop's first point again at 1.
fn along_loop(points: &[[f32; 2]], closed: bool) -> Vec<f32> {
    let n = points.len();
    let mut out = vec![0.0];
    let mut sum = 0.0;
    for k in 1..n + usize::from(closed) {
        let (a, b) = (points[k - 1], points[k % n]);
        sum += ((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])).sqrt();
        out.push(sum);
    }
    if sum > 0.0 {
        out.iter_mut().for_each(|v| *v /= sum);
    }
    out
}

/// More points on a loop, to `count`: its longest piece halved until it has them (unchecked: how Max adds a shape's
/// missing vertices).
fn refine(points: &mut Vec<[f32; 2]>, closed: bool, count: usize) {
    while points.len() < count && points.len() >= 2 {
        let n = points.len();
        let pieces = if closed { n } else { n - 1 };
        let length = |k: usize| {
            let (a, b) = (points[k], points[(k + 1) % n]);
            (b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])
        };
        let k = (0..pieces).max_by(|&a, &b| length(a).total_cmp(&length(b))).unwrap_or(0);
        let (a, b) = (points[k], points[(k + 1) % n]);
        points.insert(k + 1, [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]);
    }
}

/// A flat polyline moved `by` along its normals (to its left as it runs), corners mitred and held to four times `by`.
fn offset(points: &[[f32; 2]], closed: bool, by: f32) -> Vec<[f32; 2]> {
    let n = points.len();
    if n < 2 {
        return points.to_vec();
    }
    let normal = |k: usize| {
        let (a, b) = (points[k % n], points[(k + 1) % n]);
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let l = (x * x + y * y).sqrt().max(1e-9);
        [-y / l, x / l]
    };
    (0..n)
        .map(|k| {
            let before = if k > 0 || closed { Some(normal(k + n - 1)) } else { None };
            let after = if k + 1 < n || closed { Some(normal(k)) } else { None };
            let m = match (before, after) {
                (Some(a), Some(b)) => {
                    let s = [a[0] + b[0], a[1] + b[1]];
                    let l = (s[0] * s[0] + s[1] * s[1]).sqrt();
                    if l < 1e-6 {
                        b
                    } else {
                        let m = [s[0] / l, s[1] / l];
                        let cos = (m[0] * b[0] + m[1] * b[1]).max(0.25);
                        [m[0] / cos, m[1] / cos]
                    }
                }
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => [0.0, 0.0],
            };
            [points[k][0] + m[0] * by, points[k][1] + m[1] * by]
        })
        .collect()
}

/// The polygons closing a ring's closed loops, as point numbers within the ring, wound as the shape is drawn: one per
/// outline alone, triangles round holes.
fn cap_polygons(loops: &[(Vec<[f32; 2]>, bool)], flat: &[Vec<[f32; 2]>]) -> Vec<Vec<u32>> {
    let mut starts = Vec::new();
    let mut first = 0u32;
    for (l, _) in loops {
        starts.push(first);
        first += l.len() as u32;
    }
    let closed: Vec<usize> = (0..loops.len()).filter(|&i| loops[i].1 && flat[i].len() >= 3).collect();
    let rings: Vec<Vec<[f32; 3]>> = closed.iter().map(|&i| flat[i].iter().map(|p| [p[0], p[1], 0.0]).collect()).collect();
    let points: Vec<[f32; 3]> = flat.iter().flat_map(|l| l.iter().map(|p| [p[0], p[1], 0.0])).collect();
    let mut out = Vec::new();
    for region in fill::regions(&rings) {
        let indices = |i: usize| -> Vec<u32> { (0..flat[closed[i]].len() as u32).map(|k| starts[closed[i]] + k).collect() };
        let outline = indices(region.outline);
        if region.holes.is_empty() {
            out.push(outline);
            continue;
        }
        let holes: Vec<Vec<u32>> = region.holes.iter().map(|&h| indices(h)).collect();
        out.extend(fill::triangulate(&points, &outline, &holes).into_iter().map(|t| t.to_vec()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::{Interpolation, Knot, KnotKind};

    fn line(points: &[[f32; 3]]) -> Spline {
        let knots = points.iter().map(|&point| Knot { kind: KnotKind::Corner, line: true, point, in_handle: point, out_handle: point }).collect();
        Spline { closed: false, knots }
    }

    fn square(half: f32) -> Shape {
        let corners = [[-half, -half, 0.0], [half, -half, 0.0], [half, half, 0.0], [-half, half, 0.0]];
        let mut s = line(&corners);
        s.closed = true;
        Shape { splines: vec![s], interpolation: Interpolation { steps: 0, optimize: true }, render: None }
    }

    /// The signed volume a closed mesh holds: positive when its faces look out.
    fn volume(m: &Mesh) -> f32 {
        let mut v = 0.0;
        for p in &m.polygons {
            for k in 1..p.len() - 1 {
                let (a, b, c) = (m.positions[p[0] as usize], m.positions[p[k] as usize], m.positions[p[k + 1] as usize]);
                v += dot(a, cross(b, c)) / 6.0;
            }
        }
        v
    }

    #[test]
    fn a_square_along_a_line_is_a_closed_box_facing_out() {
        let mut loft = Loft::new(vec![LoftShape { at: 0.0, shape: square(1.0) }]);
        loft.shape_steps = 0;
        loft.path_steps = 0;
        let m = loft.apply(&[line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]])]).unwrap();
        assert!(crate::boolean::is_closed(&m), "closed");
        assert!((volume(&m) - 40.0).abs() < 1e-3, "volume {}", volume(&m));
    }

    #[test]
    fn steps_go_on_straight_pieces_unless_optimized() {
        let mut loft = Loft::new(vec![LoftShape { at: 0.0, shape: square(1.0) }]);
        let path = [line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]])];
        // Five steps on each of the square's four sides, and five inside the path's one segment.
        assert_eq!(loft.apply(&path).unwrap().positions.len(), 24 * 7);
        loft.optimize_shapes = true;
        loft.optimize_path = true;
        assert_eq!(loft.apply(&path).unwrap().positions.len(), 4 * 2);
    }

    #[test]
    fn two_shapes_blend_and_scale_deforms() {
        let mut loft = Loft::new(vec![LoftShape { at: 0.0, shape: square(1.0) }, LoftShape { at: 1.0, shape: square(2.0) }]);
        loft.shape_steps = 0;
        loft.path_steps = 1;
        loft.linear = true;
        let m = loft.apply(&[line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]])]).unwrap();
        // The middle ring is halfway, 1.5 from the path.
        let mid: Vec<f32> = m.positions[4..8].iter().map(|p| p[1].abs().max(p[2].abs())).collect();
        assert!(mid.iter().all(|&r| (r - 1.5).abs() < 1e-5), "{mid:?}");
        loft.shapes.truncate(1);
        loft.scale_x = Some(Curve::corners(&[(0.0, 100.0), (1.0, 50.0)]));
        let m = loft.apply(&[line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]])]).unwrap();
        let end: Vec<f32> = m.positions[8..12].iter().map(|p| p[1].abs().max(p[2].abs())).collect();
        assert!(end.iter().all(|&r| (r - 0.5).abs() < 1e-5), "{end:?}");
    }

    #[test]
    fn a_bend_keeps_its_width_with_constant_cross_section() {
        let mut loft = Loft::new(vec![LoftShape { at: 0.0, shape: square(1.0) }]);
        loft.shape_steps = 0;
        loft.path_steps = 0;
        let path = [line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]])];
        let m = loft.apply(&path).unwrap();
        // The corner ring lies on the mitre, its points √2 from the path's corner across it.
        let corner = &m.positions[4..8];
        let across: Vec<f32> = corner.iter().map(|p| ((p[0] - 10.0).powi(2) + p[1].powi(2)).sqrt()).collect();
        assert!(across.iter().all(|&d| (d - std::f32::consts::SQRT_2).abs() < 1e-4), "{across:?}");
        assert!(crate::boolean::is_closed(&m));
        assert!(volume(&m) > 0.0);
    }

    #[test]
    fn bevel_takes_the_outline_in() {
        // A review found it pushed out (a square of half-size 1 at ±1.2 for a bevel of 0.2).
        let mut loft = Loft::new(vec![LoftShape { at: 0.0, shape: square(1.0) }]);
        loft.shape_steps = 0;
        loft.path_steps = 0;
        loft.bevel = Some(Curve::corners(&[(0.0, 0.2)]));
        let m = loft.apply(&[line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]])]).unwrap();
        assert!(m.positions.iter().all(|p| (p[1].abs() - 0.8).abs() < 1e-4 && (p[2].abs() - 0.8).abs() < 1e-4), "{:?}", &m.positions[..4]);
    }

    #[test]
    fn twist_turns_the_last_ring() {
        let mut loft = Loft::new(vec![LoftShape { at: 0.0, shape: square(1.0) }]);
        loft.shape_steps = 0;
        loft.path_steps = 0;
        loft.twist = Some(Curve::corners(&[(0.0, 0.0), (1.0, 45.0)]));
        let m = loft.apply(&[line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]])]).unwrap();
        // A square turned 45° has its corners on the axes, √2 out.
        let end = &m.positions[4..8];
        assert!(
            end.iter().all(|p| (p[1].abs() < 1e-4 || p[2].abs() < 1e-4) && ((p[1].powi(2) + p[2].powi(2)).sqrt() - std::f32::consts::SQRT_2).abs() < 1e-4),
            "{end:?}"
        );
    }

    #[test]
    fn a_bezier_curve_passes_its_points_and_holds_past_them() {
        let c = Curve {
            points: vec![
                CurvePoint { at: 0.2, value: 10.0, in_handle: None, out_handle: Some([0.1, 0.0]) },
                CurvePoint { at: 0.8, value: 20.0, in_handle: Some([-0.1, 0.0]), out_handle: None },
            ],
        };
        assert_eq!(c.value(0.0), 10.0);
        assert_eq!(c.value(1.0), 20.0);
        assert!((c.value(0.5) - 15.0).abs() < 1e-3);
        assert!(c.value(0.3) < 12.5, "eased in: {}", c.value(0.3));
    }
}

/// Closed skins over more than a straight path: a ring round a closed path, a shape with a hole, unlike shapes.
#[cfg(test)]
mod closed_tests {
    use super::*;
    use crate::shapes::{Interpolation, Knot, KnotKind, builders};

    fn polyline(points: &[[f32; 3]], closed: bool) -> Spline {
        let knots = points.iter().map(|&point| Knot { kind: KnotKind::Corner, line: true, point, in_handle: point, out_handle: point }).collect();
        Spline { closed, knots }
    }

    fn shape(splines: Vec<Spline>) -> Shape {
        Shape { splines, interpolation: Interpolation { steps: 6, optimize: true }, render: None }
    }

    fn holds(loft: &Loft, path: &[Spline]) {
        let m = loft.apply(path).unwrap();
        assert!(crate::boolean::is_closed(&m), "closed");
        let mut v = 0.0;
        for p in &m.polygons {
            for k in 1..p.len() - 1 {
                let (a, b, c) = (m.positions[p[0] as usize], m.positions[p[k] as usize], m.positions[p[k + 1] as usize]);
                v += dot(a, cross(b, c)) / 6.0;
            }
        }
        assert!(v > 0.0, "faces out: {v}");
    }

    #[test]
    fn round_a_closed_path() {
        let square = polyline(&[[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], true);
        let path = polyline(&[[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0], [0.0, 20.0, 0.0]], true);
        holds(&Loft::new(vec![LoftShape { at: 0.0, shape: shape(vec![square]) }]), &[path]);
    }

    #[test]
    fn a_shape_with_a_hole_and_a_bend() {
        let path = polyline(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 5.0]], false);
        holds(&Loft::new(vec![LoftShape { at: 0.0, shape: shape(builders::donut(3.0, 2.0)) }]), &[path]);
    }

    #[test]
    fn a_square_into_a_circle() {
        let square = polyline(&[[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], true);
        let path = polyline(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], false);
        let mut loft = Loft::new(vec![
            LoftShape { at: 0.0, shape: shape(vec![square.clone()]) },
            LoftShape { at: 0.5, shape: shape(vec![crate::shapes::circle(1.5)]) },
            LoftShape { at: 1.0, shape: shape(vec![square]) },
        ]);
        loft.optimize_shapes = true;
        holds(&loft, std::slice::from_ref(&path));
        loft.linear = true;
        loft.quad_sides = false;
        loft.map_coords = true;
        holds(&loft, &[path]);
    }
}

/// A bottle (2026-12-07): a shape at 0 and 60 %, a smaller one at 82 and 100 %, smooth interpolation.
#[cfg(test)]
mod bottle_tests {
    use super::*;
    use crate::shapes::{Interpolation, Knot, KnotKind};

    #[test]
    fn equal_shapes_keep_a_straight_skin_and_a_neck_its_size() {
        let shape = |r: f32| Shape { splines: vec![crate::shapes::circle(r)], interpolation: Interpolation { steps: 6, optimize: true }, render: None };
        let knot = |point: [f32; 3]| Knot { kind: KnotKind::Corner, line: true, point, in_handle: point, out_handle: point };
        let path = Spline { closed: false, knots: vec![knot([0.0, 0.0, 0.0]), knot([0.0, 0.0, 10.0])] };
        let mut loft = Loft::new(vec![
            LoftShape { at: 0.0, shape: shape(4.0) },
            LoftShape { at: 0.6, shape: shape(4.0) },
            LoftShape { at: 0.82, shape: shape(1.0) },
            LoftShape { at: 1.0, shape: shape(1.0) },
        ]);
        loft.path_steps = 20;
        let m = loft.apply(&[path]).unwrap();
        // Within a Bezier circle's own error (0.03 %) of the body below 60 % and of the neck past 82 %; the old curve was 7 % over.
        for p in &m.positions {
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!(r <= 4.01, "{p:?} at {r}");
            if p[2] < 6.0 - 1e-3 {
                assert!((r - 4.0).abs() < 0.01, "body {p:?} at {r}");
            }
            if p[2] > 8.2 + 1e-3 {
                assert!((r - 1.0).abs() < 0.0025, "neck {p:?} at {r}");
            }
        }
    }
}
