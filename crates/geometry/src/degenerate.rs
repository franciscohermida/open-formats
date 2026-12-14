//! Degenerate Dissolve, as Blender's (2026-12-13): the hairline slivers a Boolean leaves where two
//! surfaces nearly meet (a part flush on a face, a cut's wall a few µm off a facet's edge) taken out, so a bevel above
//! has nothing narrowed to nothing to fold over. Three moves, each within the distance:
//!
//! - an edge shorter than it, and under half the next shortest edge of the polygons on it, collapsed onto the end that
//!   stays (a curve's facets are short alike and stay: a slot's rounded end under a Chamfer);
//! - a polygon narrower than it (twice its area over its perimeter) joined to the neighbour within a degree of its
//!   plane, over the run of edges they share;
//! - one with no such neighbour closed up: two of its corners welded, or a triangle's tip put into the polygon across
//!   its base. A narrow piece of a flat face (beside a polygon in exactly its plane) is left: it is no fault.
//!
//! Points marked fixed never move: the Boolean fixes its operands' own corners, so a small feature an operand has (a
//! groove, a chamfer) is not welded away; a bevel fixes every point off its chosen edges.

use std::collections::{HashMap, HashSet};

use crate::Mesh;

/// A corner: its vertex, the polygon it came from and its place there (for the maps).
type Corner = (u32, usize, usize);

