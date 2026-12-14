//! The input's own lines put back into a chamfer's or a bevel's result. Both are worked out on the input with its flat
//! pieces joined (a box's segment strips, a cap cut in pieces) and its points on straight runs dissolved, so that how
//! finely a face was cut does not change the shape. 3ds Max keeps those lines and points
//! in its result, and modifiers above read them: a Bend or an FFD bends a segmented box at its segment lines, an Edit
//! Poly's selection names them. So the input's segment lines are kept in the output, as Max does.
//!
//! The shape stays the joined one; only its polygons are cut again:
//! - each run of the input's flat edges along one line is cut back into the flat face it lies on, from where the face's
//!   moved border meets it to where it ends;
//! - where such a line ended on an edge the chamfer moved, the cut goes on across the strip there (the plane through the
//!   line, square to the face), each strip polygon in turn, and stops at the face beyond, which gets the point on its
//!   border: Max's column across the strip at a segment line;
//! - a point the input had on a straight run with nothing else meeting it goes back where it was when that edge did not
//!   move, and as a column across the strip, square to the edge, when it did.

use crate::Mesh;
use std::collections::{HashMap, HashSet};

type V = [f64; 3];

fn at(m: &Mesh, v: u32) -> V {
    m.positions[v as usize].map(f64::from)
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V, s: f64) -> V {
    a.map(|c| c * s)
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn length(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V) -> V {
    let l = length(a);
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}

/// A polygon's plane: its unit normal and its distance along it.
fn plane(m: &Mesh, f: usize, o: V) -> (V, f64) {
    let n = unit(crate::kernel::newell(&m.positions, &m.polygons[f]).map(f64::from));
    let d = m.polygons[f].iter().map(|&v| dot(n, sub(at(m, v), o))).sum::<f64>() / m.polygons[f].len().max(1) as f64;
    (n, d)
}

/// Puts `input`'s flat edges and its points on straight runs back into `out`, made from it with them joined and
/// dissolved. `reach` is how far the chamfer moved an edge at most (its largest amount): a point on a moved edge is
/// looked for no further than three times that.
pub(super) fn restore_lines(out: &mut Mesh, input: &Mesh, reach: f32) {
    let (lo, hi) = input.bounds();
    let size = (0..3).map(|c| f64::from(hi[c] - lo[c]).powi(2)).sum::<f64>().sqrt().max(1e-9);
    // Within a millionth of the mesh's size, and never under a few of f32's steps where it lies (a panel 1000 from the
    // origin holds its points to about 6e-5); planes measured from its middle.
    let o: V = [0, 1, 2].map(|c| (f64::from(lo[c]) + f64::from(hi[c])) / 2.0);
    let far = (0..3).map(|c| f64::from(lo[c].abs().max(hi[c].abs()))).fold(0.0, f64::max);
    let eps = (size * 1e-6).max(far * f64::from(f32::EPSILON) * 4.0);
    let reach = f64::from(reach) * 3.0 + eps;
    let planes: Vec<(V, f64)> = (0..input.polygons.len()).map(|f| plane(input, f, o)).collect();
    let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, p) in input.polygons.iter().enumerate() {
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            faces.entry((a.min(b), a.max(b))).or_default().push(f);
        }
    }
    let flat = |e: &(u32, u32)| matches!(faces.get(e).map(Vec::as_slice), Some(&[f, g]) if dot(planes[f].0, planes[g].0) > 1.0 - 1e-8);
    let mut lines: Vec<(u32, u32)> = faces.keys().copied().filter(|e| flat(e)).collect();
    lines.sort_unstable();
    let original = |m: &Mesh, f: usize| {
        let (n, d) = plane(m, f, o);
        planes.iter().any(|&(q, e)| dot(n, q) > 1.0 - 1e-6 && (d - e).abs() < eps * 10.0)
    };

    // The lines: runs of flat edges along one straight line in one plane, each as its two ends and the plane's normal.
    let mut by_vertex: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for &(a, b) in &lines {
        by_vertex.entry(a).or_default().push((a, b));
        by_vertex.entry(b).or_default().push((a, b));
    }
    let straight = |a: V, v: V, b: V| {
        let (u, w) = (sub(v, a), sub(b, v));
        let (lu, lw) = (length(u), length(w));
        lu > 0.0 && lw > 0.0 && length(cross(u, w)) / (lu * lw) < 1e-4 && dot(u, w) > 0.0
    };
    let mut used: HashSet<(u32, u32)> = HashSet::new();
    let mut runs: Vec<(u32, u32, V)> = Vec::new();
    for &e in &lines {
        if used.contains(&e) {
            continue;
        }
        used.insert(e);
        let n = planes[faces[&e][0]].0;
        let (mut first, mut last) = (e.0, e.1);
        // Walk on from each end while one flat edge goes on straight.
        for forward in [true, false] {
            loop {
                let (end, before) = if forward { (last, first) } else { (first, last) };
                let next = by_vertex[&end].iter().copied().find(|&(a, b)| {
                    let other = if a == end { b } else { a };
                    !used.contains(&(a, b)) && straight(at(input, before), at(input, end), at(input, other)) && dot(planes[faces[&(a, b)][0]].0, n) > 1.0 - 1e-8
                });
                let Some((a, b)) = next else { break };
                used.insert((a, b));
                let other = if a == end { b } else { a };
                if forward { last = other } else { first = other }
            }
        }
        runs.push((first, last, n));
    }

    // The points on a straight run of the input's other edges, each with the plane its column lies in: a point nothing
    // else meets, square to the run; a line's end, through the line (Max moves a face's corner there along the line).
    let mut neighbours: HashMap<u32, HashSet<u32>> = HashMap::new();
    for p in &input.polygons {
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            neighbours.entry(a).or_default().insert(b);
            neighbours.entry(b).or_default().insert(a);
        }
    }
    let line_set: HashSet<(u32, u32)> = lines.iter().copied().collect();
    // The run through `v` of edges that are not lines, when there is one.
    let run_through = |v: u32| -> Option<(V, V)> {
        let others: Vec<u32> = neighbours.get(&v)?.iter().copied().filter(|&w| !line_set.contains(&(v.min(w), v.max(w)))).collect();
        for (i, &p) in others.iter().enumerate() {
            for &q in &others[i + 1..] {
                if straight(at(input, p), at(input, v), at(input, q)) {
                    return Some((at(input, p), at(input, q)));
                }
            }
        }
        None
    };
    // Each line cut in; one that ends inside a face waits for the lines crossing it. An end on a straight run (a T, where a
    // segment line meets an edge) goes on across the strip there when the edge moved. A line with an end at a corner the
    // chamfer moved is left out: Max moves each of the corner's pieces on its own there (a triangulated cap's corners
    // split), a shape the joined face doesn't have, and where several such lines met a narrow border their ends fell
    // within rounding of each other, so the result changed with where the mesh lay (2026-12-13).
    let unmoved = |out: &Mesh, v: u32| out.positions.iter().any(|q| length(sub(q.map(f64::from), at(input, v))) <= eps);
    let mut waiting: Vec<(V, V, V, [bool; 2])> = runs
        .iter()
        .filter(|&&(a, b, _)| [a, b].iter().all(|&v| run_through(v).is_some() || unmoved(out, v)))
        .map(|&(a, b, n)| (at(input, a), at(input, b), n, [run_through(a).is_some(), run_through(b).is_some()]))
        .collect();
    for _ in 0..4 {
        let mut left = Vec::new();
        for &(a, b, n, ends) in &waiting {
            if !cut_line(out, (a, b, n, ends), o, eps, &original) {
                left.push((a, b, n, ends));
            }
        }
        if left.len() == waiting.len() {
            break;
        }
        waiting = left;
    }

    let mut posts: Vec<(V, V)> = Vec::new();
    let mut points: Vec<u32> = neighbours.keys().copied().collect();
    points.sort_unstable();
    for v in points {
        if neighbours[&v].len() == 2
            && let Some((pa, pb)) = run_through(v)
        {
            posts.push((at(input, v), unit(sub(pb, pa))));
        }
    }
    for &(a, b, n) in &runs {
        let normal = unit(cross(n, sub(at(input, b), at(input, a))));
        for end in [a, b] {
            if run_through(end).is_some() {
                posts.push((at(input, end), normal));
            }
        }
    }
    for (pv, normal) in posts {
        if find_or_split(out, pv, eps, None).is_some() {
            continue;
        }
        // The edge moved. A column already there (a point the input kept moved with its strip, a line's cut gone on
        // across): an edge of a polygon that is not a face, in the plane, near the point.
        let on = |q: V| dot(sub(q, pv), normal).abs() <= eps && length(sub(q, pv)) <= reach;
        let has_column = (0..out.polygons.len()).any(|f| {
            let p = &out.polygons[f];
            (0..p.len()).any(|k| on(at(out, p[k])) && on(at(out, p[(k + 1) % p.len()]))) && !original(out, f)
        });
        if has_column {
            continue;
        }
        // From the nearest place a face's border beside a strip crosses the plane.
        let beside_strip = |out: &Mesh, a: u32, b: u32| {
            (0..out.polygons.len()).any(|g| {
                let p = &out.polygons[g];
                (0..p.len()).any(|k| (p[k] == b && p[(k + 1) % p.len()] == a) || (p[k] == a && p[(k + 1) % p.len()] == b)) && !original(out, g)
            })
        };
        let mut best: Option<(f64, V)> = None;
        for f in 0..out.polygons.len() {
            if !original(out, f) {
                continue;
            }
            let p = &out.polygons[f];
            for k in 0..p.len() {
                let (i, j) = (p[k], p[(k + 1) % p.len()]);
                let (x, y) = (at(out, i), at(out, j));
                let (sx, sy) = (dot(sub(x, pv), normal), dot(sub(y, pv), normal));
                if sx.abs() <= eps || sy.abs() <= eps || (sx < 0.0) == (sy < 0.0) {
                    continue;
                }
                let q = add(x, scale(sub(y, x), sx / (sx - sy)));
                let d = length(sub(q, pv));
                if d <= reach && best.is_none_or(|(e, _)| d < e) && beside_strip(out, i, j) {
                    best = Some((d, q));
                }
            }
        }
        if let Some((_, q)) = best
            && let Some(x) = find_or_split(out, q, eps, None)
        {
            across(out, x, pv, normal, eps, &original);
        }
    }
}

