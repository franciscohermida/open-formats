//! What Editable Spline does to a shape: refine, weld, delete, reverse, close, outline, fillet,
//! chamfer, attach and detach, mirror, Booleans, and the extrude Shift+drag gives segments and
//! vertices. Evidence: spline operations run in Max 2027, for everything MAXScript can run; Shift+drag and the
//! Boolean buttons are mouse tools, so they follow Max's documentation and are not checked against it.

use open_formats_polystrata as polystrata;

use super::fill::signed_area;
use super::{Interpolation, Knot, KnotKind, Shape, Spline, bezier, cross, dot, normalize, scale, sub};

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

impl Spline {
    /// The number of segments.
    pub fn segments(&self) -> usize {
        match (self.knots.len(), self.closed) {
            (0, _) => 0,
            (n, true) => n,
            (n, false) => n - 1,
        }
    }

    /// Works out the handles of the knots that do not keep their own, as Max does after any edit.
    /// A Smooth knot's run along the line between its neighbours, a sixth of it each way. A Corner
    /// knot's reach halfway to a neighbour's own handle when that neighbour keeps one (Bézier or
    /// Bézier Corner), else a third of the way to the neighbour. An open spline's ends reach nowhere
    /// on their outer side. (spline-ops-2027: DeleteKnot's first out handle, Closed's closing
    /// segment, MNormalize's smooth knots.)
    pub fn update_handles(&mut self) {
        let n = self.knots.len();
        if n == 0 {
            return;
        }
        let closed = self.closed;
        let neighbour = |k: usize, step: isize| -> Option<usize> {
            let j = k as isize + step;
            if closed { Some(j.rem_euclid(n as isize) as usize) } else { (0..n as isize).contains(&j).then_some(j as usize) }
        };
        for k in 0..n {
            if self.knots[k].kind != KnotKind::Smooth {
                continue;
            }
            if let (Some(p), Some(q)) = (neighbour(k, -1), neighbour(k, 1)) {
                let d = scale(sub(self.knots[q].point, self.knots[p].point), 1.0 / 6.0);
                let at = self.knots[k].point;
                self.knots[k].in_handle = sub(at, d);
                self.knots[k].out_handle = add(at, d);
            }
        }
        let keeps = |kind: KnotKind| matches!(kind, KnotKind::Bezier | KnotKind::BezierCorner);
        for k in 0..n {
            let kind = self.knots[k].kind;
            let at = self.knots[k].point;
            if kind == KnotKind::Corner || (kind == KnotKind::Smooth && (neighbour(k, -1).is_none() || neighbour(k, 1).is_none())) {
                self.knots[k].in_handle = match neighbour(k, -1) {
                    Some(p) if keeps(self.knots[p].kind) || self.knots[p].kind == KnotKind::Smooth => lerp(at, self.knots[p].out_handle, 0.5),
                    Some(p) => lerp(at, self.knots[p].point, 1.0 / 3.0),
                    None => at,
                };
                self.knots[k].out_handle = match neighbour(k, 1) {
                    Some(q) if keeps(self.knots[q].kind) || self.knots[q].kind == KnotKind::Smooth => lerp(at, self.knots[q].in_handle, 0.5),
                    Some(q) => lerp(at, self.knots[q].point, 1.0 / 3.0),
                    None => at,
                };
            }
        }
    }

    /// Segment `s`'s four control points, a line's handles a third along it.
    fn controls(&self, s: usize) -> [[f32; 3]; 4] {
        let (a, b) = (&self.knots[s], &self.knots[(s + 1) % self.knots.len()]);
        if a.line {
            [a.point, lerp(a.point, b.point, 1.0 / 3.0), lerp(a.point, b.point, 2.0 / 3.0), b.point]
        } else {
            [a.point, a.out_handle, b.in_handle, b.point]
        }
    }

    /// Segment `s`'s four control points as stored, a line's too.
    fn stored(&self, s: usize) -> [[f32; 3]; 4] {
        let (a, b) = (&self.knots[s], &self.knots[(s + 1) % self.knots.len()]);
        [a.point, a.out_handle, b.in_handle, b.point]
    }

    /// A new knot on segment `s` at parameter `t`, the curve kept in shape: Bézier, its handles and
    /// its neighbours' cut as de Casteljau cuts them. A straight segment becomes a curve there and
    /// its ends Bézier Corner (RefineCurve, RefineLine, RefineLast).
    pub fn refine(&mut self, s: usize, t: f32) {
        let n = self.knots.len();
        if s >= self.segments() {
            return;
        }
        let e = (s + 1) % n;
        let [p0, p1, p2, p3] = self.controls(s);
        let (p01, p12, p23) = (lerp(p0, p1, t), lerp(p1, p2, t), lerp(p2, p3, t));
        let (p012, p123) = (lerp(p01, p12, t), lerp(p12, p23, t));
        let at = lerp(p012, p123, t);
        let was_line = self.knots[s].line;
        for k in [s, e] {
            let kind = &mut self.knots[k].kind;
            if was_line || matches!(*kind, KnotKind::Corner | KnotKind::Smooth) {
                *kind = KnotKind::BezierCorner;
            }
        }
        self.knots[s].line = false;
        self.knots[s].out_handle = p01;
        self.knots[e].in_handle = p23;
        let knot = Knot { kind: KnotKind::Bezier, line: false, point: at, in_handle: p012, out_handle: p123 };
        self.knots.insert(s + 1, knot);
        self.update_handles();
    }

    /// The spline running the other way, from its last knot (Reversed, ReversedClosed).
    pub fn reverse(&mut self) {
        let n = self.knots.len();
        if n < 2 {
            return;
        }
        let lines: Vec<bool> = self.knots.iter().map(|k| k.line).collect();
        self.knots.reverse();
        for (i, knot) in self.knots.iter_mut().enumerate() {
            std::mem::swap(&mut knot.in_handle, &mut knot.out_handle);
            // New segment i joins old knots n−1−i and n−2−i: old segment n−2−i.
            knot.line = lines[(2 * n - 2 - i) % n];
        }
        self.update_handles();
    }

    /// Makes knot `k` the first of a closed spline (FirstKnot).
    pub fn set_first(&mut self, k: usize) {
        if self.closed && k < self.knots.len() {
            self.knots.rotate_left(k);
        }
    }

    /// Closes it with a straight segment (Closed).
    pub fn close(&mut self) {
        if self.knots.len() >= 2 && !self.closed {
            self.closed = true;
            self.knots.last_mut().unwrap().line = true;
            self.update_handles();
        }
    }

    /// Opens it at its first knot (Opened).
    pub fn open(&mut self) {
        if self.closed {
            self.closed = false;
            self.update_handles();
        }
    }

    /// Removes knot `k`; the segment before it runs on to the next knot (DeleteKnot,
    /// DeleteFirstKnot, DeleteKnotClosed).
    pub fn delete_knot(&mut self, k: usize) {
        if k < self.knots.len() {
            self.knots.remove(k);
            if self.knots.len() < 3 {
                self.closed = false;
            }
            self.update_handles();
        }
    }

