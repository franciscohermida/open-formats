//! The parametric shapes of 3ds Max's Create panel, built as Max builds them: the same knots, in the
//! same order, with the same handles (checked knot by knot against shapes Max 2027 saved).

use super::{Knot, KnotKind, QUARTER, Spline, arc_handle, dot, normalize, scale, sub};

fn p3(p: [f32; 2]) -> [f32; 3] {
    [p[0], p[1], 0.0]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// A knot whose handles are given as offsets from it.
fn knot(kind: KnotKind, point: [f32; 2], before: [f32; 2], after: [f32; 2]) -> Knot {
    Knot {
        kind,
        line: false,
        point: p3(point),
        in_handle: p3([point[0] + before[0], point[1] + before[1]]),
        out_handle: p3([point[0] + after[0], point[1] + after[1]]),
    }
}

/// An ellipse of half widths `a` along X and `b` along Y: four Bézier knots from +X round
/// anticlockwise, each handle [`QUARTER`] of the half width it runs along (shapes-2027's EllipseA).
fn oval(a: f32, b: f32) -> Spline {
    let (h, v) = (a * QUARTER, b * QUARTER);
    let k = |p: [f32; 2], t: [f32; 2]| knot(KnotKind::Bezier, p, [-t[0], -t[1]], t);
    Spline { closed: true, knots: vec![k([a, 0.0], [0.0, v]), k([0.0, b], [-h, 0.0]), k([-a, 0.0], [0.0, -v]), k([0.0, -b], [h, 0.0])] }
}

/// An Ellipse: `length` along Y and `width` along X; with an outline, a second ellipse `thickness`
/// further out.
pub fn ellipse(length: f32, width: f32, outline: Option<f32>) -> Vec<Spline> {
    let (a, b) = (width / 2.0, length / 2.0);
    let mut splines = vec![oval(a, b)];
    if let Some(t) = outline {
        splines.push(oval(a + t, b + t));
    }
    splines
}

/// A Donut: two circles, `radius1` first.
pub fn donut(radius1: f32, radius2: f32) -> Vec<Spline> {
    vec![super::circle(radius1), super::circle(radius2)]
}

/// An arc about the origin from `from` to `to` in degrees, anticlockwise (past a full turn it wraps,
/// as Max's spinners do): always three segments of four Bézier knots, the ends' outer handles on the
/// knots themselves; `pie` closes it through the centre, `reverse` runs it the other way (ArcA,
/// ArcPie, ArcReverse, ArcWide).
pub fn arc(radius: f32, from: f32, to: f32, pie: bool, reverse: bool) -> Spline {
    let mut sweep = to - from;
    while sweep <= 0.0 {
        sweep += 360.0;
    }
    let step = (sweep / 3.0).to_radians();
    let h = arc_handle(step) * radius;
    let at = |k: usize| {
        let a = from.to_radians() + step * k as f32;
        ([radius * a.cos(), radius * a.sin()], [-h * a.sin(), h * a.cos()])
    };
    let mut knots: Vec<Knot> = (0..4)
        .map(|k| {
            let (p, t) = at(k);
            let before = if k == 0 { [0.0, 0.0] } else { [-t[0], -t[1]] };
            let after = if k == 3 { [0.0, 0.0] } else { t };
            knot(KnotKind::Bezier, p, before, after)
        })
        .collect();
    if pie {
        knots.push(knot(KnotKind::Bezier, [0.0, 0.0], [0.0, 0.0], [0.0, 0.0]));
    }
    let mut spline = Spline { closed: pie, knots };
    if reverse && !pie {
        spline.knots.reverse();
        for k in &mut spline.knots {
            std::mem::swap(&mut k.in_handle, &mut k.out_handle);
        }
    }
    spline
}

/// A straight run's handle: a third of the way along it.
fn third(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [(b[0] - a[0]) / 3.0, (b[1] - a[1]) / 3.0]
}

fn unit2(v: [f32; 2]) -> [f32; 2] {
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if l > 0.0 { [v[0] / l, v[1] / l] } else { v }
}

/// An NGon. With `scribe` 1 the corners are `radius` from the centre; with 0 the sides are (Max's
/// `scribe` default, so the corners lie further out). Corner knots with handles a third along each
/// side; with `corner` a rounded corner of two knots `corner × tan(π / sides)` from where it was,
/// handles [`QUARTER`] of that; `circular` turns it into an arc through the corners.
pub fn ngon(radius: f32, sides: usize, scribe: i32, corner: f32, circular: bool) -> Spline {
    let sides = sides.max(3);
    let turn = std::f32::consts::TAU / sides as f32;
    let r = if scribe == 1 { radius } else { radius / (turn / 2.0).cos() };
    let at = |k: usize| {
        let a = turn * k as f32;
        [r * a.cos(), r * a.sin()]
    };
    if circular {
        let h = arc_handle(turn) * r;
        let knots = (0..sides)
            .map(|k| {
                let a = turn * k as f32;
                let t = [-h * a.sin(), h * a.cos()];
                knot(KnotKind::Bezier, at(k), [-t[0], -t[1]], t)
            })
            .collect();
        return Spline { closed: true, knots };
    }
    let cut = corner * (turn / 2.0).tan();
    if cut <= 0.0 {
        let knots = (0..sides)
            .map(|k| {
                let (p, prev, next) = (at(k), at((k + sides - 1) % sides), at((k + 1) % sides));
                knot(KnotKind::BezierCorner, p, third(p, prev), third(p, next))
            })
            .collect();
        return Spline { closed: true, knots };
    }
    let h = cut * QUARTER;
    let mut knots = Vec::with_capacity(sides * 2);
    for k in 0..sides {
        let (p, prev, next) = (at(k), at((k + sides - 1) % sides), at((k + 1) % sides));
        let (back, on) = (unit2([prev[0] - p[0], prev[1] - p[1]]), unit2([next[0] - p[0], next[1] - p[1]]));
        // The first knot of a corner lies on the side arriving, its out handle toward the corner.
        let a = [p[0] + back[0] * cut, p[1] + back[1] * cut];
        let b = [p[0] + on[0] * cut, p[1] + on[1] * cut];
        knots.push(knot(KnotKind::Bezier, a, [back[0] * h, back[1] * h], [-back[0] * h, -back[1] * h]));
        knots.push(knot(KnotKind::Bezier, b, [-on[0] * h, -on[1] * h], [on[0] * h, on[1] * h]));
    }
    Spline { closed: true, knots }
}

/// A Star of `points` points: from `radius2` on +X (turned by `distort` degrees, as every `radius2`
/// knot is) to `radius1` and on round. Bézier knots with no handles; `fillet1` rounds the `radius1`
/// corners and `fillet2` the others, each with two knots that far along its sides and handles
/// [`QUARTER`] of it.
pub fn star(radius1: f32, radius2: f32, points: usize, distort: f32, fillet1: f32, fillet2: f32) -> Spline {
    let points = points.max(3);
    let half = std::f32::consts::PI / points as f32;
    let at = |k: usize| {
        let (r, a) = if k.is_multiple_of(2) { (radius2, half * k as f32 + distort.to_radians()) } else { (radius1, half * k as f32) };
        [r * a.cos(), r * a.sin()]
    };
    let n = points * 2;
    let mut knots = Vec::new();
    for k in 0..n {
        let fillet = if k.is_multiple_of(2) { fillet2 } else { fillet1 };
        let p = at(k);
        if fillet <= 0.0 {
            knots.push(knot(KnotKind::Bezier, p, [0.0, 0.0], [0.0, 0.0]));
            continue;
        }
        let (prev, next) = (at((k + n - 1) % n), at((k + 1) % n));
        let (back, on) = (unit2([prev[0] - p[0], prev[1] - p[1]]), unit2([next[0] - p[0], next[1] - p[1]]));
        let h = fillet * QUARTER;
        let (a, b) = ([p[0] + back[0] * fillet, p[1] + back[1] * fillet], [p[0] + on[0] * fillet, p[1] + on[1] * fillet]);
        knots.push(knot(KnotKind::Bezier, a, [back[0] * h, back[1] * h], [-back[0] * h, -back[1] * h]));
        knots.push(knot(KnotKind::Bezier, b, [-on[0] * h, -on[1] * h], [on[0] * h, on[1] * h]));
    }
    Spline { closed: true, knots }
}

/// A Helix: 40 straight segments a turn (a whole number of them, rounded down), the radius running
/// evenly from `radius1` to `radius2` and the height gathered by `bias`: `1 − (1 − t)^(1 + 9 bias)`
/// above 0, `t^(1 − 9 bias)` below. `clockwise` is Max's direction 0, toward −Y first.
pub fn helix(radius1: f32, radius2: f32, height: f32, turns: f32, bias: f32, clockwise: bool) -> Spline {
    let count = ((turns.abs() * 40.0).floor() as usize).max(1);
    let total = turns * std::f32::consts::TAU * if clockwise { -1.0 } else { 1.0 };
    let power = 1.0 + 9.0 * bias.abs();
    let points: Vec<[f32; 3]> = (0..=count)
        .map(|k| {
            let t = k as f32 / count as f32;
            let r = radius1 + (radius2 - radius1) * t;
            let z = if bias > 0.0 { 1.0 - (1.0 - t).powf(power) } else { t.powf(power) };
            let a = total * t;
            [r * a.cos(), r * a.sin(), height * z]
        })
        .collect();
    let knots = (0..=count)
        .map(|k| {
            let p = points[k];
            let before = if k > 0 { add(p, scale(sub(points[k - 1], p), 1.0 / 3.0)) } else { p };
            let after = if k < count { add(p, scale(sub(points[k + 1], p), 1.0 / 3.0)) } else { p };
            Knot { kind: KnotKind::Corner, line: true, point: p, in_handle: before, out_handle: after }
        })
        .collect();
    Spline { closed: false, knots }
}

/// An Egg: three arcs on a width 40 by length 60 proportion, whichever of `length` and `width` is
/// tighter setting the size (Max holds the proportion). A half circle of the half width about
/// (0, −0.15 width), arcs of 1.5 widths joining it to a cap of a quarter width about (0, 0.6 width);
/// eleven knots from the half circle's left, turned by `angle` degrees about the origin. With an
/// `outline`, every radius that much larger gives a second spline.
pub fn egg(length: f32, width: f32, outline: Option<f32>, angle: f32) -> Vec<Spline> {
    let size = (length / 60.0).min(width / 40.0);
    let one = |extra: f32| -> Spline {
        let (low, side, cap) = (20.0 * size + extra, 60.0 * size + extra, 10.0 * size + extra);
        let (y_low, x_side, y_cap) = (-6.0 * size, 40.0 * size, 24.0 * size);
        // Where the arcs meet: 3/5 of the way round a side's circle, as its tangent asks.
        let meet = (0.6f32).asin();
        let cap_step = (std::f32::consts::PI - 2.0 * meet) / 3.0;
        let side_step = meet / 3.0;
        let (qh, sh, ch) = (arc_handle(std::f32::consts::FRAC_PI_2) * low, arc_handle(side_step) * side, arc_handle(cap_step) * cap);
        let mut knots = Vec::with_capacity(11);
        let mut push = |c: [f32; 2], r: f32, a: f32, h: f32, end: [f32; 2]| {
            let _ = end;
            let (s, co) = a.sin_cos();
            let t = [-h * s, h * co];
            knots.push(knot(KnotKind::Bezier, [c[0] + r * co, c[1] + r * s], [-t[0], -t[1]], t));
        };
        let pi = std::f32::consts::PI;
        // The half circle: left, bottom, right.
        push([0.0, y_low], low, pi, qh, [0.0, 0.0]);
        push([0.0, y_low], low, 1.5 * pi, qh, [0.0, 0.0]);
        push([0.0, y_low], low, 0.0, qh, [0.0, 0.0]);
        // The right side's arc, about a point on the far left.
        for k in 1..=2 {
            push([-x_side, y_low], side, side_step * k as f32, sh, [0.0, 0.0]);
        }
        // The cap, its two ends and two between.
        for k in 0..=3 {
            push([0.0, y_cap], cap, meet + cap_step * k as f32, ch, [0.0, 0.0]);
        }
        // The left side's arc, down.
        for k in (1..=2).rev() {
            push([x_side, y_low], side, pi - side_step * k as f32, sh, [0.0, 0.0]);
        }
        // The joins between arcs take each arc's own handle length on its own side.
        let mut spline = Spline { closed: true, knots };
        let set_len = |k: &mut Knot, before: f32, after: f32| {
            let d = normalize(sub(k.out_handle, k.point));
            k.in_handle = add(k.point, scale(d, -before));
            k.out_handle = add(k.point, scale(d, after));
        };
        set_len(&mut spline.knots[2], qh, sh);
        set_len(&mut spline.knots[5], sh, ch);
        set_len(&mut spline.knots[8], ch, sh);
        set_len(&mut spline.knots[0], sh, qh);
        spline
    };
    let mut splines = vec![one(0.0)];
    if let Some(t) = outline {
        splines.push(one(t));
    }
    if angle != 0.0 {
        let (s, c) = angle.to_radians().sin_cos();
        let turn = |p: [f32; 3]| [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]];
        for spline in &mut splines {
            for k in &mut spline.knots {
                k.point = turn(k.point);
                k.in_handle = turn(k.in_handle);
                k.out_handle = turn(k.out_handle);
            }
        }
    }
    splines
}