/// A line to cut in: its ends, its face's normal, and whether each end is on a straight run.
type Line = (V, V, V, [bool; 2]);

/// Cuts the line from `a` to `b` (on faces facing `n`) into the polygons of `out` in its plane, going on across the strip
/// at an end on a straight run the chamfer moved; false when some part of it ends inside a polygon, to try again once
/// other lines are in. `o` is where planes are measured from.
fn cut_line(out: &mut Mesh, line: Line, o: V, eps: f64, original: &dyn Fn(&Mesh, usize) -> bool) -> bool {
    let (a, b, n, ends) = line;
    let l = length(sub(b, a));
    if l <= eps {
        return true;
    }
    let t = scale(sub(b, a), 1.0 / l);
    let s = cross(n, t);
    let offset = dot(n, sub(a, o));
    let mut done = true;
    let mut guard = 0;
    'again: loop {
        guard += 1;
        if guard > 64 {
            return done;
        }
        for f in 0..out.polygons.len() {
            let (m, d) = plane(out, f, o);
            if dot(m, n) < 1.0 - 1e-6 || (d - offset).abs() > eps * 10.0 {
                continue;
            }
            let p = out.polygons[f].clone();
            let flat: Vec<[f64; 2]> = p
                .iter()
                .map(|&v| {
                    let q = sub(at(out, v), a);
                    [dot(q, t), dot(q, s)]
                })
                .collect();
            // Where the line meets the border, along it.
            let mut events: Vec<f64> = Vec::new();
            for k in 0..p.len() {
                let (x, y) = (flat[k], flat[(k + 1) % p.len()]);
                if x[1].abs() <= eps {
                    events.push(x[0]);
                } else if y[1].abs() > eps && (x[1] < 0.0) != (y[1] < 0.0) {
                    events.push(x[0] + (y[0] - x[0]) * x[1] / (x[1] - y[1]));
                }
            }
            events.sort_by(f64::total_cmp);
            events.dedup_by(|x, y| (*x - *y).abs() <= eps);
            for w in events.windows(2) {
                let (t0, t1) = (w[0], w[1]);
                // Only the part of the line the input had, and only across the inside.
                if t1 <= eps || t0 >= l - eps || t1 - t0 <= eps || !inside(&flat, [(t0 + t1) / 2.0, 0.0]) {
                    continue;
                }
                if t0 < -eps || t1 > l + eps {
                    // The line ends inside this polygon: another line will reach it first.
                    done = false;
                    continue;
                }
                let (x0, x1) = (add(a, scale(t, t0)), add(a, scale(t, t1)));
                let (Some(u), Some(w)) = (find_or_split(out, x0, eps, Some(f)), find_or_split(out, x1, eps, Some(f))) else { continue };
                let p = &out.polygons[f];
                let (Some(i), Some(j)) = (p.iter().position(|&v| v == u), p.iter().position(|&v| v == w)) else { continue };
                let (i, j) = (i.min(j), i.max(j));
                if j - i < 2 || (i == 0 && j == p.len() - 1) {
                    continue;
                }
                split_polygon(out, f, i, j);
                // Where the border had moved from the line's end, on across the strip there.
                let normal = s;
                if t0 > eps && ends[0] {
                    across(out, u, a, normal, eps, original);
                }
                if t1 < l - eps && ends[1] {
                    across(out, w, a, normal, eps, original);
                }
                continue 'again;
            }
        }
        return done;
    }
}