    /// `amount` to the left of the direction of travel: each knot where the two sides' offset lines
    /// meet, a straight segment's side along its chord and a curve's along its handle. A curve's
    /// handles scale with its chord (Max's differ by a few percent; the knots are exact).
    fn offset(&self, amount: f32) -> Spline {
        let n = self.knots.len();
        let up = plane_normal(self);
        let closed = self.closed;
        let direction = |s: usize, start: bool| -> Option<[f32; 3]> {
            if s >= self.segments() {
                return None;
            }
            let [a, b, c, d] = self.controls(s);
            let v = if self.knots[s].line {
                sub(d, a)
            } else if start {
                let v = sub(b, a);
                if dot(v, v) > 1e-12 { v } else { sub(d, a) }
            } else {
                let v = sub(d, c);
                if dot(v, v) > 1e-12 { v } else { sub(d, a) }
            };
            Some(normalize(v))
        };
        let moved: Vec<[f32; 3]> = (0..n)
            .map(|k| {
                let at = self.knots[k].point;
                let arriving = if k > 0 {
                    direction(k - 1, false)
                } else if closed {
                    direction(n - 1, false)
                } else {
                    None
                };
                let leaving = direction(k, true);
                let (d1, d2) = match (arriving, leaving) {
                    (Some(a), Some(b)) => (a, b),
                    (Some(a), None) => (a, a),
                    (None, Some(b)) => (b, b),
                    (None, None) => return at,
                };
                let (n1, n2) = (cross(up, d1), cross(up, d2));
                let sum = add(n1, n2);
                let denominator = 1.0 + dot(n1, n2);
                if denominator < 1e-4 { add(at, scale(n1, amount)) } else { add(at, scale(sum, amount / denominator)) }
            })
            .collect();
        let mut out = self.clone();
        let segments = self.segments();
        for k in 0..n {
            let chord_ratio = |s: usize| -> f32 {
                let e = (s + 1) % n;
                let before = length(sub(self.knots[e].point, self.knots[s].point));
                if before > 0.0 { length(sub(moved[e], moved[s])) / before } else { 1.0 }
            };
            let knot = &self.knots[k];
            let before_ratio = if k > 0 {
                chord_ratio(k - 1)
            } else if closed {
                chord_ratio(n - 1)
            } else {
                1.0
            };
            let after_ratio = if k < segments { chord_ratio(k) } else { 1.0 };
            let target = &mut out.knots[k];
            target.point = moved[k];
            target.in_handle = add(moved[k], scale(sub(knot.in_handle, knot.point), before_ratio));
            target.out_handle = add(moved[k], scale(sub(knot.out_handle, knot.point), after_ratio));
            target.line = false;
        }
        out
    }

    /// Length of segment `s`, and the parameter a distance along it from its start.
    fn parameter_at(&self, s: usize, distance: f32) -> f32 {
        let [a, b, c, d] = self.controls(s);
        if self.knots[s].line {
            let total = length(sub(d, a));
            return if total > 0.0 { (distance / total).min(1.0) } else { 0.0 };
        }
        const PIECES: usize = 400;
        let mut last = a;
        let mut sum = 0.0;
        for i in 1..=PIECES {
            let t = i as f32 / PIECES as f32;
            let p = bezier(a, b, c, d, t);
            let step = length(sub(p, last));
            if sum + step >= distance {
                let over = if step > 0.0 { (distance - sum) / step } else { 0.0 };
                return (i as f32 - 1.0 + over) / PIECES as f32;
            }
            sum += step;
            last = p;
        }
        1.0
    }

    fn segment_length(&self, s: usize) -> f32 {
        let [a, b, c, d] = self.controls(s);
        if self.knots[s].line {
            return length(sub(d, a));
        }
        let mut last = a;
        let mut sum = 0.0;
        for i in 1..=400 {
            let p = bezier(a, b, c, d, i as f32 / 400.0);
            sum += length(sub(p, last));
            last = p;
        }
        sum
    }

    /// Whether the spline turns by at least `min_angle` radians at knot `k`, between its handles'
    /// directions (a line's along its chord).
    fn turns_at(&self, k: usize, min_angle: f32) -> bool {
        let n = self.knots.len();
        if !self.closed && (k == 0 || k == n - 1) {
            return false;
        }
        let [_, _, c, d] = self.stored((k + n - 1) % n);
        let [a, b, _, e] = self.stored(k);
        let arriving = if length(sub(d, c)) > 1e-6 { normalize(sub(d, c)) } else { normalize(sub(d, a)) };
        let leaving = if length(sub(b, a)) > 1e-6 { normalize(sub(b, a)) } else { normalize(sub(e, a)) };
        dot(arriving, leaving).clamp(-1.0, 1.0).acos() >= min_angle - 1e-4
    }
}

fn plane_normal(spline: &Spline) -> [f32; 3] {
    let points: Vec<[f32; 3]> = spline.knots.iter().map(|k| k.point).collect();
    let mut sum = [0.0f32; 3];
    let n = points.len();
    for k in 0..n {
        let (a, b) = (points[k], points[(k + 1) % n]);
        sum = add(sum, cross(a, b));
    }
    if dot(sum, sum) > 1e-8 { normalize(sum) } else { [0.0, 0.0, 1.0] }
}

/// A knot in a shape: which spline, which knot (or segment).
pub type Pick = (usize, usize);

fn picks_of(selection: &[Pick], spline: usize) -> Vec<usize> {
    let mut list: Vec<usize> = selection.iter().filter(|p| p.0 == spline).map(|p| p.1).collect();
    list.sort_unstable();
    list.dedup();
    list
}

/// An Outline (MAXScript's applyOffset) of one spline: a closed spline gains a second one
/// `amount` to the left of its direction; an open one closes, running back along the offset
/// (OffsetOpen, OffsetClosed, OffsetInward).
pub fn outline(shape: &mut Shape, spline: usize, amount: f32) {
    let Some(source) = shape.splines.get(spline).cloned() else { return };
    let mut offset = source.offset(amount);
    if source.closed {
        shape.splines.insert(spline + 1, offset);
    } else {
        offset.reverse();
        // Reversing recalculates corners from where the knots were: make them keep what is set.
        let target = &mut shape.splines[spline];
        for k in &mut target.knots {
            if k.kind == KnotKind::Corner {
                k.kind = KnotKind::BezierCorner;
            }
            k.line = false;
        }
        for k in &mut offset.knots {
            if k.kind == KnotKind::Corner {
                k.kind = KnotKind::BezierCorner;
            }
            k.line = false;
        }
        target.knots.extend(offset.knots);
        target.closed = true;
    }
}

/// Welds the selected knots within `threshold`: neighbours on a spline become one at their middle;
/// a spline's two ends close it; ends of two open splines join them, in the order given, taking
/// Bézier Corner with each side's handle moved with it (WeldEnds, WeldClose, WeldRun).
pub fn weld(shape: &mut Shape, selection: &[Pick], threshold: f32) {
    // Between splines: an end of one and an end of another.
    'join: loop {
        for a in 0..shape.splines.len() {
            for b in 0..shape.splines.len() {
                if a == b || shape.splines[a].closed || shape.splines[b].closed || shape.splines[a].knots.is_empty() || shape.splines[b].knots.is_empty() {
                    continue;
                }
                let (last_a, last_b) = (shape.splines[a].knots.len() - 1, shape.splines[b].knots.len() - 1);
                let picked = |s: usize, k: usize| selection.contains(&(s, k));
                if !(picked(a, last_a) && picked(b, 0)) && !(picked(a, last_a) && picked(b, last_b)) {
                    continue;
                }
                let joins_first = picked(b, 0) && length(sub(shape.splines[a].knots[last_a].point, shape.splines[b].knots[0].point)) <= threshold;
                let joins_last = picked(b, last_b) && length(sub(shape.splines[a].knots[last_a].point, shape.splines[b].knots[last_b].point)) <= threshold;
                if !joins_first && !joins_last {
                    continue;
                }
                let mut second = shape.splines[b].clone();
                if !joins_first {
                    second.reverse();
                }
                let first_of_second = second.knots.remove(0);
                let target = &mut shape.splines[a];
                let end = target.knots.last_mut().unwrap();
                let middle = lerp(end.point, first_of_second.point, 0.5);
                let (from_a, from_b) = (sub(middle, end.point), sub(middle, first_of_second.point));
                end.kind = KnotKind::BezierCorner;
                end.line = first_of_second.line;
                end.in_handle = add(end.in_handle, from_a);
                end.out_handle = add(first_of_second.out_handle, from_b);
                end.point = middle;
                target.knots.extend(second.knots);
                target.update_handles();
                shape.splines.remove(b);
                continue 'join;
            }
        }
        break;
    }
    // Within each spline.
    for (s, spline) in shape.splines.iter_mut().enumerate() {
        let picks = picks_of(selection, s);
        let n = spline.knots.len();
        if n < 2 || picks.len() < 2 {
            continue;
        }
        // Its two ends close it, whatever the numbers after a join: only for a spline that was not joined.
        if !spline.closed && picks.contains(&0) && picks.contains(&(n - 1)) && length(sub(spline.knots[0].point, spline.knots[n - 1].point)) <= threshold {
            let last = spline.knots.pop().unwrap();
            let first = &mut spline.knots[0];
            first.point = lerp(first.point, last.point, 0.5);
            first.in_handle = add(first.point, sub(last.in_handle, last.point));
            spline.closed = true;
            spline.update_handles();
            continue;
        }
        // Every picked pair of neighbours within the threshold, the one welded staying picked, from the last pair back as
        // Max goes: knots at 0, 1 and 2 under 1.5 end at 0.75, 1 and 2 first (weld-run, Max 2027, 2026-12-11; only the
        // first pair was welded). A closed spline's seam first, into its first knot.
        let mut picked: Vec<bool> = (0..n).map(|k| picks.contains(&k)).collect();
        if spline.closed && n > 2 && picked[0] && picked[n - 1] && length(sub(spline.knots[0].point, spline.knots[n - 1].point)) <= threshold {
            let last = spline.knots.pop().unwrap();
            picked.pop();
            let first = &mut spline.knots[0];
            let middle = lerp(first.point, last.point, 0.5);
            first.out_handle = add(first.out_handle, sub(middle, first.point));
            first.in_handle = add(last.in_handle, sub(middle, last.point));
            first.point = middle;
        }
        for k in (0..spline.knots.len().saturating_sub(1)).rev() {
            if spline.closed && spline.knots.len() <= 2 {
                break;
            }
            let (p, q) = (spline.knots[k].point, spline.knots[k + 1].point);
            if picked[k] && picked[k + 1] && length(sub(p, q)) <= threshold {
                let middle = lerp(p, q, 0.5);
                let next = spline.knots.remove(k + 1);
                picked.remove(k + 1);
                let knot = &mut spline.knots[k];
                knot.in_handle = add(knot.in_handle, sub(middle, p));
                knot.out_handle = add(next.out_handle, sub(middle, q));
                knot.line = next.line;
                knot.point = middle;
            }
        }
        spline.update_handles();
    }
}