fn at(m: &Mesh, v: u32) -> [f64; 3] {
    m.positions[v as usize].map(f64::from)
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// A ring's normal (Newell's, not unit) and its perimeter.
fn shape(m: &Mesh, ring: &[Corner]) -> ([f64; 3], f64) {
    let o = at(m, ring[0].0);
    let mut n = [0.0; 3];
    let mut perimeter = 0.0;
    for k in 0..ring.len() {
        let (a, b) = (at(m, ring[k].0), at(m, ring[(k + 1) % ring.len()].0));
        let c = cross(sub(a, o), sub(b, o));
        n = [n[0] + c[0], n[1] + c[1], n[2] + c[2]];
        perimeter += length(sub(b, a));
    }
    (n, perimeter)
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// Dissolves `mesh`'s degenerate pieces at `distance` (the module's three moves, round after round until none is left).
/// `fixed` marks the points that may not move (points past its end may). Returns, for each
/// polygon left, the polygon it was (a joined one keeps the larger's). Maps, material ids and smoothing groups follow;
/// a polygon that changed loses its stored triangulation. Points no polygon uses any more are dropped, and the rest
/// renumbered: [`Dissolved::points`] says where each went.
pub fn dissolve(mesh: &mut Mesh, fixed: &[bool], distance: f32) -> Dissolved {
    dissolve_with(mesh, fixed, distance, true)
}

/// [`dissolve`]; without `coplanar`, a narrow polygon is not joined to one in exactly its plane (a bevel joins those
/// itself, over its unchosen edges alone).
fn dissolve_with(mesh: &mut Mesh, fixed: &[bool], distance: f32, coplanar: bool) -> Dissolved {
    let d = f64::from(distance);
    let mut rings: Vec<Option<Vec<Corner>>> =
        mesh.polygons.iter().enumerate().map(|(f, p)| Some(p.iter().enumerate().map(|(k, &v)| (v, f, k)).collect())).collect();
    let movable = |v: u32| !fixed.get(v as usize).copied().unwrap_or(false);
    let mut changed = vec![false; rings.len()];
    let mut onto: Vec<u32> = (0..mesh.positions.len() as u32).collect();
    for _ in 0..32 {
        let welded = weld(mesh, &mut rings, &mut changed, &mut onto, d, &movable);
        let joined = join_narrow(mesh, &mut rings, &mut changed, d, coplanar);
        let zipped = !welded && !joined && zip(mesh, &mut rings, &mut changed, &mut onto, d, &movable);
        if !welded && !joined && !zipped {
            break;
        }
    }
    let kept: Vec<(usize, Vec<Corner>)> = rings.into_iter().enumerate().filter_map(|(f, r)| r.map(|r| (f, r))).collect();
    for map in mesh.maps_mut() {
        let faces = std::mem::take(&mut map.faces);
        map.faces = kept.iter().map(|(_, r)| r.iter().map(|&(_, g, k)| faces.get(g).and_then(|u| u.get(k)).copied().unwrap_or(0)).collect()).collect();
    }
    if !mesh.normals.is_empty() {
        let normals = std::mem::take(&mut mesh.normals);
        mesh.normals =
            kept.iter().map(|(_, r)| r.iter().map(|&(_, g, k)| normals.get(g).and_then(|u| u.get(k)).copied().unwrap_or([0.0, 0.0, 1.0])).collect()).collect();
    }
    if !mesh.materials.is_empty() {
        mesh.materials = kept.iter().map(|(f, _)| mesh.materials.get(*f).copied().unwrap_or(0)).collect();
    }
    if !mesh.smoothing.is_empty() {
        mesh.smoothing = kept.iter().map(|(f, _)| mesh.smoothing.get(*f).copied().unwrap_or(0)).collect();
    }
    if !mesh.diagonals.is_empty() {
        mesh.diagonals = kept.iter().map(|(f, _)| if changed[*f] { Vec::new() } else { mesh.diagonals.get(*f).cloned().unwrap_or_default() }).collect();
    }
    let polygons: Vec<usize> = kept.iter().map(|(f, _)| *f).collect();
    mesh.polygons = kept.into_iter().map(|(_, r)| r.into_iter().map(|c| c.0).collect()).collect();
    let mut points: Vec<u32> = (0..mesh.positions.len() as u32).collect();
    if changed.iter().any(|&c| c) {
        let new = compact(mesh);
        points = (0..onto.len())
            .map(|v| {
                let mut w = v;
                while onto[w] as usize != w {
                    w = onto[w] as usize;
                }
                new[w]
            })
            .collect();
    }
    Dissolved { polygons, points }
}

/// What [`dissolve`] did: for each polygon left, the polygon it was; for each point, its number now (`u32::MAX` when
/// nothing uses it), a point collapsed onto another taking that one's.
pub struct Dissolved {
    pub polygons: Vec<usize>,
    pub points: Vec<u32>,
}

/// One round of short edges collapsed, the shortest first, each point touched once a round. True when one was.
fn weld(mesh: &Mesh, rings: &mut [Option<Vec<Corner>>], changed: &mut [bool], onto: &mut [u32], d: f64, movable: &dyn Fn(u32) -> bool) -> bool {
    let mut owners: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    let mut neighbours: HashMap<u32, HashSet<u32>> = HashMap::new();
    let mut holding: HashMap<u32, Vec<usize>> = HashMap::new();
    for (f, r) in rings.iter().enumerate() {
        let Some(r) = r else { continue };
        for k in 0..r.len() {
            let (a, b) = (r[k].0, r[(k + 1) % r.len()].0);
            owners.entry(key(a, b)).or_default().push(f);
            neighbours.entry(a).or_default().insert(b);
            neighbours.entry(b).or_default().insert(a);
            holding.entry(a).or_default().push(f);
        }
    }
    let mut short: Vec<(f64, (u32, u32))> =
        owners.keys().map(|&(a, b)| (length(sub(at(mesh, a), at(mesh, b))), (a, b))).filter(|&(l, (a, b))| l < d && (movable(a) || movable(b))).collect();
    short.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let mut touched: HashSet<u32> = HashSet::new();
    let mut any = false;
    for (_, (a, b)) in short {
        if touched.contains(&a) || touched.contains(&b) {
            continue;
        }
        let Some(fs) = owners.get(&(a, b)) else { continue };
        if fs.len() != 2 {
            continue;
        }
        // Short against the polygons it is on: under half their next shortest edge. A curve's facets are all short alike
        // (a slot's rounded end, 0.2 mm a facet under a 2 mm Chamfer) and stay; a sliver's end is short between long sides.
        // Edges under a twentieth of the distance are slivers' ends too and don't count: two in one polygon (0.4 and 0.6 µm,
        // where the mirror cover's pocket corner met its chamfer row, 2026-12-14) each kept the other.
        let here = length(sub(at(mesh, a), at(mesh, b)));
        let others = fs
            .iter()
            .filter_map(|&f| rings[f].as_ref())
            .flat_map(|r| (0..r.len()).map(move |k| (r[k].0, r[(k + 1) % r.len()].0)))
            .filter(|&(x, y)| key(x, y) != (a, b))
            .map(|(x, y)| length(sub(at(mesh, x), at(mesh, y))))
            .filter(|&l| l >= d * 0.05)
            .fold(f64::MAX, f64::min);
        if here >= others * 0.5 {
            continue;
        }
        // The point that goes: one that may move, onto one that stays when there is one.
        let (keep, gone) = if !movable(a) { (a, b) } else { (b, a) };
        // Every polygon holding both must hold them as this edge, and the points beside both must be the third
        // corners of triangles on it: else two edges become one, shared by four polygons.
        let both: Vec<usize> = holding[&gone].iter().copied().filter(|f| holding[&keep].contains(f)).collect();
        if both.iter().any(|f| !fs.contains(f)) {
            continue;
        }
        let thirds: HashSet<u32> =
            fs.iter().filter_map(|&f| rings[f].as_ref().filter(|r| r.len() == 3).and_then(|r| r.iter().map(|c| c.0).find(|&v| v != a && v != b))).collect();
        if neighbours[&a].intersection(&neighbours[&b]).any(|v| !thirds.contains(v)) {
            continue;
        }
        // A polygon left as a triangle on this edge goes; the two polygons beside it then share its other edges.
        for &f in &holding[&gone] {
            let Some(r) = rings[f].as_mut() else { continue };
            if both.contains(&f) {
                r.retain(|c| c.0 != gone);
            } else {
                for c in r.iter_mut().filter(|c| c.0 == gone) {
                    c.0 = keep;
                }
            }
            changed[f] = true;
            if r.len() < 3 {
                rings[f] = None;
            }
        }
        onto[gone as usize] = keep;
        touched.extend(neighbours[&a].iter().chain(&neighbours[&b]).copied());
        touched.insert(a);
        touched.insert(b);
        any = true;
    }
    any
}

/// Polygons narrower than `d` joined to the neighbour whose plane is theirs within a degree (the nearest; without
/// `coplanar`, not one exactly in it), over the one run of edges they share, its inner points on these two alone. True
/// when one was.
fn join_narrow(mesh: &Mesh, rings: &mut [Option<Vec<Corner>>], changed: &mut [bool], d: f64, coplanar: bool) -> bool {
    let mut holders: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut owners: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, r) in rings.iter().enumerate() {
        let Some(r) = r else { continue };
        for k in 0..r.len() {
            owners.entry(key(r[k].0, r[(k + 1) % r.len()].0)).or_default().push(f);
        }
    }
    for (f, r) in rings.iter().enumerate() {
        for c in r.iter().flatten() {
            holders.entry(c.0).or_default().push(f);
        }
    }
    let unit = |n: [f64; 3]| {
        let l = length(n);
        if l > 0.0 { n.map(|c| c / l) } else { n }
    };
    let mut narrow: Vec<(f64, usize)> = rings
        .iter()
        .enumerate()
        .filter_map(|(f, r)| {
            let (n, perimeter) = shape(mesh, r.as_ref()?);
            let width = length(n) / perimeter.max(f64::MIN_POSITIVE);
            (width < d).then_some((width, f))
        })
        .collect();
    narrow.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let mut any = false;
    let mut touched: HashSet<usize> = HashSet::new();
    for (_, f) in narrow {
        if touched.contains(&f) {
            continue;
        }
        let Some(r) = rings[f].clone() else { continue };
        let n = unit(shape(mesh, &r).0);
        let rl = r.len();
        // The neighbour across each edge, how flat against it, and the run of edges they share: one run, its inner points
        // on these two polygons alone (they go with the edges between them).
        let mut best: Option<(f64, usize, usize, usize)> = None;
        for k in 0..rl {
            let Some(fs) = owners.get(&key(r[k].0, r[(k + 1) % rl].0)) else { continue };
            let [x, y] = fs[..] else { continue };
            let g = if x == f { y } else { x };
            if g == f || touched.contains(&g) || best.is_some_and(|b| b.1 == g) {
                continue;
            }
            let Some(rg) = rings[g].as_ref() else { continue };
            let on: Vec<bool> = (0..rl).map(|j| owners.get(&key(r[j].0, r[(j + 1) % rl].0)).is_some_and(|o| o.contains(&g))).collect();
            let m = on.iter().filter(|&&s| s).count();
            if m == rl {
                continue;
            }
            // The run starts after an edge not shared.
            let Some(k0) = (0..rl).find(|&j| on[j] && !on[(j + rl - 1) % rl]) else { continue };
            if (0..m).any(|i| !on[(k0 + i) % rl]) {
                continue;
            }
            if (1..m).any(|i| holders.get(&r[(k0 + i) % rl].0).is_none_or(|h| h.iter().any(|&o| o != f && o != g))) {
                continue;
            }
            let alike = dot(n, unit(shape(mesh, rg).0));
            if alike > 1.0f64.to_radians().cos() && (coplanar || alike < 1.0 - 1e-9) && best.is_none_or(|b| alike > b.0) {
                best = Some((alike, g, k0, m));
            }
        }
        let Some((_, g, k0, m)) = best else { continue };
        let q = rings[g].clone().unwrap();
        let ql = q.len();
        let (start, end) = (r[k0].0, r[(k0 + m) % rl].0);
        // g runs the shared run backwards, end -> start; joined: g from start round to end, then f from after end round to
        // before start.
        let Some(jx) = (0..ql).find(|&j| q[j].0 == end && q[(j + m) % ql].0 == start) else { continue };
        let mut joined: Vec<Corner> = (0..=ql - m).map(|i| q[(jx + m + i) % ql]).collect();
        joined.extend((1..rl - m).map(|i| r[(k0 + m + i) % rl]));
        let mut seen = HashSet::new();
        if joined.len() < 3 || !joined.iter().all(|c| seen.insert(c.0)) {
            continue;
        }
        rings[g] = Some(joined);
        rings[f] = None;
        changed[g] = true;
        touched.insert(f);
        touched.insert(g);
        any = true;
    }
    any
}

/// Points no polygon uses dropped, and the polygons renumbered; returns each old point's new number.
fn compact(mesh: &mut Mesh) -> Vec<u32> {
    let mut new = vec![u32::MAX; mesh.positions.len()];
    let mut positions = Vec::new();
    for p in &mut mesh.polygons {
        for v in p.iter_mut() {
            if new[*v as usize] == u32::MAX {
                new[*v as usize] = positions.len() as u32;
                positions.push(mesh.positions[*v as usize]);
            }
            *v = new[*v as usize];
        }
    }
    mesh.positions = positions;
    new
}

/// How far, as a share of a bevel's amount (Chamfer) or width (Smart Bevel), the points on its chosen edges may move to
/// take out the slivers along them ([`dissolve_along`]): on a mirror lamp cover (a 0.8 mm Chamfer over a
/// Boolean's 1 to 40 µm slivers), closed from 0.075 to 0.1 of it, every other test piece too; at 0.05 it kept 3 open edges,
/// and at 0.15 its Smart Bevel opened and a chamfered box's segment sweep moved at 7 length segments.
pub(crate) const BEVEL_SHARE: f32 = 0.1;

/// For a bevel: the slivers along its chosen edges taken out (what narrows to nothing collapses), only points on a
/// chosen edge moving, at most `distance`; `selected` renumbered with the mesh.
/// What the bevel rounds off anyway is all that moves, so the shape away from the chosen edges is the input's.
pub(crate) fn dissolve_along(mesh: &mut Mesh, selected: &mut HashSet<(u32, u32)>, distance: f32) {
    if selected.is_empty() || distance <= 0.0 {
        return;
    }
    let mut fixed = vec![true; mesh.positions.len()];
    for &(a, b) in selected.iter() {
        fixed[a as usize] = false;
        fixed[b as usize] = false;
    }
    let done = dissolve_with(mesh, &fixed, distance, false);
    let mut edges: HashSet<(u32, u32)> = HashSet::new();
    for p in &mesh.polygons {
        for k in 0..p.len() {
            edges.insert(key(p[k], p[(k + 1) % p.len()]));
        }
    }
    *selected = selected
        .iter()
        .map(|&(a, b)| key(done.points[a as usize], done.points[b as usize]))
        .filter(|&(a, b)| a != b && b != u32::MAX && edges.contains(&(a, b)))
        .collect();
}

/// A ring with its repeats taken out: a corner the same point as the one before, and a spike (out to a point and
/// straight back). `None` when fewer than three corners are left.
fn tidy(mut r: Vec<Corner>) -> Option<Vec<Corner>> {
    loop {
        let n = r.len();
        if n < 3 {
            return None;
        }
        if let Some(k) = (0..n).find(|&k| r[k].0 == r[(k + 1) % n].0) {
            r.remove((k + 1) % n);
            continue;
        }
        if let Some(k) = (0..n).find(|&k| r[(k + n - 1) % n].0 == r[(k + 1) % n].0) {
            // x, y, x: y and the second x go.
            let (y, x2) = (k, (k + 1) % n);
            let (first, second) = (y.max(x2), y.min(x2));
            r.remove(first);
            r.remove(second);
            continue;
        }
        return Some(r);
    }
}

/// Whether the polygons `near` (every one through `points`) leave each edge through `points` on exactly two polygons,
/// run opposite ways, and none through a point twice.
fn sound(rings: &[Option<Vec<Corner>>], near: &[usize], points: &[u32]) -> bool {
    let mut runs: HashMap<(u32, u32), i32> = HashMap::new();
    for r in near.iter().filter_map(|&g| rings[g].as_ref()) {
        if !r.iter().any(|c| points.contains(&c.0)) {
            continue;
        }
        let mut seen = HashSet::new();
        if !r.iter().all(|c| seen.insert(c.0)) {
            return false;
        }
        for k in 0..r.len() {
            let (a, b) = (r[k].0, r[(k + 1) % r.len()].0);
            if points.contains(&a) || points.contains(&b) {
                *runs.entry((a, b)).or_default() += 1;
            }
        }
    }
    runs.iter().all(|(&(a, b), &n)| n == 1 && runs.get(&(b, a)) == Some(&1))
}

/// Narrow polygons no neighbour lies flat against, closed up: two of their corners within `d` of each other welded
/// (one that may move onto the other), or a triangle whose tip is within `d` of its base taken out, the tip put into
/// the polygon across the base. Each tried, and kept only when every edge it touches is left on two polygons. True
/// when one was.
fn zip(mesh: &Mesh, rings: &mut [Option<Vec<Corner>>], changed: &mut [bool], onto: &mut [u32], d: f64, movable: &dyn Fn(u32) -> bool) -> bool {
    let mut holders: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut across: HashMap<(u32, u32), usize> = HashMap::new();
    for (f, r) in rings.iter().enumerate() {
        let Some(r) = r else { continue };
        for k in 0..r.len() {
            holders.entry(r[k].0).or_default().push(f);
            across.insert((r[k].0, r[(k + 1) % r.len()].0), f);
        }
    }
    let mut narrow: Vec<(f64, usize)> = rings
        .iter()
        .enumerate()
        .filter_map(|(f, r)| {
            let (n, perimeter) = shape(mesh, r.as_ref()?);
            let width = length(n) / perimeter.max(f64::MIN_POSITIVE);
            (width < d).then_some((width, f))
        })
        .collect();
    narrow.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let unit = |n: [f64; 3]| {
        let l = length(n);
        if l > 0.0 { n.map(|c| c / l) } else { n }
    };
    // The polygons through any of `points` (as they were at the start of the round).
    let near = |points: &[u32]| -> Vec<usize> {
        let mut out: Vec<usize> = points.iter().flat_map(|v| holders.get(v).into_iter().flatten().copied()).collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    let mut touched: HashSet<usize> = HashSet::new();
    let mut any = false;
    for (_, f) in narrow {
        let Some(r) = rings[f].clone() else { continue };
        let around = near(&r.iter().map(|c| c.0).collect::<Vec<_>>());
        if around.iter().any(|g| touched.contains(g)) {
            continue;
        }
        // A narrow piece of a flat face (beside a polygon in exactly its plane: a cap cut round its holes) is no fault.
        let n = unit(shape(mesh, &r).0);
        let beside_flat = (0..r.len()).any(|k| {
            across.get(&(r[(k + 1) % r.len()].0, r[k].0)).and_then(|&g| rings[g].as_ref()).is_some_and(|q| dot(n, unit(shape(mesh, q).0)) > 1.0 - 1e-9)
        });
        if beside_flat {
            continue;
        }
        // Two corners within d, and nearer than half its shortest edge between other corners (a curve's narrow facet has
        // its ends as near as its short edges are long, and stays): the nearest pair first.
        let rl = r.len();
        let edges: Vec<f64> = (0..rl).map(|k| length(sub(at(mesh, r[k].0), at(mesh, r[(k + 1) % rl].0)))).collect();
        let mut pairs: Vec<(f64, u32, u32)> = Vec::new();
        for i in 0..rl {
            for j in i + 1..rl {
                let (u, v) = (r[i].0, r[j].0);
                let l = length(sub(at(mesh, u), at(mesh, v)));
                let shortest = (0..rl).filter(|&k| k != i && k != j && (k + 1) % rl != j && (k + 1) % rl != i).map(|k| edges[k]).fold(f64::MAX, f64::min);
                if u != v && l < d && l < shortest * 0.5 && (movable(u) || movable(v)) {
                    pairs.push((l, u, v));
                }
            }
        }
        pairs.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut done = false;
        for (_, u, v) in pairs {
            let (keep, gone) = if !movable(u) { (u, v) } else { (v, u) };
            let both = near(&[keep, gone]);
            let before: Vec<(usize, Option<Vec<Corner>>)> = both.iter().map(|&g| (g, rings[g].clone())).collect();
            for &g in &both {
                let Some(q) = rings[g].take() else { continue };
                rings[g] = tidy(q.into_iter().map(|c| if c.0 == gone { (keep, c.1, c.2) } else { c }).collect());
            }
            if sound(rings, &both, &[keep]) {
                for &g in &both {
                    changed[g] = true;
                }
                onto[gone as usize] = keep;
                touched.extend(around.iter().chain(&both).copied());
                done = true;
                break;
            }
            for (g, q) in before {
                rings[g] = q;
            }
        }
        if done {
            any = true;
            continue;
        }
        // A triangle whose tip is within d of its base, and near it against its sides.
        if rl != 3 {
            continue;
        }
        for k in 0..3 {
            let (x, y, m) = (r[k].0, r[(k + 1) % 3].0, r[(k + 2) % 3].0);
            let (px, py, pm) = (at(mesh, x), at(mesh, y), at(mesh, m));
            let base = sub(py, px);
            let t = dot(sub(pm, px), base) / dot(base, base).max(f64::MIN_POSITIVE);
            let off = length(sub(pm, [px[0] + base[0] * t, px[1] + base[1] * t, px[2] + base[2] * t]));
            if !(0.0..=1.0).contains(&t) || off >= d || off >= 0.25 * length(sub(pm, px)).min(length(sub(pm, py))) {
                continue;
            }
            // The polygon across the base runs y -> x.
            let Some(&g) = across.get(&(y, x)) else { continue };
            if g == f || rings[g].is_none() {
                continue;
            }
            let all = near(&[x, y, m]);
            let before = (rings[f].clone(), rings[g].clone());
            let mut grown = rings[g].clone().unwrap();
            let j = (0..grown.len()).find(|&j| grown[j].0 == y && grown[(j + 1) % grown.len()].0 == x).unwrap();
            // The new corner carries the map and normal of the tip's corner in the triangle.
            grown.insert(j + 1, r[(k + 2) % 3]);
            rings[g] = Some(grown);
            rings[f] = None;
            if sound(rings, &all, &[x, y, m]) {
                changed[g] = true;
                touched.extend(around.iter().chain(&all).copied());
                any = true;
                break;
            }
            (rings[f], rings[g]) = before;
        }
    }
    any
}