/// From the point `x` on a face's border, cuts on through the polygons beside it that are not faces of the input (a
/// strip's rows, a corner's patch) along the plane through `point` facing `normal`, until a face of the input.
fn across(out: &mut Mesh, mut x: u32, point: V, normal: V, eps: f64, original: &dyn Fn(&Mesh, usize) -> bool) {
    let mut seen: HashSet<usize> = HashSet::new();
    for _ in 0..64 {
        let side = |m: &Mesh, v: u32| dot(sub(at(m, v), point), normal);
        let Some(g) = (0..out.polygons.len()).find(|&g| {
            !seen.contains(&g) && out.polygons[g].contains(&x) && !original(out, g) && {
                let p = &out.polygons[g];
                p.iter().any(|&v| side(out, v) > eps) && p.iter().any(|&v| side(out, v) < -eps)
            }
        }) else {
            return;
        };
        // A strip's rows are flat; a corner's patch is bent, and cutting it would change its triangles and its shape (the
        // box at 10 length segments, 2026-12-13): the column stops at its border.
        if !flat(out, g, eps) {
            return;
        }
        seen.insert(g);
        let p = out.polygons[g].clone();
        let k = p.iter().position(|&v| v == x).unwrap();
        // The other place its border meets the plane: a corner on it or an edge across it, not beside `x`.
        let mut target: Option<V> = None;
        for step in 2..p.len() {
            let v = p[(k + step) % p.len()];
            if side(out, v).abs() <= eps && step != p.len() - 1 {
                target = Some(at(out, v));
                break;
            }
        }
        if target.is_none() {
            for step in 1..p.len() - 1 {
                let (v, w) = (p[(k + step) % p.len()], p[(k + step + 1) % p.len()]);
                let (sv, sw) = (side(out, v), side(out, w));
                if sv.abs() > eps && sw.abs() > eps && (sv < 0.0) != (sw < 0.0) {
                    let (pv, pw) = (at(out, v), at(out, w));
                    target = Some(add(pv, scale(sub(pw, pv), sv / (sv - sw))));
                    break;
                }
            }
        }
        let Some(q) = target else { return };
        let existed = find_vertex(out, q, eps, g);
        let Some(y) = find_or_split(out, q, eps, Some(g)) else { return };
        let p = &out.polygons[g];
        let (Some(i), Some(j)) = (p.iter().position(|&v| v == x), p.iter().position(|&v| v == y)) else { return };
        let (i, j) = (i.min(j), i.max(j));
        if j - i >= 2 && !(i == 0 && j == p.len() - 1) {
            let before = out.polygons.len();
            split_polygon(out, g, i, j);
            seen.insert(before);
        }
        if existed {
            return;
        }
        x = y;
    }
}