/// Moves the selected knots to their middle, joining nothing (Max's Fuse).
pub fn fuse(shape: &mut Shape, selection: &[Pick]) {
    let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
    for &(s, k) in selection {
        if let Some(knot) = shape.splines.get(s).and_then(|sp| sp.knots.get(k)) {
            sum = add(sum, knot.point);
            count += 1.0;
        }
    }
    if count == 0.0 {
        return;
    }
    let middle = scale(sum, 1.0 / count);
    for &(s, k) in selection {
        if let Some(knot) = shape.splines.get_mut(s).and_then(|sp| sp.knots.get_mut(k)) {
            let d = sub(middle, knot.point);
            knot.point = middle;
            knot.in_handle = add(knot.in_handle, d);
            knot.out_handle = add(knot.out_handle, d);
        }
    }
}

/// Collapses the selected knots into one wherever the shape lets them, as Edit Poly's Collapse does a mesh's vertices:
/// they go to their middle
/// ([`fuse`]), then neighbours on a spline become one, across a closed spline's seam too, a spline's two ends close it,
/// and ends of two open splines join them ([`weld`]'s rules, run until nothing more joins). Knots that can't join (inside
/// two different splines) stay, at the middle.
pub fn collapse(shape: &mut Shape, selection: &[Pick]) {
    let Some(&(s, k)) = selection.iter().find(|&&(s, k)| shape.splines.get(s).is_some_and(|sp| k < sp.knots.len())) else {
        return;
    };
    fuse(shape, selection);
    let middle = shape.splines[s].knots[k].point;
    // Fuse put each at the same point, bit for bit: anything this near is one of them.
    const NEAR: f32 = 1e-5;
    let at_middle = |shape: &Shape| -> Vec<Pick> {
        let mut picks = Vec::new();
        for (s, spline) in shape.splines.iter().enumerate() {
            for (k, knot) in spline.knots.iter().enumerate() {
                if length(sub(knot.point, middle)) <= NEAR {
                    picks.push((s, k));
                }
            }
        }
        picks
    };
    loop {
        let count: usize = shape.splines.iter().map(|sp| sp.knots.len()).sum();
        // Weld takes every pair and a closed spline's seam; again for what a join between splines brings together.
        weld(shape, &at_middle(shape), NEAR);
        if shape.splines.iter().map(|sp| sp.knots.len()).sum::<usize>() == count {
            break;
        }
    }
}

/// How [`corners`] cuts: as the Spline Chamfer modifier's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corners {
    /// How far along each side the corner is cut; with `radius`, the radius of a circular corner.
    pub amount: f32,
    /// How round: 0 straight, 0.5 Max's fillet, 1 past it.
    pub depth: f32,
    /// `amount` is a radius, so the cut grows with how sharp the corner is.
    pub radius: bool,
    /// Corners turning less than this (radians) stay.
    pub min_angle: f32,
}

/// The handle length of a corner cut `distance` along its sides, at depth 0.5 (MChamfer: 1.657 for 3).
const CORNER_HANDLE: f32 = 0.5523;

/// Cuts corners of one spline, each replaced by two Bézier Corner knots `amount` along its sides,
/// joined by a curve as round as `depth` says: Spline Chamfer, Edit Spline's Fillet (depth 0.5) and
/// Chamfer (depth 0). `pick` chooses the knots. Each side's new knot is cut from the curve by de
/// Casteljau at that distance; a side cut only at its far end leaves its near handle alone, as Max
/// does (MChamfer's (20, 0)).
#[allow(clippy::needless_range_loop, clippy::type_complexity)]
pub fn corners(spline: &mut Spline, settings: Corners, pick: impl Fn(usize) -> bool) {
    let n = spline.knots.len();
    if n < 2 {
        return;
    }
    let segments = spline.segments();
    let cut: Vec<f32> = (0..n)
        .map(|k| {
            if !pick(k) || !spline.turns_at(k, settings.min_angle) {
                return 0.0;
            }
            if !settings.radius {
                return settings.amount;
            }
            let [_, _, c, d] = spline.controls((k + n - 1) % n);
            let [a, b, _, _] = spline.controls(k);
            let (arriving, leaving) = (normalize(sub(d, c)), normalize(sub(b, a)));
            settings.amount * (dot(arriving, leaving).clamp(-1.0, 1.0).acos() / 2.0).tan()
        })
        .collect();
    if cut.iter().all(|&c| c <= 0.0) {
        return;
    }
    let mut knots: Vec<Knot> = Vec::new();
    // Walking segments: for each, what remains of it after its ends are cut.
    let mut pieces: Vec<(Option<Knot>, Option<Knot>, [f32; 3], [f32; 3], bool)> = Vec::new();
    for s in 0..segments {
        let e = (s + 1) % n;
        let total = spline.segment_length(s);
        let [mut p0, mut p1, mut p2, p3] = spline.stored(s);
        let line = spline.knots[s].line;
        let chord = (p0, p3);
        let mut start_knot = None;
        let mut end_knot = None;
        if cut[s] > 0.0 {
            let t = spline.parameter_at(s, cut[s]);
            let (p01, p12, p23) = (lerp(p0, p1, t), lerp(p1, p2, t), lerp(p2, p3, t));
            let (p012, p123) = (lerp(p01, p12, t), lerp(p12, p23, t));
            let at = if line { lerp(chord.0, chord.1, t) } else { lerp(p012, p123, t) };
            p0 = at;
            p1 = p123;
            p2 = p23;
            start_knot = Some(at);
        }
        if cut[e] > 0.0 {
            let remaining = if cut[s] > 0.0 { (total - cut[s]).max(1e-6) } else { total };
            let t = if line {
                1.0 - cut[e] / remaining
            } else {
                // Along the part that is left, from its start.
                let mut trial = Spline { closed: false, knots: vec![spline.knots[s], spline.knots[e]] };
                trial.knots[0].point = p0;
                trial.knots[0].out_handle = p1;
                trial.knots[1].in_handle = p2;
                trial.knots[0].line = false;
                trial.parameter_at(0, (remaining - cut[e]).max(0.0))
            };
            let (p01, p12, p23) = (lerp(p0, p1, t), lerp(p1, p2, t), lerp(p2, p3, t));
            let (p012, p123) = (lerp(p01, p12, t), lerp(p12, p23, t));
            let at = if line { lerp(p0, p3, t) } else { lerp(p012, p123, t) };
            if cut[s] > 0.0 {
                p1 = p01;
            }
            p2 = p012;
            end_knot = Some(at);
        }
        let make = |at: [f32; 3]| Knot { kind: KnotKind::BezierCorner, line: false, point: at, in_handle: at, out_handle: at };
        pieces.push((start_knot.map(make), end_knot.map(make), p1, p2, line && cut[s] <= 0.0 && cut[e] <= 0.0));
    }
    // Knots in order: for each original knot, itself or its two cuts.
    for k in 0..n {
        let previous = if k > 0 {
            Some(k - 1)
        } else if spline.closed {
            Some(segments - 1)
        } else {
            None
        };
        let next = (k < segments).then_some(k);
        if cut[k] > 0.0 {
            let d = if settings.radius { cut[k] } else { settings.amount };
            let reach = d * CORNER_HANDLE * settings.depth * 2.0;
            let reach = if settings.radius { d * CORNER_HANDLE } else { reach };
            if let Some(p) = previous {
                let piece = &pieces[p];
                let mut knot = piece.1.unwrap();
                knot.in_handle = piece.3;
                let forward = normalize(sub(knot.point, knot.in_handle));
                knot.out_handle = add(knot.point, scale(forward, reach));
                knots.push(knot);
            }
            if let Some(q) = next {
                let piece = &pieces[q];
                let mut knot = piece.0.unwrap();
                knot.out_handle = piece.2;
                let backward = normalize(sub(knot.point, knot.out_handle));
                knot.in_handle = add(knot.point, scale(backward, reach));
                knots.push(knot);
            }
        } else {
            let mut knot = spline.knots[k];
            if let Some(p) = previous {
                knot.in_handle = pieces[p].3;
            }
            if let Some(q) = next {
                knot.out_handle = pieces[q].2;
                knot.line = pieces[q].4;
            }
            knots.push(knot);
        }
    }
    // A closed spline whose first knot was cut lists its two knots first and last the other way:
    // Max starts with the side arriving at it (MChamfer's (0, 3)), which is what the loop above does.
    spline.knots = knots;
    spline.update_handles();
}

