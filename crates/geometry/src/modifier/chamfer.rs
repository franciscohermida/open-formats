//! The Chamfer modifier: chosen edges replaced by strips, their meeting points by corner patches.
//! Evidence: chamfer-2027, on a box at every mitering and depth, a selection from below and a
//! cylinder. The strips and everything but a corner patch's inside are
//! exact; the patch is within 0.02 of Max's for an amount of 2.
//!
//! - Each polygon's corner at a chamfered vertex moves in: where two chosen edges meet it, to the
//!   point `amount` square from both; where one does, along the other edge to that distance.
//! - A chosen edge's strip runs between those points, a column of points across each of its ends:
//!   twice `segments` pieces, or `segments` for Tri. Depth shapes a column: 0 a straight line, 1 a tent
//!   through the original edge, 0.5 the quadratic between them.
//! - One or two chosen edges at a vertex need only their columns. Three or more leave a hole, filled
//!   with one patch of quads per polygon there, meeting at a centre.

use std::collections::{HashMap, HashSet};

use super::params::{self, ModifierSpec, SelectionUse};
use crate::poly::Poly;
use crate::{MapChannel, Mesh};

/// Max's order of `miteringType`.
pub const MITERING: &[&str] = &["quad", "uniform", "patch", "radial", "tri"];

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "chamfer",
    label: "Chamfer",
    parameters: &[
        params::number("amount", "Amount", 1.0).length().at_least(0.0),
        params::integer("segments", "Segments", 1.0, 1.0, 100.0),
        params::choice("mitering", "Mitering", MITERING, "uniform"),
        params::number("depth", "Depth", 0.5).range(0.0, 1.0).hint(
            "0 flat, 0.5 round, 1 a sharp corner as before; Quad stays flat, and Tri at one segment. Max goes below 0 for a concave curve, which is not built",
        ),
        params::boolean("open", "Open Chamfer", false),
        params::boolean("setMaterial", "Set ID", false).hint("The faces the chamfer makes take Material ID; off, each strip its polygon's"),
        params::integer("materialId", "Material ID", 1.0, 1.0, 65535.0).hint("As Max shows it, from 1"),
        params::boolean("limitEffect", "Limit Effect", false)
            .hint("Holds the amount back where chamfers would cross, as Smart Bevel's Safe Width does (Max's own hold-back differs), and says where. Min Angle and Max Angle pick edges either way"),
        params::boolean("useMinAngle", "Min Angle", true),
        params::number("minAngle", "Min Angle Value", 20.0).degrees(),
        params::boolean("useMaxAngle", "Max Angle", false),
        params::number("maxAngle", "Max Angle Value", 90.0).degrees(),
        params::boolean("smooth", "Smooth", true),
        params::number("smoothThreshold", "Smooth Threshold", 30.0).degrees(),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: None,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Chamfer {
    /// Selection "Selected Edges": these edges, as vertex pairs, whatever passes up the stack.
    pub edges: Option<Vec<[u32; 2]>>,
    pub amount: f32,
    pub segments: usize,
    /// Position in [`MITERING`].
    pub mitering: usize,
    pub depth: f32,
    pub open: bool,
    /// Only edges with their faces turned within these, in radians: Max's Min Angle and Max Angle, which pick edges with
    /// Limit Effect on or off (measured in 3dsmaxbatch, 2026-12-13: a 24-sided cylinder chamfered at Min Angle 20 keeps its
    /// 15° sides either way).
    pub limit: Option<(Option<f32>, Option<f32>)>,
    /// Max's Limit Effect: the amount held back where chamfers would cross ([`Chamfer::run_noted`]: Smart Bevel's Safe
    /// Width, not Max's own hold-back, whose result moves with how finely the faces round an edge are cut).
    pub limit_effect: bool,
    /// Smoothing groups worked out again at this angle, in radians.
    pub smooth: Option<f32>,
    /// Edit Poly's Chamfer rather than the modifier's: `segments` pieces across on a quadratic with the old
    /// vertex as its control (Quad: twice that, straight), one material to a strip, and at a four-edged
    /// vertex where one chosen edge ends, a straight column and a flat cap to a point on the opposite edge
    /// (poly-ops-2027, chamfer-segs-2027). Where three or more chosen edges meet, the columns are Max's and
    /// the fill between them is the modifier's, not Edit Poly's.
    pub poly_curve: bool,
    /// Max's Material ID, Set ID: the faces the chamfer makes (its strips and corner patches) take this id (0-based);
    /// none, each strip its polygon's.
    pub material: Option<u16>,
    /// What the reader saw set that is not built, said on the result.
    pub unbuilt: Option<&'static str>,
    /// Each chosen edge's own amount (by its vertex pair, lower first), where it differs from `amount`: Smart Bevel's,
    /// its Width over the cosine of half the edge's turn.
    pub amounts: Option<HashMap<(u32, u32), f32>>,
    /// Smart Bevel's profile (Max 2027): `segments` pieces across, a blend by depth from straight (0) to a circular arc
    /// (0.5) to the square corner (1), each point evenly spaced along its shape.
    pub smart: bool,
    /// Edges never chosen and never dissolved, at a corner taken as flat: the edges Smart Bevel splits a concave face
    /// by, as Max's Editable Poly holds a cut face in simple pieces. The pieces' corners are the whole face's.
    pub kept: Option<HashSet<(u32, u32)>>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    a.map(|c| c * s)
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}
fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// A polygon's normal by Newell, in f64 from its first corner: summed from the raw f32 points, a sliver far from the
/// origin lost its normal to rounding (each product the size of the coordinates squared, their difference the size of
/// the sliver's area), and Limit Effect, flat runs and the inward side all read it.
pub(super) fn normal(mesh: &Mesh, f: usize) -> [f32; 3] {
    let n = crate::kernel::newell(&mesh.positions, &mesh.polygons[f]).map(f64::from);
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if l > 0.0 { n.map(|c| (c / l) as f32) } else { [0.0; 3] }
}

/// A polygon filling a corner, and each corner's source polygon and place in it, for its map coordinates.
type Patch = (Vec<u32>, Vec<(usize, usize)>);

/// The polygons filling a ring of points walked round a vertex the way its polygons run, where the ring encloses
/// anything: points repeated in a row are one, a run out and back along the same points (x, y, x) is no area, and a
/// ring passing one point twice (the vertex, between two chosen edges that don't meet) is two loops. Each reversed, so
/// it runs against its neighbours.
fn holes_of(ring: Vec<(u32, (usize, usize))>) -> Vec<Patch> {
    crate::clean_ring(ring)
        .into_iter()
        .map(|mut loop_| {
            loop_.reverse();
            loop_.into_iter().unzip()
        })
        .collect()
}

/// How far a ray from corner `k` of polygon `f` along `d` (in its plane) runs inside it before crossing a side that
/// does not touch the corner; `f32::MAX` when it crosses none.
fn room(mesh: &Mesh, f: usize, k: usize, d: [f32; 3]) -> f32 {
    let p = &mesh.polygons[f];
    let n = p.len();
    let at = mesh.positions[p[k] as usize];
    let normal = normal(mesh, f);
    // In the plane: a side crossed where the ray's line and the side's meet, measured against the side's own normal.
    let mut best = f32::MAX;
    for j in 0..n {
        if j == k || (j + 1) % n == k {
            continue;
        }
        let (a, b) = (mesh.positions[p[j] as usize], mesh.positions[p[(j + 1) % n] as usize]);
        let side = sub(b, a);
        let across = cross(normal, side);
        let toward = dot(d, across);
        if toward.abs() < 1e-12 {
            continue;
        }
        let t = dot(sub(a, at), across) / toward;
        let s = dot(sub(add(at, scale(d, t)), a), side) / dot(side, side).max(1e-30);
        if t > 0.0 && (-1e-4..=1.0 + 1e-4).contains(&s) {
            best = best.min(t);
        }
    }
    best
}

/// One polygon's corner at a vertex: its place in the polygon, and the vertices either side.
#[derive(Clone, Copy)]
struct Corner {
    face: usize,
    at: usize,
    before: u32,
    after: u32,
}

/// A point on a column, depth `d` between straight (0), the quadratic through `edge` (0.5) and the
/// tent through `edge` (1). `t` runs across, 0 to 1.
/// Smart Bevel's profile (Max 2027) from `a` (t 0) to `b` (t 1) round the sharp corner `corner`: a blend by depth `d` from
/// the straight line (0) to a circular arc (0.5, an ellipse where the edge is not square) to the square corner path (1),
/// point by point, each shape stepped evenly (by angle on the arc, by length on the square path); below 0 it bows in.
/// Measured on a box in Max 2027 (depths -0.25 to 1, 3 and 4 segments): the same to the fourth decimal.
fn smart_across(a: [f32; 3], b: [f32; 3], corner: [f32; 3], d: f32, t: f32) -> [f32; 3] {
    let line = [1.0 - t, t];
    let phi = t * std::f32::consts::FRAC_PI_2;
    let circle = [1.0 - phi.sin(), 1.0 - phi.cos()];
    let p = 2.0 * t;
    let square = if p <= 1.0 { [1.0 - p, 0.0] } else { [0.0, p - 1.0] };
    let [x, y] = if d <= 0.5 {
        let k = d / 0.5;
        [line[0] + (circle[0] - line[0]) * k, line[1] + (circle[1] - line[1]) * k]
    } else {
        let k = (d - 0.5) / 0.5;
        [circle[0] + (square[0] - circle[0]) * k, circle[1] + (square[1] - circle[1]) * k]
    };
    [0, 1, 2].map(|k| corner[k] + (a[k] - corner[k]) * x + (b[k] - corner[k]) * y)
}

fn across(a: [f32; 3], b: [f32; 3], edge: [f32; 3], d: f32, t: f32) -> [f32; 3] {
    let straight = lerp(a, b, t);
    let u = 1.0 - t;
    let round = [0, 1, 2].map(|k| u * u * a[k] + 2.0 * u * t * edge[k] + t * t * b[k]);
    let tent = if t < 0.5 { lerp(a, edge, t * 2.0) } else { lerp(edge, b, t * 2.0 - 1.0) };
    if d <= 0.5 { lerp(straight, round, d * 2.0) } else { lerp(round, tent, d * 2.0 - 1.0) }
}

impl Chamfer {
    /// The amount the edge from `a` to `b` is chamfered by: its own (Smart Bevel's), or the one for all.
    fn amount_of(&self, a: u32, b: u32) -> f32 {
        self.amounts.as_ref().and_then(|m| m.get(&key(a, b))).copied().unwrap_or(self.amount)
    }

    /// The edges to chamfer: those `chosen`, or at object level every edge between two polygons that
    /// are not in one plane; with Limit Effect, only those turned within its angles.
    pub(super) fn picked(&self, mesh: &Mesh, chosen: Option<&HashSet<(u32, u32)>>) -> HashSet<(u32, u32)> {
        let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (f, p) in mesh.polygons.iter().enumerate() {
            for k in 0..p.len() {
                faces.entry(key(p[k], p[(k + 1) % p.len()])).or_default().push(f);
            }
        }
        faces
            .into_iter()
            .filter(|(edge, fs)| {
                if fs.len() != 2 {
                    return false;
                }
                let turn = dot(normal(mesh, fs[0]), normal(mesh, fs[1])).clamp(-1.0, 1.0).acos();
                if let Some(chosen) = chosen {
                    if !chosen.contains(edge) {
                        return false;
                    }
                } else if turn < 1e-3 {
                    return false;
                }
                match self.limit {
                    Some((low, high)) => low.is_none_or(|l| turn >= l) && high.is_none_or(|h| turn <= h),
                    None => true,
                }
            })
            .map(|(edge, _)| edge)
            .collect()
    }

    /// [`Chamfer::run`] with Limit Effect (on, or Tri mitering, which Max always limits): the amount held back where
    /// chamfers would cross, as Smart Bevel's Safe Width holds its width back (each face's share of room, its concave
    /// faces taken in convex pieces, then halving near what still folds), and the note says on how many edges and near
    /// where. Max's own hold-back is not this: on a box less a corner cylinder it left edges on three polygons
    /// and its volume moved with the segment count (3dsmaxbatch, 2026-12-13); Safe Width was chosen behind the
    /// switch, saying where it narrowed.
    pub fn run_noted(&self, mesh: &mut Mesh, chosen: Option<&HashSet<(u32, u32)>>) -> super::Note {
        let limited = self.limit_effect || MITERING[self.mitering] == "tri";
        if !limited || self.smart || self.poly_curve || self.amount <= 0.0 {
            return self.run(mesh, chosen).map(Into::into);
        }
        let held: Option<HashSet<(u32, u32)>> = self.edges.as_ref().map(|e| e.iter().map(|p| key(p[0], p[1])).collect());
        let mut selected = self.picked(mesh, held.as_ref().or(chosen));
        if selected.is_empty() {
            return self.unbuilt.map(Into::into);
        }
        // Far from the origin (a panel 1000 away), worked out round the mesh's middle: the room each face has is found in
        // f32, which there holds points to about 6e-5 and opened the result (2026-12-13). Moved back exactly after, points
        // that far differing from the middle by less than their own size.
        let (lo, hi) = mesh.bounds();
        let size = (0..3).map(|c| hi[c] - lo[c]).fold(0.0f32, f32::max);
        let middle = [0, 1, 2].map(|c| (lo[c] + hi[c]) * 0.5);
        let shift = if middle.iter().any(|c| c.abs() > size * 10.0) { middle } else { [0.0; 3] };
        let mut original = mesh.clone();
        for p in &mut original.positions {
            *p = [p[0] - shift[0], p[1] - shift[1], p[2] - shift[2]];
        }
        // The slivers along the chosen edges (a Boolean's, 1 to 40 µm wide) taken out, before the join: joined first, the
        // mirror lamp cover's still opened (2026-12-13).
        if self.edges.is_none() {
            crate::degenerate::dissolve_along(&mut original, &mut selected, self.amount * crate::degenerate::BEVEL_SHARE);
        }
        let whole = chosen.is_none() && self.edges.is_none();
        let mut input = original.clone();
        if whole {
            super::smart_bevel::join_flat(&mut input, &selected);
            crate::boolean::dissolve_straight(&mut input, &mut selected);
        }
        let amounts: HashMap<(u32, u32), f32> = selected.iter().map(|&e| (e, self.amount)).collect();
        let base = Chamfer { limit_effect: false, unbuilt: None, edges: None, ..self.clone() };
        let shaped = |split: bool| super::smart_bevel::SmartBevel::shaped(&input, &selected, &base, amounts.clone(), split, true, false);
        let (mut best, mut note, mut faults, mut built) = shaped(true);
        if !faults.is_empty() {
            let other = shaped(false);
            if other.2.len() < faults.len() {
                (best, note, faults, built) = other;
            }
        }
        // The edges held back, and a few places near them (their middles, the most held back first).
        let mut narrowed: Vec<(f32, [f32; 3])> = built
            .iter()
            .filter(|(_, a)| **a < self.amount * 0.999)
            .map(|(&(a, b), &x)| {
                let (p, q) = (input.positions[a as usize], input.positions[b as usize]);
                (x / self.amount, [0, 1, 2].map(|c| (p[c] + q[c]) * 0.5 + shift[c]))
            })
            .collect();
        narrowed.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1[0].total_cmp(&y.1[0])).then(x.1[1].total_cmp(&y.1[1])).then(x.1[2].total_cmp(&y.1[2])));
        *mesh = best;
        if whole {
            super::imprint::restore_lines(mesh, &original, self.amount);
        }
        if shift != [0.0; 3] {
            for p in &mut mesh.positions {
                *p = [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]];
            }
        }
        let near = narrowed
            .iter()
            .take(3)
            .map(|(_, p)| format!("({})", p.iter().map(|c| format!("{}", (c * 1000.0).round() / 1000.0)).collect::<Vec<_>>().join(", ")))
            .collect::<Vec<_>>()
            .join(", ");
        let said = if !faults.is_empty() {
            Some(format!(
                "Limit Effect held the amount back on {} edges, near {near}, and the chamfer still folds or opens: a smaller amount, or fewer edges there",
                narrowed.len()
            ))
        } else if !narrowed.is_empty() {
            Some(format!("Limit Effect held the amount back on {} edges where chamfers would cross, near {near}", narrowed.len()))
        } else {
            None
        };
        let other = self.unbuilt.or(note.filter(|n| !n.starts_with("the amount is more than")));
        match (said, other) {
            (Some(s), Some(o)) => Some(format!("{s}; {o}").into()),
            (Some(s), None) => Some(s.into()),
            (None, o) => o.map(Into::into),
        }
    }

    /// Runs on `mesh`; `chosen` is the selection passed up, as vertex pairs (`None` at object level).
    pub fn run(&self, mesh: &mut Mesh, chosen: Option<&HashSet<(u32, u32)>>) -> Option<&'static str> {
        // At object level, the flat pieces a face was cut into joined first (Smart Bevel's `join_flat`) and the points left
        // on a straight run dissolved, so that how finely a face was cut doesn't change the chamfer. Max's own result is the
        // same shape at any segment count (measured in 3dsmaxbatch, 2026-12-13: a box less a corner cylinder, 1 to 15
        // length segments, Limit Effect off: one volume), where ours moved with it and folded at some counts (a
        // segment sweep). Max keeps the cut lines as edges, and modifiers above read them (a Bend bends a segmented box at its
        // lines), so they and the points dissolved are put back into the result (`imprint`), the shape kept.
        if chosen.is_none() && self.edges.is_none() && !self.smart && !self.poly_curve {
            let mut selected = self.picked(mesh, None);
            if !selected.is_empty() && self.amount > 0.0 {
                let original = mesh.clone();
                super::smart_bevel::join_flat(mesh, &selected);
                crate::boolean::dissolve_straight(mesh, &mut selected);
                crate::degenerate::dissolve_along(mesh, &mut selected, self.amount * crate::degenerate::BEVEL_SHARE);
                let note = self.run_with(mesh, chosen, true).0;
                let reach = self.amounts.as_ref().map_or(self.amount, |a| a.values().copied().fold(self.amount, f32::max));
                super::imprint::restore_lines(mesh, &original, reach);
                return note;
            }
        }
        // A selection passed up (a Boolean's seam): the slivers along it taken out first, as at object level.
        if let Some(chosen) = chosen
            && self.edges.is_none()
            && !self.smart
            && !self.poly_curve
            && self.amount > 0.0
        {
            let mut selected = chosen.clone();
            crate::degenerate::dissolve_along(mesh, &mut selected, self.amount * crate::degenerate::BEVEL_SHARE);
            return self.run_with(mesh, Some(&selected), true).0;
        }
        self.run_with(mesh, chosen, true).0
    }

    /// [`Chamfer::run`], how many of the result's polygons, from the first, are the input's own (their corners moved), and
    /// how many strips follow them (quads, a row across each: `[b_i, a_i, a_i+1, b_i+1]`, row 0 on one of the edge's
    /// polygons and the last on the other); the corner patches come after.
    pub(super) fn run_counted(&self, mesh: &mut Mesh, chosen: Option<&HashSet<(u32, u32)>>) -> (Option<&'static str>, usize, usize) {
        self.run_with(mesh, chosen, true)
    }

    /// [`Chamfer::run`]; with `dissolve`, flat pieces between two chosen edges are joined first and it runs again.
    #[allow(clippy::needless_range_loop)]
    fn run_with(&self, mesh: &mut Mesh, chosen: Option<&HashSet<(u32, u32)>>, dissolve: bool) -> (Option<&'static str>, usize, usize) {
        let held: Option<HashSet<(u32, u32)>> = self.edges.as_ref().map(|e| e.iter().map(|p| key(p[0], p[1])).collect());
        let selected = self.picked(mesh, held.as_ref().or(chosen));
        if selected.is_empty() || self.amount <= 0.0 {
            return (self.unbuilt, mesh.polygons.len(), 0);
        }
        let crosses = self.crosses(mesh, &selected);
        let d = if self.smart {
            self.depth
        } else if matches!(MITERING[self.mitering], "quad" | "tri") {
            0.0
        } else {
            self.depth
        };
        let tri = MITERING[self.mitering] == "tri" && !self.poly_curve;
        // Pieces across a column; a column's middle is a point of its own only when it is even.
        let pieces = if self.open {
            1
        } else if self.smart || tri || (self.poly_curve && MITERING[self.mitering] != "quad") {
            self.segments.max(1)
        } else {
            self.segments.max(1) * 2
        };
        let mut positions = mesh.positions.clone();
        // Corners at each vertex, and which is which round it.
        let mut at_vertex: HashMap<u32, Vec<Corner>> = HashMap::new();
        for (f, p) in mesh.polygons.iter().enumerate() {
            let n = p.len();
            for k in 0..n {
                at_vertex.entry(p[k]).or_default().push(Corner { face: f, at: k, before: p[(k + n - 1) % n], after: p[(k + 1) % n] });
            }
        }
        // Each affected corner's route round where the vertex was: the vertices its polygon now passes,
        // from the side of its `before` edge to the side of its `after` edge.
        let mut routes: HashMap<(usize, usize), Vec<u32>> = HashMap::new();
        let mut extra: Vec<Patch> = Vec::new();
        let mut routes_after: Vec<((usize, usize), Vec<u32>)> = Vec::new();
        // Columns across a chosen edge at a vertex, from its polygon running toward the vertex... by the
        // two end points: both directions read the one list.
        let mut columns: HashMap<(u32, (u32, u32)), Vec<u32>> = HashMap::new();
        let poly_curve = self.poly_curve && MITERING[self.mitering] != "quad";
        let mut column_of = |positions: &mut Vec<[f32; 3]>, v: u32, edge_point: [f32; 3], from: u32, to: u32, straight: bool| -> Vec<u32> {
            let k = key(from, to);
            let stored = columns.entry((v, k)).or_insert_with(|| {
                let (a, b) = (positions[k.0 as usize], positions[k.1 as usize]);
                let mut list = vec![k.0];
                for i in 1..pieces {
                    list.push(positions.len() as u32);
                    let t = i as f32 / pieces as f32;
                    positions.push(if straight {
                        lerp(a, b, t)
                    } else if poly_curve {
                        lerp(lerp(a, edge_point, t), lerp(edge_point, b, t), t)
                    } else if self.smart {
                        smart_across(a, b, edge_point, d, t)
                    } else {
                        across(a, b, edge_point, d, t)
                    });
                }
                list.push(k.1);
                list
            });
            if k.0 == from { stored.clone() } else { stored.iter().rev().copied().collect() }
        };
        // The point each corner moved to, kept to build the strips: (face, at) to its vertex.
        let mut moved: HashMap<(usize, usize), (u32, u32)> = HashMap::new();
        let mut vertices: Vec<u32> = at_vertex.keys().copied().collect();
        vertices.sort_unstable();
        let mut flat_runs: HashSet<(u32, u32)> = HashSet::new();
        for &v in &vertices {
            let corners = &at_vertex[&v];
            if !corners.iter().any(|c| selected.contains(&key(v, c.after)) || selected.contains(&key(v, c.before))) {
                continue;
            }
            let at = positions[v as usize];
            // Round the vertex: crossing a corner's `after` edge leads to the corner whose `before` it is. A vertex two
            // sheets of surface share (an open model's parts meeting at a point: a teapot, its spout and lid on
            // the body, 2026-12-13) has a fan for each, each built in turn: one walk reached one sheet, and the strips
            // looked up corners of the other that had no point (a panic).
            let mut covered: HashSet<(usize, usize)> = HashSet::new();
            loop {
                let left: Vec<Corner> = corners.iter().filter(|c| !covered.contains(&(c.face, c.at))).copied().collect();
                if left.is_empty() {
                    break;
                }
                let start = left.iter().position(|c| !left.iter().any(|o| o.after == c.before)).unwrap_or(0);
                let mut fan = vec![left[start]];
                while let Some(next) = left.iter().find(|o| o.before == fan.last().unwrap().after) {
                    if fan.iter().any(|c| c.face == next.face && c.at == next.at) {
                        break;
                    }
                    fan.push(*next);
                }
                covered.extend(fan.iter().map(|c| (c.face, c.at)));
                let closed = left.iter().find(|o| o.before == fan.last().unwrap().after).is_some_and(|o| o.face == fan[0].face && o.at == fan[0].at);
                let chosen_at = |c: u32| selected.contains(&key(v, c));
                let direction = |o: u32, positions: &[[f32; 3]]| unit(sub(positions[o as usize], at));
                let sine = |a: [f32; 3], b: [f32; 3]| dot(cross(a, b), cross(a, b)).sqrt().max(1e-3);
                // Points on unchosen edges: a corner's chosen side says how far along. Two corners sharing the
                // edge share one point, at the middle of what each asks.
                let mut along: HashMap<u32, (f32, f32)> = HashMap::new();
                for c in &fan {
                    let (b, a) = (chosen_at(c.before), chosen_at(c.after));
                    if a != b {
                        let (free, fixed) = if b { (c.after, c.before) } else { (c.before, c.after) };
                        // `amount / sine`, but `amount` itself where the edges are all but in line, their sine under 0.1
                        // (5.74°): Max's rule, its slide the amount at 5.70° and amount / sine at 5.76° (a wedge in Max
                        // 2027, 2026-12-11). Without it a Boolean's slivers slid their points to the far ends of their
                        // edges, and the chamfer sprawled over them (a lid).
                        let s = sine(direction(free, &positions), direction(fixed, &positions));
                        let amount = self.amount_of(v, fixed);
                        let dist = if s < 0.1 { amount } else { amount / s };
                        let entry = along.entry(free).or_insert((0.0, 0.0));
                        entry.0 += dist;
                        entry.1 += 1.0;
                    }
                }
                let mut on_edge: HashMap<u32, u32> = HashMap::new();
                let mut ordered: Vec<u32> = along.keys().copied().collect();
                ordered.sort_unstable();
                for free in ordered {
                    let (sum, count) = along[&free];
                    let edge_length = dot(sub(positions[free as usize], at), sub(positions[free as usize], at)).sqrt();
                    let dist = (sum / count).min(edge_length * 0.999);
                    on_edge.insert(free, positions.len() as u32);
                    let point = add(at, scale(direction(free, &positions), dist));
                    positions.push(point);
                }
                // Each corner's own point(s): the one its `before` side shows and the one its `after` side shows.
                let ends: Vec<(u32, u32)> = fan
                    .iter()
                    .map(|c| {
                        let (b, a) = (chosen_at(c.before), chosen_at(c.after));
                        if b && a {
                            let (u, w) = (direction(c.before, &positions), direction(c.after, &positions));
                            // Into the polygon, `amount` from both edges: along the bisector at a convex corner, against it at
                            // a reflex one (an L's inner corner went out over the empty quarter and its corner patch folded:
                            // a couch, 2026-12-11; Max's lands at (37, 37) where it went to (43, 43)).
                            let inward = if dot(cross(w, u), normal(mesh, c.face)) < 0.0 { -1.0 } else { 1.0 };
                            // No further than the polygon has room for: at a sliver's sharp corner (a Boolean's, 1° to 2°)
                            // `amount / sine` threw the point 0.3 out on a lid 0.4 across, where Max keeps it on the sliver
                            // (a lid, 2026-12-11).
                            // Two chosen edges running straight on (a corner on a chamfered side, of 180°): the bisector
                            // is no direction and `sine` its floor, so the point went back toward the vertex. Square to
                            // the edges into the polygon instead, `amount` in, as the straight side's own offset.
                            let straight = dot(u, w) < 0.0 && dot(cross(u, w), cross(u, w)).sqrt() < 1e-2;
                            // Each edge's own amount (Smart Bevel's differ by the edge's angle): where the two offset lines
                            // cross, `(a_w u + a_u w) / sine`; with one amount, along the bisector as before.
                            let (a_u, a_w) = (self.amount_of(v, c.before), self.amount_of(v, c.after));
                            let (way, reach) = if straight {
                                (unit(cross(normal(mesh, c.face), w)), (a_u + a_w) * 0.5)
                            } else {
                                let off = scale(add(scale(u, a_w), scale(w, a_u)), inward / sine(u, w));
                                (unit(off), dot(off, off).sqrt())
                            };
                            let reach = reach.min(room(mesh, c.face, c.at, way) * 0.999);
                            let point = add(at, scale(way, reach));
                            let index = positions.len() as u32;
                            positions.push(point);
                            (index, index)
                        } else if a {
                            (on_edge[&c.before], u32::MAX)
                        } else if b {
                            (u32::MAX, on_edge[&c.after])
                        } else {
                            let first = on_edge.get(&c.before).copied().unwrap_or(u32::MAX);
                            (first, on_edge.get(&c.after).copied().unwrap_or(u32::MAX))
                        }
                    })
                    .collect();
                let mut ends = ends;
                // Three or more corners in one plane between two chosen edges, joined by edges where the surface doesn't
                // turn (a Boolean's cap cut into pieces round a slot's end: a chair back, 2026-12-11), are one
                // corner: one point `amount` from both chosen edges, as a single polygon's would be. Each piece's own slide
                // left the middle pieces at the vertex and the gap between folded. Two corners and one flat edge (a
                // segmented box's side) stay as Max builds them; so does a run whose chosen edges are all but in line.
                let mut in_run = vec![false; fan.len()];
                {
                    let n = fan.len();
                    let flat_after = |i: usize| {
                        let j = (i + 1) % n;
                        (closed || i + 1 < n)
                            && !chosen_at(fan[i].after)
                            && (self.kept.as_ref().is_some_and(|k| k.contains(&key(v, fan[i].after)))
                                || dot(normal(mesh, fan[i].face), normal(mesh, fan[j].face)).clamp(-1.0, 1.0).acos() < 1e-3)
                    };
                    for start in 0..n {
                        if !chosen_at(fan[start].before) {
                            continue;
                        }
                        let mut last = start;
                        let mut steps = 0;
                        while flat_after(last) && steps < n {
                            last = (last + 1) % n;
                            steps += 1;
                        }
                        if steps < 1 || !chosen_at(fan[last].after) || last == start {
                            continue;
                        }
                        let (u, w) = (direction(fan[start].before, &positions), direction(fan[last].after, &positions));
                        if sine(u, w) < 0.1 {
                            continue;
                        }
                        let inward = if dot(cross(w, u), normal(mesh, fan[start].face)) < 0.0 { -1.0 } else { 1.0 };
                        let (a_u, a_w) = (self.amount_of(v, fan[start].before), self.amount_of(v, fan[last].after));
                        let off = scale(add(scale(u, a_w), scale(w, a_u)), inward / sine(u, w));
                        let point = add(at, off);
                        let index = positions.len() as u32;
                        positions.push(point);
                        let mut k = start;
                        loop {
                            ends[k] = (index, index);
                            in_run[k] = true;
                            if k == last {
                                break;
                            }
                            if !self.kept.as_ref().is_some_and(|kept| kept.contains(&key(v, fan[k].after))) {
                                flat_runs.insert(key(v, fan[k].after));
                            }
                            k = (k + 1) % n;
                        }
                    }
                }
                let ends = ends;
                // The point of a corner on its chosen side, for that side's column.
                let toward_after = |i: usize| -> u32 {
                    let c = &fan[i];
                    if chosen_at(c.after) { ends[i].0 } else { u32::MAX }
                };
                let toward_before = |i: usize| -> u32 {
                    let c = &fan[i];
                    if chosen_at(c.before) { ends[i].1 } else { u32::MAX }
                };
                let count = fan.len();
                let chosen_count = (0..count).filter(|&i| chosen_at(fan[i].after)).count();
                let capped = self.poly_curve && !self.open && closed && count == 4 && chosen_count == 1;
                // A column across each chosen edge met here: from the corner it is the `after` of to the
                // corner it is the `before` of.
                let mut across_chosen: Vec<(usize, u32, Vec<u32>, [f32; 3])> = Vec::new();
                for i in 0..count {
                    let c = fan[i];
                    if !chosen_at(c.after) || (!closed && i + 1 == count) {
                        continue;
                    }
                    let j = (i + 1) % count;
                    let (from, to) = (toward_after(i), toward_before(j));
                    if from == u32::MAX || to == u32::MAX {
                        continue;
                    }
                    // The column bends over the edge: with three or more chosen edges here, at the further of
                    // how far along it its ends stand (CylAngle); with fewer, over the vertex itself (SelTwo).
                    let way = direction(c.after, &positions);
                    // How far along the edge a column end stands; one behind the vertex (a concave or saddle corner) counts
                    // as none, where its size pushed the bend forward.
                    let reach_of = |p: u32, positions: &[[f32; 3]]| dot(sub(positions[p as usize], at), way).max(0.0);
                    let (r1, r2) = (reach_of(from, &positions), reach_of(to, &positions));
                    let bends_past = if self.poly_curve { chosen_count == 3 } else { chosen_count >= 3 };
                    let edge_point = if bends_past { add(at, scale(way, r1.max(r2))) } else { at };
                    let list = column_of(&mut positions, v, edge_point, from, to, capped);
                    across_chosen.push((i, c.after, list, edge_point));
                }
                // Routes.
                for (i, c) in fan.iter().enumerate() {
                    let route: Vec<u32> = if in_run[i] || (chosen_at(c.before) && chosen_at(c.after)) {
                        vec![ends[i].0]
                    } else if chosen_at(c.before) || chosen_at(c.after) {
                        vec![if chosen_at(c.after) { ends[i].0 } else { ends[i].1 }]
                    } else {
                        // Between two unchosen edges: with one chosen edge at the vertex and this corner the
                        // only one away from it, the column across that edge passes here.
                        let (from, to) = ends[i];
                        match (from, to) {
                            (u32::MAX, u32::MAX) => vec![v],
                            (from, u32::MAX) => vec![from, v],
                            (u32::MAX, to) => vec![v, to],
                            (from, to) => {
                                let found = across_chosen.iter().find(|(_, _, list, _)| {
                                    (list[0] == from && *list.last().unwrap() == to) || (list[0] == to && *list.last().unwrap() == from)
                                });
                                match found {
                                    Some((_, _, list, _)) if list[0] == from => list.clone(),
                                    Some((_, _, list, _)) => list.iter().rev().copied().collect(),
                                    None => vec![from, v, to],
                                }
                            }
                        }
                    };
                    routes.insert((c.face, c.at), route);
                    moved.insert((c.face, c.at), ends[i]);
                }
                // One chosen edge ending at a four-edged vertex: the vertex goes, its opposite edge gets a point,
                // and a flat cap of rows runs from the column to that point.
                if capped && let Some((i, _, list, _)) = across_chosen.first() {
                    let i = *i;
                    let (left, right) = (fan[(i + 3) % 4], fan[(i + 2) % 4]);
                    let (a_point, b_point) = (list[0], *list.last().unwrap());
                    let opposite = left.before;
                    let reach = |p: u32| dot(sub(positions[p as usize], at), sub(positions[p as usize], at)).sqrt();
                    let edge_length = dot(sub(positions[opposite as usize], at), sub(positions[opposite as usize], at)).sqrt();
                    let dist = ((reach(a_point) + reach(b_point)) * 0.5).min(edge_length * 0.999);
                    let apex = positions.len() as u32;
                    positions.push(add(at, scale(direction(opposite, &positions), dist)));
                    let mut rows: Vec<Vec<u32>> = vec![list.clone()];
                    let cap_rows = if poly_curve { pieces } else { 1 };
                    for r in 1..cap_rows {
                        let t = r as f32 / pieces as f32;
                        let (from, to) =
                            (lerp(positions[a_point as usize], positions[apex as usize], t), lerp(positions[b_point as usize], positions[apex as usize], t));
                        let mut row = Vec::with_capacity(pieces + 1);
                        for c in 0..=pieces {
                            row.push(positions.len() as u32);
                            positions.push(lerp(from, to, c as f32 / pieces as f32));
                        }
                        rows.push(row);
                    }
                    let side = |column: usize| -> Vec<u32> { rows.iter().map(|row| row[column]).chain([apex]).collect() };
                    // `left` runs from the opposite edge to the a side, `right` from the b side to the opposite edge.
                    routes_after.push(((left.face, left.at), side(0).into_iter().rev().collect()));
                    routes_after.push(((right.face, right.at), side(pieces)));
                    let source = (right.face, right.at);
                    if poly_curve {
                        for r in 0..pieces {
                            for c in 0..pieces {
                                let ring = if r + 1 == pieces {
                                    vec![rows[r][c], apex, rows[r][c + 1]]
                                } else {
                                    vec![rows[r][c], rows[r + 1][c], rows[r + 1][c + 1], rows[r][c + 1]]
                                };
                                let corners = ring.len();
                                extra.push((ring, vec![source; corners]));
                            }
                        }
                    } else {
                        // Quad: one polygon over the column.
                        let mut ring = vec![a_point, apex];
                        ring.extend(list.iter().rev());
                        ring.pop();
                        let corners = ring.len();
                        extra.push((ring, vec![source; corners]));
                    }
                }
                // One or two chosen edges: what is left round the vertex closes by itself when nothing but one corner or one
                // unchosen edge lies between columns (a box's corner: the opposite corner takes the column, or two columns
                // are one). With more between (a Boolean's slivers along a chamfered rim: a lid, 2026-12-11) the
                // ring round the vertex, each corner's points and the columns between, encloses a hole, filled against the
                // corners' way.
                if (1..=2).contains(&chosen_count) && closed && !self.open && !capped {
                    let mut ring: Vec<(u32, (usize, usize))> = Vec::new();
                    for (i, c) in fan.iter().enumerate() {
                        let source = (c.face, c.at);
                        ring.extend(routes[&source].iter().map(|&p| (p, source)));
                        if let Some((_, _, list, _)) = across_chosen.iter().find(|(k, ..)| *k == i) {
                            ring.extend(list.iter().map(|&p| (p, source)));
                        }
                    }
                    extra.extend(holes_of(ring));
                }
                // A hole where three or more chosen edges meet.
                if chosen_count >= 3 && closed && !self.open {
                    let half = if pieces.is_multiple_of(2) { pieces / 2 } else { 0 };
                    if half == 0 {
                        // One polygon over the columns (Tri).
                        let mut ring = Vec::new();
                        let mut sources = Vec::new();
                        for (i, _, list, _) in across_chosen.iter().rev() {
                            for &p in list.iter().rev().skip(1) {
                                ring.push(p);
                                sources.push((fan[*i].face, fan[*i].at));
                            }
                        }
                        extra.push((ring, sources));
                    } else {
                        let mid = |list: &Vec<u32>| list[half];
                        let flat: Vec<[f32; 3]> = across_chosen
                            .iter()
                            .map(|(_, _, list, edge_point)| {
                                let (a, b) = (positions[list[0] as usize], positions[*list.last().unwrap() as usize]);
                                across(a, b, *edge_point, 0.5, 0.5)
                            })
                            .collect();
                        let m = flat.len() as f32;
                        let middle = scale(flat.iter().fold([0.0; 3], |s, p| add(s, *p)), 1.0 / m);
                        let half_way = lerp(middle, at, 0.25);
                        // Flat: the corners' own middle.
                        let group_points: Vec<[f32; 3]> = across_chosen.iter().map(|(_, _, list, _)| positions[list[0] as usize]).collect();
                        let flat_centre = scale(group_points.iter().fold([0.0; 3], |s, p| add(s, *p)), 1.0 / m);
                        let centre = if d <= 0.5 { lerp(flat_centre, half_way, d * 2.0) } else { lerp(half_way, at, d * 2.0 - 1.0) };
                        let centre_index = positions.len() as u32;
                        positions.push(centre);
                        // From each column's middle to the centre: a curve, shared by the two sectors beside it.
                        let mut spokes: Vec<Vec<u32>> = Vec::with_capacity(across_chosen.len());
                        for (_, edge_end, list, _) in &across_chosen {
                            let start = positions[mid(list) as usize];
                            let edge_dir = direction(*edge_end, &positions);
                            let to_centre = sub(centre, start);
                            let projected = scale(edge_dir, dot(to_centre, edge_dir));
                            let round_control = add(start, scale(projected, 0.6));
                            let straight_control = lerp(start, centre, 0.5);
                            let control =
                                if d <= 0.5 { lerp(straight_control, round_control, d * 2.0) } else { lerp(round_control, straight_control, d * 2.0 - 1.0) };
                            let mut spoke = vec![mid(list)];
                            for s in 1..half {
                                let t = s as f32 / half as f32;
                                let u = 1.0 - t;
                                spoke.push(positions.len() as u32);
                                positions.push([0, 1, 2].map(|k| u * u * start[k] + 2.0 * u * t * control[k] + t * t * centre[k]));
                            }
                            spoke.push(centre_index);
                            spokes.push(spoke);
                        }
                        // A sector per corner between chosen edges: its point, half of the column on each side,
                        // the two spokes; inside, a Coons patch over those four curves.
                        let columns_count = across_chosen.len();
                        for c in 0..columns_count {
                            // Column `c` leaves the point it starts from going away over the corner's `after`
                            // edge; the column before ends there.
                            let (i, _, next_column, _) = &across_chosen[c];
                            let previous = (c + columns_count - 1) % columns_count;
                            let (_, _, previous_column, _) = &across_chosen[previous];
                            let point = next_column[0];
                            // The half running from the point out over `after`.
                            let out_after: Vec<u32> = next_column[..=half].to_vec();
                            // The half running from the point back over `before`.
                            let out_before: Vec<u32> = previous_column[half..].iter().rev().copied().collect();
                            let g = |p: u32, positions: &[[f32; 3]]| positions[p as usize];
                            let mut grid = vec![vec![0u32; half + 1]; half + 1];
                            for j in 0..=half {
                                grid[0][j] = out_after[j];
                                grid[j][0] = out_before[j];
                                grid[half][j] = spokes[previous][j];
                                grid[j][half] = spokes[c][j];
                            }
                            let _ = point;
                            let _ = previous_column;
                            for row in 1..half {
                                for col in 1..half {
                                    let (s, t) = (row as f32 / half as f32, col as f32 / half as f32);
                                    let p = |a: u32| g(a, &positions);
                                    let along_rows = lerp(p(grid[row][0]), p(grid[row][half]), t);
                                    let along_cols = lerp(p(grid[0][col]), p(grid[half][col]), s);
                                    let corners_mix = lerp(lerp(p(grid[0][0]), p(grid[0][half]), t), lerp(p(grid[half][0]), p(grid[half][half]), t), s);
                                    let value = [0, 1, 2].map(|k| along_rows[k] + along_cols[k] - corners_mix[k]);
                                    grid[row][col] = positions.len() as u32;
                                    positions.push(value);
                                }
                            }
                            let source = (fan[*i].face, fan[*i].at);
                            for row in 0..half {
                                for col in 0..half {
                                    extra.push((vec![grid[row][col], grid[row + 1][col], grid[row + 1][col + 1], grid[row][col + 1]], vec![source; 4]));
                                }
                            }
                        }
                    }
                }
            }
        }
        // Runs of flat pieces found: they are one polygon, built again as such.
        if dissolve && !flat_runs.is_empty() {
            let mut joined = mesh.clone();
            joined.dissolve_edges(&flat_runs);
            if joined.polygons.len() < mesh.polygons.len() {
                let done = self.run_with(&mut joined, chosen, false);
                *mesh = joined;
                return done;
            }
        }
        routes.extend(routes_after);
        let originals = mesh.polygons.len();
        let mut strips = 0;
        // The polygons: each original, its corners replaced; and a strip per chosen edge.
        let mut polygons: Vec<Vec<u32>> = Vec::with_capacity(mesh.polygons.len());
        let mut sources: Vec<Vec<(usize, usize)>> = Vec::with_capacity(mesh.polygons.len());
        for (f, p) in mesh.polygons.iter().enumerate() {
            let mut polygon = Vec::with_capacity(p.len());
            let mut source = Vec::with_capacity(p.len());
            for (k, &v) in p.iter().enumerate() {
                match routes.get(&(f, k)) {
                    Some(route) => {
                        for &q in route {
                            polygon.push(q);
                            source.push((f, k));
                        }
                    }
                    None => {
                        polygon.push(v);
                        source.push((f, k));
                    }
                }
            }
            polygons.push(polygon);
            sources.push(source);
        }
        let mut materials: Vec<u16> = (0..mesh.polygons.len()).map(|f| mesh.material(f)).collect();
        if !self.open {
            let mut edges: Vec<(u32, u32)> = selected.iter().copied().collect();
            edges.sort_unstable();
            for (a, b) in edges {
                // The two polygons: one running a → b, the other b → a.
                let (Some(left), Some(right)) = (at_vertex[&a].iter().find(|c| c.after == b), at_vertex[&a].iter().find(|c| c.before == b)) else {
                    continue;
                };
                let (Some(left_b), Some(right_b)) =
                    (at_vertex[&b].iter().find(|c| c.face == left.face && c.before == a), at_vertex[&b].iter().find(|c| c.face == right.face && c.after == a))
                else {
                    continue;
                };
                let end = |v: u32, near: &Corner, far: &Corner, near_after: bool| -> Vec<u32> {
                    // From this end's corner in the left polygon to its corner in the right.
                    let from = if near_after { moved[&(near.face, near.at)].0 } else { moved[&(near.face, near.at)].1 };
                    let to = if near_after { moved[&(far.face, far.at)].1 } else { moved[&(far.face, far.at)].0 };
                    let k = key(from, to);
                    let stored = &columns[&(v, k)];
                    if k.0 == from { stored.clone() } else { stored.iter().rev().copied().collect() }
                };
                let column_a = end(a, left, right, true);
                let column_b = end(b, left_b, right_b, false);
                let count = column_a.len().min(column_b.len());
                for i in 0..count - 1 {
                    // Each half of a strip takes its polygon's material; a strip of one piece, the first polygon's.
                    let first_half = if count == 2 || poly_curve { left.face < right.face } else { i * 2 < count - 1 };
                    let (face, corner) = if first_half { (left, left_b) } else { (right, right_b) };
                    polygons.push(vec![column_b[i], column_a[i], column_a[i + 1], column_b[i + 1]]);
                    sources.push(vec![(corner.face, corner.at), (face.face, face.at), (face.face, face.at), (corner.face, corner.at)]);
                    materials.push(self.material.unwrap_or_else(|| mesh.material(face.face)));
                }
            }
            strips = polygons.len() - originals;
            for (ring, source) in extra {
                materials.push(self.material.unwrap_or_else(|| mesh.material(source[0].0)));
                polygons.push(ring);
                sources.push(source);
            }
        }
        // Map channels: a corner's numbers are its source polygon's, carried along that polygon's plane.
        let remap = |map: &MapChannel| -> Option<MapChannel> {
            if map.faces.len() != mesh.polygons.len() {
                return None;
            }
            let mut coords = Vec::new();
            let mut faces = Vec::with_capacity(polygons.len());
            for (polygon, source) in polygons.iter().zip(&sources) {
                let mut face = Vec::with_capacity(polygon.len());
                for (&v, &(f, k)) in polygon.iter().zip(source) {
                    let original = &mesh.polygons[f];
                    let n = original.len();
                    let (p, a, b) = (
                        mesh.positions[original[k] as usize],
                        mesh.positions[original[(k + n - 1) % n] as usize],
                        mesh.positions[original[(k + 1) % n] as usize],
                    );
                    let (ua, ub) = (sub(a, p), sub(b, p));
                    let w = sub(positions[v as usize], p);
                    let (aa, ab, bb, wa, wb) = (dot(ua, ua), dot(ua, ub), dot(ub, ub), dot(w, ua), dot(w, ub));
                    let det = aa * bb - ab * ab;
                    let (l1, l2) = if det.abs() > 1e-12 { ((wa * bb - wb * ab) / det, (wb * aa - wa * ab) / det) } else { (0.0, 0.0) };
                    let m = &map.faces[f];
                    let (tp, ta, tb) = (map.coords[m[k] as usize], map.coords[m[(k + n - 1) % n] as usize], map.coords[m[(k + 1) % n] as usize]);
                    face.push(coords.len() as u32);
                    coords.push([tp[0] + l1 * (ta[0] - tp[0]) + l2 * (tb[0] - tp[0]), tp[1] + l1 * (ta[1] - tp[1]) + l2 * (tb[1] - tp[1])]);
                }
                faces.push(face);
            }
            Some(MapChannel { coords, faces })
        };
        let uvs = mesh.uvs.as_ref().and_then(remap);
        let channels: Vec<(u16, MapChannel)> = mesh.channels.iter().filter_map(|(n, m)| remap(m).map(|m| (*n, m))).collect();
        // Vertices nothing uses any more go, the rest numbered down.
        let mut used = vec![u32::MAX; positions.len()];
        let mut kept = Vec::with_capacity(positions.len());
        let mut old = Vec::with_capacity(positions.len());
        for polygon in &mut polygons {
            for v in polygon.iter_mut() {
                if used[*v as usize] == u32::MAX {
                    used[*v as usize] = kept.len() as u32;
                    kept.push(positions[*v as usize]);
                    old.push((*v as usize) < mesh.positions.len());
                }
                *v = used[*v as usize];
            }
        }
        let mut result = Mesh::new(kept, polygons);
        result.materials = materials;
        result.uvs = uvs;
        result.channels = channels;
        // A point placed within a hundredth of the amount of another is that point: on an edge shorter than the amount
        // the point stops 0.1% of the edge short of its far end, a hair from the point there (a Boolean's slivers: a
        // lid after a Boolean drew degenerate triangles and edges on four once welded by position).
        // Of the amount, not of the smallest of `amounts`: a strip Smart Bevel narrowed under a hundredth of its width is
        // welded shut, and welding at the smallest instead left the Basin and the lid folded and open (2026-12-13).
        result.weld_new(|i| !old[i], self.amount * 1e-2);
        if let Some(threshold) = self.smooth {
            let mut poly = Poly::new(result);
            poly.resmooth(threshold);
            result = poly.mesh;
        }
        *mesh = result;
        let note = if self.unbuilt.is_some() {
            self.unbuilt
        } else if self.depth < 0.0 {
            Some("a negative depth is taken as 0: the concave curve is not built")
        } else if MITERING[self.mitering] == "tri" && self.segments > 1 && !self.poly_curve {
            Some("Tri past one segment: Max curves it and adds corner polygons, not built")
        } else if crosses {
            Some(
                "the amount is more than a polygon has room for between its chamfered edges, so chamfers cross and the surface \
                 folds inside out, as it does in 3ds Max: chamfer fewer edges (a Min Angle above the faceting, or chosen edges) or \
                 a smaller amount",
            )
        } else {
            None
        };
        (note, originals, strips)
    }

    /// Whether some polygon's corners, moved in as the chamfer moves them (`amount` square from each chosen side, along
    /// an unchosen one), pass each other: a side of the polygon comes out running backwards, and the faces fold. Max
    /// folds the same (an 18-sided cylinder chamfered 2 on every edge, sides 3.47 wide: 60 of its 644 triangles turned
    /// in; 2026-12-08), so the mesh is built as Max builds it and this only says why.
    fn crosses(&self, mesh: &Mesh, selected: &HashSet<(u32, u32)>) -> bool {
        mesh.polygons.iter().any(|p| {
            let n = p.len();
            let chosen: Vec<bool> = (0..n).map(|k| selected.contains(&key(p[k], p[(k + 1) % n]))).collect();
            if n < 3 || !chosen.iter().any(|&c| c) {
                return false;
            }
            let at = |k: usize| mesh.positions[p[k % n] as usize];
            let mut normal = [0.0f32; 3];
            for k in 0..n {
                let (a, b) = (at(k), at(k + 1));
                normal = [normal[0] + (a[1] - b[1]) * (a[2] + b[2]), normal[1] + (a[2] - b[2]) * (a[0] + b[0]), normal[2] + (a[0] - b[0]) * (a[1] + b[1])];
            }
            let normal = unit(normal);
            let side = |k: usize| unit(sub(at(k + 1), at(k)));
            // Side k's inward normal, in the polygon's plane.
            let inward = |k: usize| cross(normal, side(k));
            // Where corner k goes: `amount` in from each chosen side beside it (none from an unchosen one).
            let moved = |k: usize| -> [f32; 3] {
                let (before, after) = ((k + n - 1) % n, k);
                let (wanted_before, wanted_after) = (
                    if chosen[before] { self.amount_of(p[k], p[(k + n - 1) % n]) } else { 0.0 },
                    if chosen[after] { self.amount_of(p[k], p[(k + 1) % n]) } else { 0.0 },
                );
                let (e1, m) = (side(after), inward(after));
                let mb = inward(before);
                let along = dot(e1, mb);
                let y = wanted_after;
                let x = if along.abs() > 1e-6 { (wanted_before - y * dot(m, mb)) / along } else { 0.0 };
                let c = at(k);
                [0, 1, 2].map(|i| c[i] + x * e1[i] + y * m[i])
            };
            (0..n).any(|k| {
                let old = sub(at(k + 1), at(k));
                let new = sub(moved((k + 1) % n), moved(k));
                dot(old, new) < 0.0
            })
        })
    }
}