/// Whether polygon `g` has a corner at `q`.
fn find_vertex(out: &Mesh, q: V, eps: f64, g: usize) -> bool {
    out.polygons[g].iter().any(|&v| length(sub(at(out, v), q)) <= eps)
}

/// The point at `q` on a polygon's border (polygon `only`, or any): its corner there, or a new point dividing the edge
/// through it in every polygon that has that edge. None when no border passes through `q`.
fn find_or_split(out: &mut Mesh, q: V, eps: f64, only: Option<usize>) -> Option<u32> {
    let range: Vec<usize> = match only {
        Some(f) => vec![f],
        None => (0..out.polygons.len()).collect(),
    };
    for &f in &range {
        if let Some(&v) = out.polygons[f].iter().find(|&&v| length(sub(at(out, v), q)) <= eps) {
            return Some(v);
        }
    }
    for &f in &range {
        let p = &out.polygons[f];
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            let (pa, pb) = (at(out, a), at(out, b));
            let ab = sub(pb, pa);
            let l2 = dot(ab, ab);
            if l2 <= 0.0 {
                continue;
            }
            let t = dot(sub(q, pa), ab) / l2;
            if t <= 0.0 || t >= 1.0 || length(sub(add(pa, scale(ab, t)), q)) > eps {
                continue;
            }
            return Some(split_edge(out, a, b, q));
        }
    }
    None
}