/// Divides segment `s` into `count + 1` even pieces in parameter (Max's Divide).
pub fn divide(spline: &mut Spline, s: usize, count: usize) {
    for k in 0..count {
        let t = 1.0 / (count - k + 1) as f32;
        spline.refine(s + k, t);
    }
}

/// Normalize Spline: knots every `distance` along each spline from its first, Smooth (MNormalize).
pub fn normalize_spline(shape: &mut Shape, distance: f32) {
    let distance = distance.max(1e-3);
    for spline in &mut shape.splines {
        let segments = spline.segments();
        let total: f32 = (0..segments).map(|s| spline.segment_length(s)).sum();
        let count = (total / distance).floor() as usize;
        if count < 2 {
            continue;
        }
        let mut points = Vec::with_capacity(count + 1);
        for i in 0..count + usize::from(!spline.closed) {
            let mut wanted = distance * i as f32;
            let mut s = 0;
            while s + 1 < segments && wanted > spline.segment_length(s) {
                wanted -= spline.segment_length(s);
                s += 1;
            }
            let [a, b, c, d] = spline.controls(s);
            let t = spline.parameter_at(s, wanted);
            points.push(bezier(a, b, c, d, t));
        }
        spline.knots = points.into_iter().map(|p| Knot { kind: KnotKind::Smooth, line: false, point: p, in_handle: p, out_handle: p }).collect();
        spline.update_handles();
    }
}

/// Spline Mirror: the splines with their mirror across the plane square to `axis` (0, 1, 2) through
/// the origin, knots on the plane joined (MMirror, 6 knots from 4 and the two on the plane shared).
/// Spline Mirror's settings (settings-2027).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mirroring {
    pub axis: usize,
    /// Keeps the negative side instead of the positive.
    pub flip: bool,
    /// Cuts at the plane and keeps one side.
    pub slice: bool,
    /// Joins each open piece to its mirror image.
    pub weld: bool,
    /// How close an end and its image must be to become one knot.
    pub threshold: f32,
}

impl Mirroring {
    pub fn across(axis: usize) -> Self {
        Mirroring { axis, flip: false, slice: true, weld: true, threshold: 10.0 }
    }
}

