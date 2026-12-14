//! Measures of a mesh's geometry: boxes, polygon normals, and a polygon's own triangulation.

/// A polygon's normal by Newell's method, not made unit: its length is twice the polygon's area, so summing these
/// weights neighbours by area. In f64 from the first corner: summed from the raw f32 points, a sliver far from the origin
/// lost its normal to rounding (each product the size of the coordinates squared, their difference the size of the
/// sliver's area). The one Newell of the crate (an outside review found five, four in f32 from the origin, 2026-12-13).
/// Corners out of range are skipped.
pub(crate) fn newell(positions: &[[f32; 3]], polygon: &[u32]) -> [f32; 3] {
    let Some(&first) = polygon.first() else { return [0.0; 3] };
    let Some(origin) = positions.get(first as usize).map(|q| q.map(f64::from)) else { return [0.0; 3] };
    let at = |v: u32| positions.get(v as usize).map(|q| [0, 1, 2].map(|c| f64::from(q[c]) - origin[c]));
    let mut n = [0.0f64; 3];
    for k in 0..polygon.len() {
        let (Some(a), Some(b)) = (at(polygon[k]), at(polygon[(k + 1) % polygon.len()])) else { continue };
        n[0] += a[1] * b[2] - a[2] * b[1];
        n[1] += a[2] * b[0] - a[0] * b[2];
        n[2] += a[0] * b[1] - a[1] * b[0];
    }
    n.map(|c| c as f32)
}

/// [`newell`] (kept under the name its callers knew).
pub(crate) fn polygon_normal(positions: &[[f32; 3]], polygon: &[u32]) -> [f32; 3] {
    newell(positions, polygon)
}

pub fn bounds(points: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in points {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    (min, max)
}

/// Twice the area under which a triangle in a polygon `size` across, at `reach` from the origin, counts as flat: a
/// ten-millionth of the size squared, and what f32 cannot tell apart there (a point at 10 is stored to about 1e-6, so
/// three points meant on one line can be off it by that: Tri Chamfer's corners on a box 20 across had twice the area
/// 7e-7 where the size alone allowed 4e-7, and drew flat: a wardrobe, 2026-12-11).
pub(crate) fn flat_area(size: f32, reach: f32) -> f32 {
    size * (size * 1e-7 + reach * 1e-6)
}

/// A polygon cut into triangles by ear clipping, as projected onto its average (Newell) plane:
/// the cuts as pairs of corner positions within it, and whether it is flat (every corner within a
/// thousandth of its size of the plane).
pub(crate) fn ear_clip(positions: &[[f32; 3]], polygon: &[u32]) -> (Vec<[u32; 2]>, bool) {
    let n = normalize3(crate::newell(positions, polygon));
    let p = |c: usize| positions[polygon[c] as usize];
    let centre = (0..polygon.len()).fold([0.0f32; 3], |s, c| [0, 1, 2].map(|k| s[k] + p(c)[k] / polygon.len() as f32));
    let (low, high) = bounds(&polygon.iter().map(|&i| positions[i as usize]).collect::<Vec<_>>());
    let size = (0..3).map(|k| high[k] - low[k]).fold(0.0f32, f32::max).max(1e-6);
    let flat = (0..polygon.len()).all(|c| (0..3).map(|k| (p(c)[k] - centre[k]) * n[k]).sum::<f32>().abs() <= size * 1e-3);
    // Two axes in the plane; corners as 2D points.
    let helper = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let u = normalize3(cross3(n, helper));
    let v = cross3(n, u);
    // From the centre, so the 2D points carry no more rounding than the corners do.
    let from_centre = |c: usize| [0, 1, 2].map(|k| p(c)[k] - centre[k]);
    let flat_point: Vec<[f32; 2]> =
        (0..polygon.len()).map(from_centre).map(|q| [(0..3).map(|k| q[k] * u[k]).sum(), (0..3).map(|k| q[k] * v[k]).sum()]).collect();
    let reach = (0..3).map(|k| low[k].abs().max(high[k].abs())).fold(0.0f32, f32::max);
    let turn = |a: usize, b: usize, c: usize| {
        let (pa, pb, pc) = (flat_point[a], flat_point[b], flat_point[c]);
        (pb[0] - pa[0]) * (pc[1] - pb[1]) - (pb[1] - pa[1]) * (pc[0] - pb[0])
    };
    let mut left: Vec<usize> = (0..polygon.len()).collect();
    let mut cuts = Vec::new();
    let mut at = 0;
    let mut tries = 0;
    while left.len() > 3 {
        let m = left.len();
        let (a, b, c) = (left[(at + m - 1) % m], left[at % m], left[(at + 1) % m]);
        // A corner inside the would-be ear, or on its sides (a corner on the cut, as an L's inner
        // corner lies on the cut across from it), stops it; one at the same place as a, b or c
        // does not.
        let eps = flat_area(size, reach);
        let same =
            |q: usize, r: usize| (flat_point[q][0] - flat_point[r][0]).abs() <= size * 1e-6 && (flat_point[q][1] - flat_point[r][1]).abs() <= size * 1e-6;
        let ear = turn(a, b, c) > eps
            && !left.iter().any(|&q| {
                q != a
                    && q != b
                    && q != c
                    && !same(q, a)
                    && !same(q, b)
                    && !same(q, c)
                    && turn(a, b, q) >= -eps
                    && turn(b, c, q) >= -eps
                    && turn(c, a, q) >= -eps
            });
        // A polygon with no ear left (twisted beyond its plane) is fanned from what remains.
        if ear || tries > m {
            cuts.push([a as u32, c as u32]);
            left.remove(at % m);
            tries = 0;
        } else {
            at += 1;
            tries += 1;
        }
    }
    (cuts, flat)
}

pub(crate) fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { v.map(|c| c / l) } else { v }
}