/// A new point at `q` on the edge from `a` to `b`, put into every polygon with that edge, its map coordinates and given
/// normals in between its ends'.
fn split_edge(out: &mut Mesh, a: u32, b: u32, q: V) -> u32 {
    let v = out.positions.len() as u32;
    out.positions.push(q.map(|c| c as f32));
    let (pa, pb) = (at(out, a), at(out, b));
    let full = length(sub(pb, pa)).max(1e-30);
    let count = out.polygons.len();
    for f in 0..count {
        let p = &out.polygons[f];
        let Some(k) = (0..p.len()).find(|&k| {
            let (x, y) = (p[k], p[(k + 1) % p.len()]);
            (x == a && y == b) || (x == b && y == a)
        }) else {
            continue;
        };
        let next = (k + 1) % p.len();
        let from = p[k];
        let before = out.polygon_triangles(f);
        let t = (length(sub(q, at(out, from))) / full) as f32;
        out.polygons[f].insert(k + 1, v);
        for map in out.maps_mut() {
            if map.faces.len() != count {
                continue;
            }
            let face = &map.faces[f];
            let (ca, cb) = (map.coords[face[k] as usize], map.coords[face[next] as usize]);
            map.coords.push([ca[0] + (cb[0] - ca[0]) * t, ca[1] + (cb[1] - ca[1]) * t]);
            let c = map.coords.len() as u32 - 1;
            map.faces[f].insert(k + 1, c);
        }
        if out.normals.len() == count && !out.normals[f].is_empty() {
            let (na, nb) = (out.normals[f][k], out.normals[f][next]);
            let n = [0, 1, 2].map(|c| na[c] + (nb[c] - na[c]) * t);
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
            out.normals[f].insert(k + 1, n.map(|c| c / l));
        }
        // Its triangles as they were, the one on the divided edge in two: a bent polygon keeps its shape.
        let ins = (k + 1) as u32;
        let renumber = |c: u32| if c >= ins { c + 1 } else { c };
        let (x0, y0) = (renumber(k as u32), renumber(next as u32));
        let mut triangles = Vec::new();
        for t in before.iter().map(|t| t.map(renumber)) {
            match (0..3).find(|&e| {
                let (x, y) = (t[e], t[(e + 1) % 3]);
                (x == x0 && y == y0) || (x == y0 && y == x0)
            }) {
                Some(e) => {
                    let (x, y, z) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
                    triangles.push([x, ins, z]);
                    triangles.push([ins, y, z]);
                }
                None => triangles.push(t),
            }
        }
        keep_triangles(out, f, &triangles, count);
    }
    v
}