/// Knots where a spline crosses the plane at `axis` = 0, its curves cut as de Casteljau cuts them.
fn cut_at_plane(spline: &Spline, axis: usize) -> Spline {
    let mut cut = spline.clone();
    for s in (0..spline.segments()).rev() {
        let controls = spline.controls(s);
        let value = |t: f32| {
            let u = 1.0 - t;
            u * u * u * controls[0][axis] + 3.0 * u * u * t * controls[1][axis] + 3.0 * u * t * t * controls[2][axis] + t * t * t * controls[3][axis]
        };
        const STEPS: usize = 32;
        let mut crossings = Vec::new();
        // Off the even fractions, so a crossing at a segment's middle is not taken for one at a sample.
        let sample = |k: usize| {
            if k == 0 {
                0.0
            } else if k == STEPS {
                1.0
            } else {
                (k as f32 - 0.363) / STEPS as f32
            }
        };
        for k in 0..STEPS {
            let (mut low, mut high) = (sample(k), sample(k + 1));
            let start = value(low);
            if start.abs() <= 1e-5 || value(high).abs() <= 1e-5 || start * value(high) > 0.0 {
                continue;
            }
            for _ in 0..30 {
                let middle = (low + high) / 2.0;
                if value(middle) * start > 0.0 {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            crossings.push((low + high) / 2.0);
        }
        // In turn along the segment, each cut leaving the rest of it to be cut again.
        let n = cut.knots.len();
        let line = spline.knots[s].line;
        let mut rest = controls;
        let (mut after, mut scale) = (Vec::new(), 1.0);
        for &t in &crossings {
            let local = (t - (1.0 - scale)) / scale;
            let [a, b, c, d] = rest;
            let (p01, p12, p23) = (lerp(a, b, local), lerp(b, c, local), lerp(c, d, local));
            let (p012, p123) = (lerp(p01, p12, local), lerp(p12, p23, local));
            let mut at = lerp(p012, p123, local);
            at[axis] = 0.0;
            after.push((p01, p012, at, p123));
            rest = [at, p123, p23, d];
            scale *= 1.0 - local;
        }
        if after.is_empty() {
            continue;
        }
        let end = rest[2];
        let mut knots = Vec::with_capacity(after.len());
        for (i, &(out_before, in_here, at, out_here)) in after.iter().enumerate() {
            if i == 0 {
                if !line {
                    cut.knots[s].out_handle = out_before;
                }
            } else if !line {
                let previous: &mut Knot = knots.last_mut().unwrap();
                previous.out_handle = out_before;
            }
            knots.push(Knot { kind: KnotKind::BezierCorner, line, point: at, in_handle: in_here, out_handle: out_here });
        }
        if !line {
            cut.knots[(s + 1) % n].in_handle = end;
        }
        for (i, knot) in knots.into_iter().enumerate() {
            cut.knots.insert(s + 1 + i, knot);
        }
    }
    cut
}

/// Each stretch of a spline on the kept side, from one point on the plane to the next or to its end.
fn on_kept_side(spline: &Spline, axis: usize, sign: f32) -> Vec<Spline> {
    const NEAR: f32 = 1e-4;
    let n = spline.knots.len();
    let side = |k: usize| sign * spline.knots[k % n].point[axis];
    let walk = |start: usize, mut knots: Vec<Knot>| {
        let mut k = start;
        loop {
            k += 1;
            if !spline.closed && k >= n {
                break;
            }
            knots.push(spline.knots[k % n]);
            if side(k) <= NEAR || k >= start + n {
                break;
            }
        }
        Spline { closed: false, knots }
    };
    let mut pieces = Vec::new();
    if !spline.closed && side(0) > NEAR {
        pieces.push(walk(0, vec![spline.knots[0]]));
    }
    for k in 0..spline.segments() {
        if side(k) <= NEAR && side(k + 1) > NEAR {
            pieces.push(walk(k, vec![spline.knots[k]]));
        }
    }
    pieces
}

/// Spline Mirror (settings-2027, spline-ops-2027). With Slice each spline is cut at the plane and only the
/// kept side stays; a closed spline wholly on it stays closed, with its image beside it. An open piece with
/// Weld runs on into its image reversed and closes, ends within `threshold` of their images becoming one
/// knot, even when the ends left over are far apart; without Weld, the image is a second spline running
/// the same way. Without Slice a closed spline and its image stay two whatever the settings.
pub fn mirror(shape: &mut Shape, settings: &Mirroring) {
    let Mirroring { axis, flip, slice, weld, threshold } = *settings;
    let sign = if flip { -1.0 } else { 1.0 };
    let flip_point = |p: [f32; 3]| {
        let mut q = p;
        q[axis] = -q[axis];
        q
    };
    let image = |spline: &Spline| {
        let mut out = spline.clone();
        for knot in &mut out.knots {
            knot.point = flip_point(knot.point);
            knot.in_handle = flip_point(knot.in_handle);
            knot.out_handle = flip_point(knot.out_handle);
        }
        out
    };
    let mut result = Vec::with_capacity(shape.splines.len() * 2);
    for spline in &shape.splines {
        let cut = if slice { cut_at_plane(spline, axis) } else { spline.clone() };
        let side = |k: &Knot| sign * k.point[axis];
        let whole = !slice || (cut.closed && cut.knots.iter().all(|k| side(k) > 1e-4));
        if whole && cut.closed {
            result.push(cut.clone());
            result.push(image(&cut));
            continue;
        }
        let pieces = if whole { vec![cut] } else { on_kept_side(&cut, axis, sign) };
        for mut piece in pieces {
            if slice {
                let last = piece.knots.len() - 1;
                piece.knots[0].kind = KnotKind::BezierCorner;
                piece.knots[last].kind = KnotKind::BezierCorner;
            }
            if !weld {
                piece.update_handles();
                // An open end has no handle outward.
                let last = piece.knots.len() - 1;
                piece.knots[0].in_handle = piece.knots[0].point;
                piece.knots[last].out_handle = piece.knots[last].point;
                let copy = image(&piece);
                result.push(piece);
                result.push(copy);
                continue;
            }
            let mut turned = image(&piece);
            let line_ends = piece.knots.iter().map(|k| k.line).collect::<Vec<_>>();
            let lines: Vec<bool> = (0..turned.knots.len()).map(|i| i + 1 < line_ends.len() && line_ends[line_ends.len() - 2 - i]).collect();
            turned.knots.reverse();
            for (i, knot) in turned.knots.iter_mut().enumerate() {
                std::mem::swap(&mut knot.in_handle, &mut knot.out_handle);
                knot.line = lines[i];
            }
            let close_to = |a: &Knot, b: &Knot| {
                let d = sub(a.point, b.point);
                dot(d, d).sqrt() <= threshold
            };
            let mut knots = piece.knots;
            let joined = close_to(&knots[knots.len() - 1], &turned.knots[0]);
            let closes = close_to(&knots[0], &turned.knots[turned.knots.len() - 1]);
            let last = knots.len() - 1;
            knots[last].line = !joined || turned.knots[0].line;
            if joined {
                knots[last].point[axis] = 0.0;
                knots[last].out_handle = flip_point(knots[last].in_handle);
                knots[last].kind = KnotKind::BezierCorner;
                turned.knots.remove(0);
            }
            if closes {
                turned.knots.pop();
                knots[0].point[axis] = 0.0;
                knots[0].in_handle = flip_point(knots[0].out_handle);
                knots[0].kind = KnotKind::BezierCorner;
            }
            if let Some(end) = turned.knots.last_mut() {
                end.line = !closes;
            }
            knots.extend(turned.knots);
            let mut made = Spline { closed: true, knots };
            made.update_handles();
            result.push(made);
        }
    }
    shape.splines = result;
}

/// Which side of a Boolean, as Editable Spline's three buttons name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplineBoolean {
    Union,
    Subtract,
    Intersect,
}

/// A plane to flatten a spline in: an origin and axes, the normal the third.
#[derive(Clone, Copy)]
struct Plane {
    origin: [f32; 3],
    x: [f32; 3],
    y: [f32; 3],
    z: [f32; 3],
}

impl Plane {
    fn of(spline: &Spline) -> Plane {
        let z = plane_normal(spline);
        let reference = if z[2].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
        let x = if z[2].abs() > 0.9 { normalize(sub(reference, scale(z, dot(reference, z)))) } else { normalize(cross(reference, z)) };
        let y = cross(z, x);
        Plane { origin: spline.knots.first().map_or([0.0; 3], |k| k.point), x, y, z }
    }
    fn to_2d(self, p: [f32; 3]) -> [f64; 2] {
        let d = sub(p, self.origin);
        [f64::from(dot(d, self.x)), f64::from(dot(d, self.y))]
    }
    fn to_3d(self, p: [f64; 2]) -> [f32; 3] {
        add(self.origin, add(scale(self.x, p[0] as f32), scale(self.y, p[1] as f32)))
    }
}

fn loop_2d(spline: &Spline, plane: &Plane, interpolation: Interpolation) -> Vec<[f64; 2]> {
    let mut points: Vec<[f64; 2]> = spline.points(interpolation).into_iter().map(|p| plane.to_2d(p)).collect();
    // The kernel keeps what is inside by winding: every input anticlockwise.
    let area: f64 = (0..points.len())
        .map(|k| {
            let (a, b) = (points[k], points[(k + 1) % points.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    if area < 0.0 {
        points.reverse();
    }
    points
}

fn splines_from(result: &polystrata::KernelResult, plane: &Plane) -> Vec<Spline> {
    let mut out = Vec::new();
    for polygon in &result.polygons {
        for points in std::iter::once(&polygon.outer).chain(&polygon.holes) {
            if points.len() < 3 {
                continue;
            }
            let knots = points
                .iter()
                .map(|p| {
                    let at = plane.to_3d([p.x, p.y]);
                    Knot { kind: KnotKind::Corner, line: true, point: at, in_handle: at, out_handle: at }
                })
                .collect();
            let mut spline = Spline { closed: true, knots };
            spline.update_handles();
            out.push(spline);
        }
    }
    out
}

fn run_boolean(a: Vec<[f64; 2]>, b: Vec<[f64; 2]>, operation: SplineBoolean) -> polystrata::KernelResult {
    let options = polystrata::KernelOptions::default();
    match operation {
        SplineBoolean::Union => polystrata::union(&a, &b, options),
        SplineBoolean::Subtract => polystrata::difference(&a, &b, options),
        SplineBoolean::Intersect => polystrata::intersect(&a, &b, options),
    }
}

/// Editable Spline's Boolean: spline `a` combined with spline `b`, both closed and in one plane. `a`
/// and `b` give way to the result. Curved parts come back as straight pieces at the shape's steps.
pub fn boolean(shape: &mut Shape, a: usize, b: usize, operation: SplineBoolean) -> Result<(), String> {
    let (first, second) = (shape.splines.get(a).ok_or("no first spline")?, shape.splines.get(b).ok_or("no second spline")?);
    if !first.closed || !second.closed {
        return Err("a Boolean takes two closed splines".into());
    }
    if a == b {
        return Err("a Boolean takes two different splines".into());
    }
    let plane = Plane::of(first);
    for k in &second.knots {
        if dot(sub(k.point, plane.origin), plane.z).abs() > 1e-3 * (1.0 + length(sub(k.point, plane.origin))) {
            return Err("a Boolean takes two splines in one plane".into());
        }
    }
    let result = run_boolean(loop_2d(first, &plane, shape.interpolation), loop_2d(second, &plane, shape.interpolation), operation);
    let made = splines_from(&result, &plane);
    let (low, high) = (a.min(b), a.max(b));
    shape.splines.remove(high);
    shape.splines.remove(low);
    let at = low.min(shape.splines.len());
    for (k, spline) in made.into_iter().enumerate() {
        shape.splines.insert(at + k, spline);
    }
    Ok(())
}

/// Runs of consecutive selected segments in a spline, as (first segment, count). A closed spline's
/// run may wrap past its last segment.
fn runs(spline: &Spline, picked: &[usize]) -> Vec<(usize, usize)> {
    let segments = spline.segments();
    let on: Vec<bool> = (0..segments).map(|s| picked.contains(&s)).collect();
    if segments == 0 || on.iter().all(|&v| v) {
        return if segments == 0 { Vec::new() } else { vec![(0, segments)] };
    }
    // A run wrapping round the first knot starts in the last ones and takes the first ones with it.
    let wraps = spline.closed && on[0] && on[segments - 1];
    let tail = if wraps { on.iter().take_while(|&&v| v).count() } else { 0 };
    let mut out = Vec::new();
    let mut s = tail;
    while s < segments {
        if on[s] {
            let mut count = 0;
            while s + count < segments && on[s + count] {
                count += 1;
            }
            if wraps && s + count == segments {
                out.insert(0, (s, count + tail));
            } else {
                out.push((s, count));
            }
            s += count;
        } else {
            s += 1;
        }
    }
    out
}

/// A copy of knots `first..=first + count` (wrapping) moved by `transform`, open.
fn copied_run(spline: &Spline, first: usize, count: usize, transform: &impl Fn([f32; 3]) -> [f32; 3]) -> Vec<Knot> {
    let n = spline.knots.len();
    (0..=count)
        .map(|i| {
            let mut knot = spline.knots[(first + i) % n];
            knot.point = transform(knot.point);
            knot.in_handle = transform(knot.in_handle);
            knot.out_handle = transform(knot.out_handle);
            if knot.kind == KnotKind::Corner {
                knot.kind = KnotKind::BezierCorner;
            }
            knot
        })
        .collect()
}

/// Shift+drag on segments: each run moves by `transform` and two straight segments join it to where
/// it left, the rest of the spline staying. A run of a whole closed spline gives an Outline-like
/// copy instead, without connecting.
pub fn extrude_segments(shape: &mut Shape, selection: &[Pick], transform: impl Fn([f32; 3]) -> [f32; 3]) {
    for s in (0..shape.splines.len()).rev() {
        let picked = picks_of(selection, s);
        if picked.is_empty() {
            continue;
        }
        let list = runs(&shape.splines[s], &picked);
        if list.len() == 1 && list[0].1 == shape.splines[s].segments() && shape.splines[s].closed {
            let knots = copied_run(&shape.splines[s], 0, shape.splines[s].knots.len() - 1, &transform);
            shape.splines.insert(s + 1, Spline { closed: true, knots });
            continue;
        }
        // Last knots first, so an earlier run's numbers still hold; a wrapping run comes last and has its first
        // knot moved up by what the others added.
        let original = shape.splines[s].segments();
        let mut grown = 0;
        for &(first, count) in list.iter().rev() {
            let spline = &mut shape.splines[s];
            let n = spline.knots.len();
            let first = if first + count > original { first + grown } else { first };
            let moved = copied_run(spline, first, count, &transform);
            let last = (first + count) % n;
            // Knots inside the run go: the moved copy stands in for them.
            let mut kept: Vec<Knot> = Vec::with_capacity(n + 2);
            for k in 0..n {
                let inside = (1..count).any(|i| (first + i) % n == k);
                if inside {
                    continue;
                }
                let mut knot = spline.knots[k];
                if k == first {
                    knot.line = true;
                    knot.kind = if knot.kind == KnotKind::Smooth { KnotKind::Corner } else { knot.kind };
                    kept.push(knot);
                    let mut copy = moved.clone();
                    for (i, m) in copy.iter_mut().enumerate() {
                        if i < count {
                            // Each segment of the run keeps its shape and whether it was straight.
                            m.line = spline.knots[(first + i) % n].line;
                        } else {
                            m.line = true;
                        }
                    }
                    kept.extend(copy);
                    continue;
                }
                if k == last {
                    knot.kind = if knot.kind == KnotKind::Smooth { KnotKind::Corner } else { knot.kind };
                }
                kept.push(knot);
            }
            // When the run started past the last knot in wrapping, the order above still follows the spline.
            grown += kept.len() - n;
            spline.knots = kept;
            spline.update_handles();
        }
    }
}

/// Shift+drag on knots: an end of an open spline runs on to the moved copy; any other knot grows a
/// new two-knot spline from where it was.
pub fn extrude_knots(shape: &mut Shape, selection: &[Pick], transform: impl Fn([f32; 3]) -> [f32; 3]) {
    let mut branches = Vec::new();
    for s in 0..shape.splines.len() {
        let mut picked = picks_of(selection, s);
        picked.sort_unstable();
        for &k in picked.iter().rev() {
            let spline = &mut shape.splines[s];
            let n = spline.knots.len();
            if k >= n {
                continue;
            }
            let at = spline.knots[k].point;
            let moved = transform(at);
            let new = Knot { kind: KnotKind::Corner, line: true, point: moved, in_handle: moved, out_handle: moved };
            if !spline.closed && k == n - 1 {
                spline.knots.last_mut().unwrap().line = true;
                spline.knots.push(new);
                spline.update_handles();
            } else if !spline.closed && k == 0 {
                let mut knot = new;
                knot.line = true;
                spline.knots.insert(0, knot);
                spline.update_handles();
            } else {
                let mut start = new;
                start.point = at;
                start.in_handle = at;
                start.out_handle = at;
                let mut branch = Spline { closed: false, knots: vec![start, new] };
                branch.update_handles();
                branches.push(branch);
            }
        }
    }
    shape.splines.extend(branches);
}

/// Ctrl+Shift+drag on segments: each run copied by `transform` as a new open spline.
pub fn clone_segments(shape: &mut Shape, selection: &[Pick], transform: impl Fn([f32; 3]) -> [f32; 3]) {
    let mut new = Vec::new();
    for s in 0..shape.splines.len() {
        let picked = picks_of(selection, s);
        let spline = &shape.splines[s];
        for (first, count) in runs(spline, &picked) {
            let mut knots = copied_run(spline, first, count, &transform);
            for (i, knot) in knots.iter_mut().enumerate() {
                knot.line = spline.knots[(first + i) % spline.knots.len()].line;
            }
            let last = knots.len() - 1;
            knots[0].in_handle = knots[0].point;
            knots[last].out_handle = knots[last].point;
            new.push(Spline { closed: false, knots });
        }
    }
    shape.splines.extend(new);
}

fn segments_cross(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    (d1 * d2 < -1e-12) && (d3 * d4 < -1e-12)
}

/// Whether two segments lie along one line and share a stretch of it: a side of the sweep running up an
/// edge of the outline from the corner it starts at.
fn segments_overlap(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx.hypot(dy);
    if length < 1e-9 {
        return false;
    }
    let off = |p: [f64; 2]| ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / length;
    if off(c) > 1e-6 || off(d) > 1e-6 {
        return false;
    }
    let along = |p: [f64; 2]| ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length;
    let (low, high) = (along(c).min(along(d)), along(c).max(along(d)));
    high.min(length) - low.max(0.0) > 1e-6
}

/// Whether a point lies inside a loop or on its edge.
fn touches_loop(points: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    for k in 0..points.len() {
        let (a, b) = (points[k], points[(k + 1) % points.len()]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length = dx.hypot(dy).max(1e-12);
        let distance = ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / length;
        let along = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (length * length);
        if distance < 1e-6 && (-1e-9..=1.0 + 1e-9).contains(&along) {
            return true;
        }
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            inside = !inside;
        }
    }
    inside
}

/// A run of a spline's segments as points in `plane`.
fn run_points(spline: &Spline, first: usize, count: usize, plane: &Plane, interpolation: Interpolation) -> Vec<[f64; 2]> {
    let n = spline.knots.len();
    let mut piece = Spline { closed: false, knots: copied_run(spline, first, count, &|p| p) };
    for (i, knot) in piece.knots.iter_mut().enumerate() {
        knot.line = spline.knots[(first + i) % n].line;
    }
    piece.points(interpolation).into_iter().map(|p| plane.to_2d(p)).collect()
}

/// The Smart Extrude idea on a closed spline's segments: dragged segments sweep an area. While
/// the sweep touches nothing the result is the plain [`extrude_segments`], curves kept. When it
/// crosses the rest of the outline, the sweep combines with the area instead: a drag outward joins
/// it (Boolean union) and a drag inward cuts it away (Boolean subtraction), so a cut right through
/// leaves two outlines. Curved parts of a cut come back as straight pieces at the shape's steps.
/// Returns whether the Boolean was used. Open splines take the plain extrude. Max's own Shift+drag
/// on splines has no Boolean; this follows its polygon-level Smart Extrude.
pub fn smart_extrude_segments(shape: &mut Shape, selection: &[Pick], offset: [f32; 3]) -> SmartExtruded {
    let transform = |p: [f32; 3]| add(p, offset);
    let plain = SmartExtruded { boolean: false, note: None };
    let spline_index = selection.first().map(|p| p.0);
    let Some(s) = spline_index else { return plain };
    let single = selection.iter().all(|p| p.0 == s);
    let usable = single && shape.splines.get(s).is_some_and(|sp| sp.closed && sp.knots.len() >= 3);
    if !usable {
        extrude_segments(shape, selection, transform);
        return plain;
    }
    let spline = shape.splines[s].clone();
    let plane = Plane::of(&spline);
    let picked = picks_of(selection, s);
    let list = runs(&spline, &picked);
    let interpolation = shape.interpolation;
    let outline_points: Vec<[f64; 2]> = spline.points(interpolation).into_iter().map(|p| plane.to_2d(p)).collect();
    // The sweep of each run: the run, then the moved run backward.
    let mut crossing = false;
    let flat_offset = {
        let a = plane.to_2d(add(plane.origin, offset));
        [a[0], a[1]]
    };
    if dot(offset, plane.z).abs() > 1e-4 * (1.0 + length(offset)) {
        extrude_segments(shape, selection, transform);
        return plain;
    }
    let mut sweeps: Vec<Vec<[f64; 2]>> = Vec::with_capacity(list.len());
    for &(first, count) in &list {
        let along = run_points(&spline, first, count, &plane, interpolation);
        let mut sweep = along.clone();
        sweep.extend(along.iter().rev().map(|p| [p[0] + flat_offset[0], p[1] + flat_offset[1]]));
        // Only the three new sides can meet the rest of the outline.
        let m = along.len();
        let moved: Vec<[f64; 2]> = along.iter().map(|p| [p[0] + flat_offset[0], p[1] + flat_offset[1]]).collect();
        let mut sides: Vec<([f64; 2], [f64; 2])> = vec![(along[0], moved[0]), (along[m - 1], moved[m - 1])];
        for k in 0..m - 1 {
            sides.push((moved[k], moved[k + 1]));
        }
        let count_outline = outline_points.len();
        for k in 0..count_outline {
            let (a, b) = (outline_points[k], outline_points[(k + 1) % count_outline]);
            if sides.iter().any(|&(p, q)| segments_cross(p, q, a, b) || segments_overlap(p, q, a, b)) {
                crossing = true;
            }
        }
        // So does an outline point the sweep reaches, other than the run's own: a drag past a far side
        // running along the outline's sides crosses nothing, but swallows that side.
        let own: Vec<[f64; 2]> = along.clone();
        for &p in &outline_points {
            let is_own = own.iter().any(|q| (q[0] - p[0]).abs() < 1e-6 && (q[1] - p[1]).abs() < 1e-6);
            if !is_own && touches_loop(&sweep, p) {
                crossing = true;
            }
        }
        sweeps.push(sweep);
    }
    // The shape's other closed splines in this plane that the sweep meets join in, holes and islands alike.
    let others = met_splines(shape, s, &plane, &sweeps);
    if !others.is_empty() {
        let mut joined = vec![s];
        joined.extend(others);
        let loops: Vec<Vec<[f64; 2]>> = joined.iter().map(|&j| shape.splines[j].points(interpolation).into_iter().map(|p| plane.to_2d(p)).collect()).collect();
        let overlapping = (0..loops.len()).any(|a| (a + 1..loops.len()).any(|b| loops_cross(&loops[a], &loops[b])));
        if !overlapping {
            boolean_with(shape, &joined, &loops, &plane, &spline, &list, flat_offset);
            return SmartExtruded { boolean: true, note: None };
        }
        let note = Some("the splines overlap, so only the dragged one was used");
        if !crossing {
            extrude_segments(shape, selection, transform);
            return SmartExtruded { boolean: false, note };
        }
        return SmartExtruded { boolean: single_boolean(shape, s, &spline, &plane, &outline_points, &list, flat_offset), note };
    }
    if !crossing {
        extrude_segments(shape, selection, transform);
        return plain;
    }
    SmartExtruded { boolean: single_boolean(shape, s, &spline, &plane, &outline_points, &list, flat_offset), note: None }
}

/// The dragged spline alone: its own outline joined or cut by each segment's sweep.
fn single_boolean(
    shape: &mut Shape,
    s: usize,
    spline: &Spline,
    plane: &Plane,
    outline_points: &[[f64; 2]],
    list: &[(usize, usize)],
    flat_offset: [f64; 2],
) -> bool {
    let interpolation = shape.interpolation;
    let orientation = {
        let area: f64 = (0..outline_points.len())
            .map(|k| {
                let (a, b) = (outline_points[k], outline_points[(k + 1) % outline_points.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum();
        area.signum()
    };
    let mut current: Vec<polystrata::PolygonWithHoles2D> = {
        let start = loop_2d(spline, plane, interpolation);
        polystrata::heal(&start, polystrata::KernelOptions::default()).polygons
    };
    // Segment by segment: in one run a wall can lie along the drag and the floor between two walls go in.
    let n = spline.knots.len();
    for &(first, count) in list {
        for i in 0..count {
            let along = run_points(spline, (first + i) % n, 1, plane, interpolation);
            let (start, end) = (along[0], along[along.len() - 1]);
            let left = [start[1] - end[1], end[0] - start[0]];
            // Left of the direction of travel is inside for an anticlockwise outline.
            let toward = (left[0] * flat_offset[0] + left[1] * flat_offset[1]) * orientation;
            if toward.abs() < 1e-9 {
                continue;
            }
            let mut sweep = along.clone();
            sweep.extend(along.iter().rev().map(|p| [p[0] + flat_offset[0], p[1] + flat_offset[1]]));
            let area: f64 = (0..sweep.len())
                .map(|k| {
                    let (a, b) = (sweep[k], sweep[(k + 1) % sweep.len()]);
                    a[0] * b[1] - b[0] * a[1]
                })
                .sum();
            if area < 0.0 {
                sweep.reverse();
            }
            let options = polystrata::KernelOptions::default();
            current =
                if toward > 0.0 { polystrata::difference(&current, &sweep, options).polygons } else { polystrata::union(&current, &sweep, options).polygons };
        }
    }
    let result = polystrata::KernelResult { polygons: current, ..Default::default() };
    let made = splines_from(&result, plane);
    // A drag that swallows the whole area leaves it as it was, rather than nothing.
    if made.is_empty() {
        return true;
    }
    shape.splines.remove(s);
    for (k, m) in made.into_iter().enumerate() {
        shape.splines.insert(s + k, m);
    }
    true
}

/// What a Smart Extrude on spline segments did.
#[derive(Debug, Clone, PartialEq)]
pub struct SmartExtruded {
    /// Whether a Boolean made the result.
    pub boolean: bool,
    /// Why it did less than it might have.
    pub note: Option<&'static str>,
}

/// The other closed splines of the shape in the dragged one's plane that a sweep meets: crossing or running along
/// an edge, or one inside the other. Bounding boxes first.
fn met_splines(shape: &Shape, s: usize, plane: &Plane, sweeps: &[Vec<[f64; 2]>]) -> Vec<usize> {
    let bounds = |points: &[[f64; 2]]| {
        points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
    };
    let reach = bounds(&sweeps.concat());
    let mut out = Vec::new();
    for (j, other) in shape.splines.iter().enumerate() {
        if j == s || !other.closed || other.knots.len() < 3 {
            continue;
        }
        let flat = other.knots.iter().all(|k| dot(sub(k.point, plane.origin), plane.z).abs() < 1e-3);
        if !flat {
            continue;
        }
        let points: Vec<[f64; 2]> = other.points(shape.interpolation).into_iter().map(|p| plane.to_2d(p)).collect();
        let b = bounds(&points);
        if b[0] > reach[2] || b[2] < reach[0] || b[1] > reach[3] || b[3] < reach[1] {
            continue;
        }
        let meets =
            sweeps.iter().any(|sweep| loops_cross(sweep, &points) || sweep.iter().any(|&p| inside(&points, p)) || points.iter().any(|&p| inside(sweep, p)));
        if meets {
            out.push(j);
        }
    }
    out
}

/// Whether two loops' edges cross or run along each other for a stretch.
fn loops_cross(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    (0..a.len()).any(|i| {
        let (p, q) = (a[i], a[(i + 1) % a.len()]);
        (0..b.len()).any(|j| {
            let (c, d) = (b[j], b[(j + 1) % b.len()]);
            segments_cross(p, q, c, d) || segments_overlap(p, q, c, d)
        })
    })
}

/// Strictly inside a loop, by crossings.
fn inside(points: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut odd = false;
    for k in 0..points.len() {
        let (a, b) = (points[k], points[(k + 1) % points.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }
    odd
}

/// The splines that joined in, as one area by nesting (inside an odd number of the others is a hole), then each
/// segment's sweep cut from it where the area lies just past the segment on the drag's side, else joined to it.
/// They are replaced by the result's outlines, holes their own splines; the shape's other splines stay as they were.
fn boolean_with(shape: &mut Shape, joined: &[usize], loops: &[Vec<[f64; 2]>], plane: &Plane, spline: &Spline, list: &[(usize, usize)], flat_offset: [f64; 2]) {
    let interpolation = shape.interpolation;
    let depth = |i: usize| {
        let point = loops[i].iter().copied().find(|&p| (0..loops.len()).all(|j| j == i || !touches_loop(&loops[j], p) || inside(&loops[j], p)));
        point.map_or(0, |p| (0..loops.len()).filter(|&j| j != i && inside(&loops[j], p)).count())
    };
    let oriented: Vec<Vec<[f64; 2]>> = (0..loops.len())
        .map(|i| {
            let mut points = loops[i].clone();
            let area: f64 =
                (0..points.len()).map(|k| points[k][0] * points[(k + 1) % points.len()][1] - points[(k + 1) % points.len()][0] * points[k][1]).sum();
            // The kernel keeps what winds anticlockwise: outlines so, holes the other way.
            if (area < 0.0) == (depth(i) % 2 == 0) {
                points.reverse();
            }
            points
        })
        .collect();
    let filled = |p: [f64; 2]| loops.iter().filter(|l| inside(l, p)).count() % 2 == 1;
    let options = polystrata::KernelOptions::default();
    let mut current = polystrata::heal(&oriented, options).polygons;
    let size = loops.iter().flatten().fold(0.0f64, |m, p| m.max(p[0].abs()).max(p[1].abs())).max(1.0);
    let travel = flat_offset[0].hypot(flat_offset[1]).max(1e-12);
    let step = [flat_offset[0] / travel * size * 1e-6, flat_offset[1] / travel * size * 1e-6];
    let n = spline.knots.len();
    for &(first, count) in list {
        for i in 0..count {
            let along = run_points(spline, (first + i) % n, 1, plane, interpolation);
            let (start, end) = (along[0], along[along.len() - 1]);
            // A segment along the drag sweeps nothing.
            let across = (end[0] - start[0]) * flat_offset[1] - (end[1] - start[1]) * flat_offset[0];
            if across.abs() < 1e-9 {
                continue;
            }
            let middle = along[along.len() / 2];
            let middle = if along.len() == 2 { [(start[0] + end[0]) / 2.0, (start[1] + end[1]) / 2.0] } else { middle };
            let cut = filled([middle[0] + step[0], middle[1] + step[1]]);
            let mut sweep = along.clone();
            sweep.extend(along.iter().rev().map(|p| [p[0] + flat_offset[0], p[1] + flat_offset[1]]));
            let area: f64 = (0..sweep.len()).map(|k| sweep[k][0] * sweep[(k + 1) % sweep.len()][1] - sweep[(k + 1) % sweep.len()][0] * sweep[k][1]).sum();
            if area < 0.0 {
                sweep.reverse();
            }
            current = if cut { polystrata::difference(&current, &sweep, options).polygons } else { polystrata::union(&current, &sweep, options).polygons };
        }
    }
    let made = splines_from(&polystrata::KernelResult { polygons: current, ..Default::default() }, plane);
    if made.is_empty() {
        return;
    }
    let mut gone: Vec<usize> = joined.to_vec();
    gone.sort_unstable();
    let at = gone[0];
    for &j in gone.iter().rev() {
        shape.splines.remove(j);
    }
    for (k, m) in made.into_iter().enumerate() {
        shape.splines.insert(at + k, m);
    }
}

/// Detaches splines from a shape as a new shape.
pub fn detach(shape: &mut Shape, splines: &[usize]) -> Vec<Spline> {
    let mut list: Vec<usize> = splines.to_vec();
    list.sort_unstable();
    list.dedup();
    let mut out = Vec::with_capacity(list.len());
    for &s in list.iter().rev() {
        if s < shape.splines.len() {
            out.push(shape.splines.remove(s));
        }
    }
    out.reverse();
    out
}

/// Deletes segments; an open spline falls into pieces, a closed one opens where it was cut.
pub fn delete_segments(shape: &mut Shape, selection: &[Pick]) {
    let mut result: Vec<Spline> = Vec::with_capacity(shape.splines.len());
    for (s, spline) in shape.splines.iter().enumerate() {
        let picked = picks_of(selection, s);
        if picked.is_empty() {
            result.push(spline.clone());
            continue;
        }
        let segments = spline.segments();
        let n = spline.knots.len();
        // Runs of what stays.
        let keep: Vec<usize> = (0..segments).filter(|k| !picked.contains(k)).collect();
        let list = runs(spline, &keep);
        for (first, count) in list {
            let mut knots: Vec<Knot> = (0..=count).map(|i| spline.knots[(first + i) % n]).collect();
            let last = knots.len() - 1;
            knots[0].in_handle = knots[0].point;
            knots[last].out_handle = knots[last].point;
            let mut piece = Spline { closed: false, knots };
            piece.update_handles();
            result.push(piece);
        }
    }
    shape.splines = result;
}

/// Breaks a spline at a knot: a closed one opens there; an open one becomes two.
pub fn break_knot(shape: &mut Shape, s: usize, k: usize) {
    let Some(spline) = shape.splines.get_mut(s) else { return };
    if k >= spline.knots.len() {
        return;
    }
    if spline.closed {
        spline.set_first(k);
        // The knot becomes two: the start keeps its way out, the end its way in.
        let mut end = spline.knots[0];
        end.out_handle = end.point;
        spline.knots[0].in_handle = spline.knots[0].point;
        spline.closed = false;
        spline.knots.push(end);
        spline.update_handles();
    } else if k > 0 && k + 1 < spline.knots.len() {
        let mut tail: Vec<Knot> = spline.knots.split_off(k);
        let mut end = tail[0];
        end.out_handle = end.point;
        spline.knots.push(end);
        tail[0].in_handle = tail[0].point;
        spline.update_handles();
        let mut second = Spline { closed: false, knots: tail };
        second.update_handles();
        shape.splines.insert(s + 1, second);
    }
}

/// How the first closed spline in a shape winds: `true` anticlockwise.
pub fn anticlockwise(spline: &Spline, interpolation: Interpolation) -> bool {
    signed_area(&spline.points(interpolation)) >= 0.0
}