/// A closed outline of corners, each `(x, y, r)` with a radius: Bézier-corner knots, a third along
/// each straight side; a corner with a radius is two knots that far along its sides, handles
/// [`QUARTER`] of it, the arriving side's first: how Max's extended splines are built.
#[allow(clippy::needless_range_loop)]
fn outline(corners: &[(f32, f32, f32)]) -> Spline {
    // A stop on the way round: its point, and its handles when it is one side of a rounded corner.
    struct Stop {
        point: [f32; 2],
        handles: Option<([f32; 2], [f32; 2])>,
    }
    let n = corners.len();
    let at = |k: usize| [corners[k % n].0, corners[k % n].1];
    let mut stops: Vec<Stop> = Vec::new();
    for k in 0..n {
        let (p, r) = (at(k), corners[k].2);
        if r <= 0.0 {
            stops.push(Stop { point: p, handles: None });
            continue;
        }
        let (prev, next) = (at(k + n - 1), at(k + 1));
        let (back, on) = (unit2([prev[0] - p[0], prev[1] - p[1]]), unit2([next[0] - p[0], next[1] - p[1]]));
        let h = r * QUARTER;
        let (b, o) = ([back[0] * h, back[1] * h], [on[0] * h, on[1] * h]);
        stops.push(Stop { point: [p[0] + back[0] * r, p[1] + back[1] * r], handles: Some((b, [-b[0], -b[1]])) });
        stops.push(Stop { point: [p[0] + on[0] * r, p[1] + on[1] * r], handles: Some(([-o[0], -o[1]], o)) });
    }
    let m = stops.len();
    let knots = (0..m)
        .map(|k| {
            let s = &stops[k];
            if let Some((before, after)) = s.handles {
                return knot(KnotKind::BezierCorner, s.point, before, after);
            }
            // A plain corner: a third of the way to a plain neighbour, halfway to a rounded one's handle.
            let (prev, next) = (&stops[(k + m - 1) % m], &stops[(k + 1) % m]);
            let reach = |other: &Stop, handle: Option<[f32; 2]>| match handle {
                Some(h) => [(other.point[0] + h[0] - s.point[0]) / 2.0, (other.point[1] + h[1] - s.point[1]) / 2.0],
                None => third(s.point, other.point),
            };
            let before = reach(prev, prev.handles.map(|h| h.1));
            let after = reach(next, next.handles.map(|h| h.0));
            knot(KnotKind::BezierCorner, s.point, before, after)
        })
        .collect();
    Spline { closed: true, knots }
}