/// Stores `triangles` (corners of polygon `f`) as its diagonals, when they make a whole triangulation of it.
fn keep_triangles(out: &mut Mesh, f: usize, triangles: &[[u32; 3]], count: usize) {
    let n = out.polygons[f].len() as u32;
    let mut cuts: Vec<[u32; 2]> = Vec::new();
    for t in triangles {
        for e in 0..3 {
            let (a, b) = (t[e].min(t[(e + 1) % 3]), t[e].max(t[(e + 1) % 3]));
            if b - a != 1 && !(a == 0 && b == n - 1) && !cuts.contains(&[a, b]) {
                cuts.push([a, b]);
            }
        }
    }
    if out.diagonals.len() != count {
        out.diagonals = vec![Vec::new(); count];
    }
    out.diagonals[f] = if cuts.len() + 3 == n as usize { cuts } else { Vec::new() };
}

/// Polygon `f` cut between its corners `i` and `j` (`i < j`, not side by side): it keeps `i..=j`, and the rest becomes a
/// new polygon at the end with the same material, smoothing, map faces and given normals.
fn split_polygon(out: &mut Mesh, f: usize, i: usize, j: usize) {
    let count = out.polygons.len();
    let before = out.polygon_triangles(f);
    let n = out.polygons[f].len() as u32;
    let part = |list: &[u32]| -> (Vec<u32>, Vec<u32>) { (list[i..=j].to_vec(), list[j..].iter().chain(&list[..=i]).copied().collect()) };
    let (first, second) = part(&out.polygons[f]);
    out.polygons[f] = first;
    out.polygons.push(second);
    for map in out.maps_mut() {
        if map.faces.len() == count {
            let (first, second) = part(&map.faces[f]);
            map.faces[f] = first;
            map.faces.push(second);
        }
    }
    if out.materials.len() == count {
        out.materials.push(out.materials[f]);
    }
    if out.smoothing.len() == count {
        out.smoothing.push(out.smoothing[f]);
    }
    if out.diagonals.len() == count {
        out.diagonals[f].clear();
        out.diagonals.push(Vec::new());
    }
    // Cut along one of its own diagonals: each side keeps its triangles.
    let (i32_, j32) = (i as u32, j as u32);
    if before.iter().any(|t| {
        (0..3).any(|e| {
            let (a, b) = (t[e].min(t[(e + 1) % 3]), t[e].max(t[(e + 1) % 3]));
            a == i32_ && b == j32
        })
    }) {
        let first: Vec<[u32; 3]> = before.iter().filter(|t| t.iter().all(|&c| c >= i32_ && c <= j32)).map(|t| t.map(|c| c - i32_)).collect();
        let second: Vec<[u32; 3]> =
            before.iter().filter(|t| t.iter().all(|&c| c >= j32 || c <= i32_)).map(|t| t.map(|c| if c >= j32 { c - j32 } else { c + (n - j32) })).collect();
        let total = out.polygons.len();
        keep_triangles(out, f, &first, total);
        keep_triangles(out, total - 1, &second, total);
    }
    if out.normals.len() == count {
        let n = out.normals[f].clone();
        if n.is_empty() {
            out.normals.push(Vec::new());
        } else {
            out.normals[f] = n[i..=j].to_vec();
            out.normals.push(n[j..].iter().chain(&n[..=i]).copied().collect());
        }
    }
}

/// Whether the point is inside the polygon (even-odd), in its plane's coordinates.
fn inside(poly: &[[f64; 2]], q: [f64; 2]) -> bool {
    let mut odd = false;
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < a[0] + (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) {
            odd = !odd;
        }
    }
    odd
}

/// Whether polygon `f` lies in one plane: its corners within a ten-thousandth of its size of it (a strip's row, not a
/// corner's bent patch).
fn flat(out: &Mesh, f: usize, eps: f64) -> bool {
    let p = &out.polygons[f];
    let n = unit(crate::kernel::newell(&out.positions, p).map(f64::from));
    let first = at(out, p[0]);
    let size = p.iter().map(|&v| length(sub(at(out, v), first))).fold(0.0, f64::max);
    p.iter().all(|&v| dot(sub(at(out, v), first), n).abs() <= (size * 1e-4).max(eps * 10.0))
}