#[cfg(feature = "json")]
impl Chamfer {
    pub fn from_json(s: &params::Settings) -> Self {
        Chamfer {
            edges: s
                .value
                .get("edges")
                .and_then(serde_json::Value::as_array)
                .map(|list| list.iter().filter_map(|e| Some([e.get(0)?.as_u64()? as u32, e.get(1)?.as_u64()? as u32])).collect()),
            amount: s.number("amount"),
            segments: s.count("segments"),
            mitering: s.choice("mitering"),
            depth: s.number("depth"),
            open: s.flag("open"),
            limit: (s.flag("useMinAngle") || s.flag("useMaxAngle"))
                .then(|| (s.flag("useMinAngle").then(|| s.angle("minAngle")), s.flag("useMaxAngle").then(|| s.angle("maxAngle")))),
            limit_effect: s.flag("limitEffect"),
            smooth: s.flag("smooth").then(|| s.angle("smoothThreshold")),
            poly_curve: false,
            material: s.flag("setMaterial").then(|| (s.number("materialId").max(1.0) as u16) - 1),
            unbuilt: None,
            amounts: None,
            smart: false,
            kept: None,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "chamfer", "edges": self.edges, "amount": self.amount, "segments": self.segments, "mitering": MITERING[self.mitering], "depth": self.depth, "open": self.open,
            "limitEffect": self.limit_effect, "useMinAngle": self.limit.is_some_and(|l| l.0.is_some()), "minAngle": self.limit.and_then(|l| l.0).unwrap_or(20f32.to_radians()).to_degrees(),
            "useMaxAngle": self.limit.is_some_and(|l| l.1.is_some()), "maxAngle": self.limit.and_then(|l| l.1).unwrap_or(90f32.to_radians()).to_degrees(),
            "smooth": self.smooth.is_some(), "smoothThreshold": self.smooth.unwrap_or(30f32.to_radians()).to_degrees(),
            "setMaterial": self.material.is_some(), "materialId": self.material.map_or(1, |m| u32::from(m) + 1),
        })
    }
}