/// The inside corners' radius of an extended spline whose fillets are synced: what is left of the
/// outside's after the wall.
fn inner(radius: f32, radius2: f32, thickness: f32, sync: bool) -> f32 {
    if sync { (radius - thickness).max(0.0) } else { radius2 }
}

/// A Walled Rectangle: the outside, then the inside `thickness` in, from the same corner.
pub fn walled_rectangle(length: f32, width: f32, thickness: f32, radius: f32, radius2: f32, sync: bool) -> Vec<Spline> {
    let (w, l) = (width / 2.0, length / 2.0);
    let box_of = |w: f32, l: f32, r: f32| outline(&[(w, l, r), (-w, l, r), (-w, -l, r), (w, -l, r)]);
    vec![box_of(w, l, radius), box_of(w - thickness, l - thickness, inner(radius, radius2, thickness, sync))]
}

/// A Channel: open toward +X.
pub fn channel(length: f32, width: f32, thickness: f32, radius: f32, radius2: f32, sync: bool) -> Spline {
    let (w, l, t) = (width / 2.0, length / 2.0, thickness);
    let i = inner(radius, radius2, thickness, sync);
    outline(&[(w, l, 0.0), (-w, l, radius), (-w, -l, radius), (w, -l, 0.0), (w, -l + t, 0.0), (-w + t, -l + t, i), (-w + t, l - t, i), (w, l - t, 0.0)])
}

