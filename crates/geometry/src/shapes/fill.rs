//! Closed splines as areas: which are outlines and which are holes (even-odd, as Max caps them), and
//! caps with holes triangulated. Evidence: shapes-2027's ExtrudedDonut (28 + 28 points, 56 triangles
//! a cap) and ExtrudedNested (three squares inside each other and one beside them: the volume is
//! the even-odd area).

/// A loop's signed area in the XY plane, positive anticlockwise.
pub fn signed_area(points: &[[f32; 3]]) -> f32 {
    let mut sum = 0.0;
    for k in 0..points.len() {
        let (a, b) = (points[k], points[(k + 1) % points.len()]);
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum / 2.0
}

fn contains(loop_: &[[f32; 3]], p: [f32; 3]) -> bool {
    let mut inside = false;
    for k in 0..loop_.len() {
        let (a, b) = (loop_[k], loop_[(k + 1) % loop_.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            inside = !inside;
        }
    }
    inside
}

/// An outline and the holes directly inside it, as indices into the loops given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub outline: usize,
    pub holes: Vec<usize>,
}

/// Each loop's depth: how many others hold it. Even depths are outlines and odd depths holes.
pub fn depths(loops: &[Vec<[f32; 3]>]) -> Vec<usize> {
    (0..loops.len())
        .map(|i| {
            let Some(&p) = loops[i].first() else { return 0 };
            (0..loops.len()).filter(|&j| j != i && contains(&loops[j], p)).count()
        })
        .collect()
}

/// The loops sorted into outlines with their holes.
pub fn regions(loops: &[Vec<[f32; 3]>]) -> Vec<Region> {
    let depth = depths(loops);
    let mut out: Vec<Region> = (0..loops.len()).filter(|&i| depth[i].is_multiple_of(2)).map(|outline| Region { outline, holes: Vec::new() }).collect();
    for i in (0..loops.len()).filter(|&i| depth[i] % 2 == 1) {
        // The hole's outline holds it and sits one level out.
        if let Some(region) = out.iter_mut().find(|r| depth[r.outline] + 1 == depth[i] && contains(&loops[r.outline], loops[i][0])) {
            region.holes.push(i);
        }
    }
    out
}

/// Triangles over an outline with holes, as corners into `points`: the outline runs anticlockwise
/// and each hole clockwise, joined by bridges and then clipped ear by ear. Each triangle runs
/// anticlockwise. `outline` and `holes` are indices into `points`.
pub fn triangulate(points: &[[f32; 3]], outline: &[u32], holes: &[Vec<u32>]) -> Vec<[u32; 3]> {
    let at = |i: u32| points[i as usize];
    let mut ring: Vec<u32> = outline.to_vec();
    // The holes reaching furthest right join first, so a later bridge never crosses an earlier one.
    let mut order: Vec<&Vec<u32>> = holes.iter().filter(|h| h.len() >= 3).collect();
    order.sort_by(|a, b| {
        let right = |h: &&Vec<u32>| h.iter().map(|&i| at(i)[0]).fold(f32::MIN, f32::max);
        right(b).total_cmp(&right(a))
    });
    for hole in order {
        let start = (0..hole.len()).max_by(|&a, &b| at(hole[a])[0].total_cmp(&at(hole[b])[0])).unwrap_or(0);
        let m = at(hole[start]);
        // The nearest crossing of a ray to +X from the hole's rightmost point.
        let mut best: Option<(f32, usize)> = None;
        for k in 0..ring.len() {
            let (a, b) = (at(ring[k]), at(ring[(k + 1) % ring.len()]));
            if (a[1] > m[1]) != (b[1] > m[1]) {
                let x = a[0] + (m[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if x >= m[0] && best.is_none_or(|(d, _)| x < d) {
                    best = Some((x, if a[0] > b[0] { k } else { (k + 1) % ring.len() }));
                }
            }
        }
        let Some((x, mut join)) = best else { continue };
        // A corner inside the triangle (m, crossing, join) would block the bridge: take the one
        // nearest the ray's direction instead.
        let triangle = [m, [x, m[1], m[2]], at(ring[join])];
        let mut nearest = f32::MAX;
        for (k, &v) in ring.iter().enumerate() {
            let p = at(v);
            if p[0] >= m[0] && in_triangle(p, triangle) && p != triangle[2] {
                let angle = (p[1] - m[1]).abs() / (p[0] - m[0]).max(1e-9);
                if angle < nearest {
                    nearest = angle;
                    join = k;
                }
            }
        }
        // Outline ... join, hole from start round to start, join ...
        let mut next = Vec::with_capacity(ring.len() + hole.len() + 2);
        next.extend_from_slice(&ring[..=join]);
        next.extend((0..=hole.len()).map(|k| hole[(start + k) % hole.len()]));
        next.extend_from_slice(&ring[join..]);
        ring = next;
    }
    clip_ears(points, ring)
}

fn cross2(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn in_triangle(p: [f32; 3], [a, b, c]: [[f32; 3]; 3]) -> bool {
    let (d1, d2, d3) = (cross2(a, b, p), cross2(b, c, p), cross2(c, a, p));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

fn clip_ears(points: &[[f32; 3]], mut ring: Vec<u32>) -> Vec<[u32; 3]> {
    let at = |i: u32| points[i as usize];
    let mut out = Vec::with_capacity(ring.len());
    let mut guard = ring.len() * ring.len() + 8;
    let mut k = 0;
    while ring.len() > 3 && guard > 0 {
        guard -= 1;
        let n = ring.len();
        let (ia, ib, ic) = (ring[(k + n - 1) % n], ring[k % n], ring[(k + 1) % n]);
        let (a, b, c) = (at(ia), at(ib), at(ic));
        let turn = cross2(a, b, c);
        let blocked = turn <= 0.0 || ring.iter().any(|&v| v != ia && v != ib && v != ic && in_triangle(at(v), [a, b, c]));
        // A straight corner, or a dead end along a bridge, has no area and goes at once.
        if turn.abs() < 1e-12 || ia == ic {
            ring.remove(k % n);
            k = k.saturating_sub(1);
            continue;
        }
        if !blocked {
            out.push([ia, ib, ic]);
            ring.remove(k % n);
            k = k.saturating_sub(1);
        } else {
            k = (k + 1) % n;
        }
    }
    if ring.len() == 3 {
        out.push([ring[0], ring[1], ring[2]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(c: f32, r: f32, z: f32, clockwise: bool) -> Vec<[f32; 3]> {
        let mut s = vec![[c - r, -r, z], [c + r, -r, z], [c + r, r, z], [c - r, r, z]];
        if clockwise {
            s.reverse();
        }
        s
    }

    fn area(points: &[[f32; 3]], triangles: &[[u32; 3]]) -> f32 {
        triangles.iter().map(|t| cross2(points[t[0] as usize], points[t[1] as usize], points[t[2] as usize]) / 2.0).sum()
    }

    #[test]
    fn a_hole_leaves_its_area_out() {
        let mut points = square(0.0, 10.0, 0.0, false);
        points.extend(square(0.0, 5.0, 0.0, true));
        let triangles = triangulate(&points, &[0, 1, 2, 3], &[vec![4, 5, 6, 7]]);
        assert_eq!(triangles.len(), 8);
        assert!((area(&points, &triangles) - 300.0).abs() < 1e-3);
    }

    #[test]
    fn two_holes_side_by_side() {
        let mut points = vec![[-20.0, -10.0, 0.0], [20.0, -10.0, 0.0], [20.0, 10.0, 0.0], [-20.0, 10.0, 0.0]];
        points.extend(square(-8.0, 3.0, 0.0, true));
        points.extend(square(8.0, 3.0, 0.0, true));
        let triangles = triangulate(&points, &[0, 1, 2, 3], &[vec![4, 5, 6, 7], vec![8, 9, 10, 11]]);
        assert!((area(&points, &triangles) - (800.0 - 72.0)).abs() < 1e-3);
    }

    #[test]
    fn nesting_is_even_odd() {
        let loops = vec![square(0.0, 20.0, 0.0, false), square(0.0, 10.0, 0.0, false), square(0.0, 5.0, 0.0, false), square(50.0, 10.0, 0.0, false)];
        let regions = regions(&loops);
        assert_eq!(regions, vec![Region { outline: 0, holes: vec![1] }, Region { outline: 2, holes: vec![] }, Region { outline: 3, holes: vec![] }]);
    }
}