/// An Angle: legs along −X and −Y, with `edge` rounding their outer ends.
pub fn angle(length: f32, width: f32, thickness: f32, radius: f32, radius2: f32, sync: bool, edge: f32) -> Spline {
    let (w, l, t) = (width / 2.0, length / 2.0, thickness);
    let i = inner(radius, radius2, thickness, sync);
    outline(&[(-w + t, l, edge), (-w, l, 0.0), (-w, -l, radius), (w, -l, 0.0), (w, -l + t, edge), (-w + t, -l + t, i)])
}

/// A Tee: the flange along +Y, the web down its middle.
pub fn tee(length: f32, width: f32, thickness: f32, radius: f32) -> Spline {
    let (w, l, t, h) = (width / 2.0, length / 2.0, thickness, thickness / 2.0);
    outline(&[(w, l, 0.0), (-w, l, 0.0), (-w, l - t, 0.0), (-h, l - t, radius), (-h, -l, 0.0), (h, -l, 0.0), (h, l - t, radius), (w, l - t, 0.0)])
}

/// A Wide Flange: two flanges and a web.
pub fn wide_flange(length: f32, width: f32, thickness: f32, radius: f32) -> Spline {
    let (w, l, t, h) = (width / 2.0, length / 2.0, thickness, thickness / 2.0);
    outline(&[
        (w, l, 0.0),
        (-w, l, 0.0),
        (-w, l - t, 0.0),
        (-h, l - t, radius),
        (-h, -l + t, radius),
        (-w, -l + t, 0.0),
        (-w, -l, 0.0),
        (w, -l, 0.0),
        (w, -l + t, 0.0),
        (h, -l + t, radius),
        (h, l - t, radius),
        (w, l - t, 0.0),
    ])
}

/// How far a point's handle reaches along the spline's direction, for tests of straightness.
#[allow(dead_code)]
fn reach(k: &Knot) -> f32 {
    let d = sub(k.out_handle, k.point);
    dot(d, d).sqrt()
}
