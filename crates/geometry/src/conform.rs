//! Conform: where points land on a target surface, along a direction or at the nearest point. The search is a
//! bounding-volume tree over the target's triangles; what to do with a landing (stand off it, take the target's
//! attributes there) is the caller's. Ours:
//! Max's Conform is a compound object with a different contract.

/// Where a point landed: the triangle (its index in the target's list), the point's weights on that triangle's three
/// corners, the point itself, and the triangle's unit normal turned to face where the point came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landing {
    pub triangle: u32,
    pub weights: [f32; 3],
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

/// A target surface ready for queries.
pub struct Surface {
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    nodes: Vec<Node>,
    /// Triangle numbers in leaf order.
    order: Vec<u32>,
    /// Each triangle's centre, for building.
    centres: Vec<[f32; 3]>,
}

/// How the tree is split as it is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// Halves by count along the longest side.
    Median,
    /// Binned surface-area heuristic (Wald, 2007): twelve bins along the widest spread of centres, the split that costs
    /// least by the areas of the boxes either side.
    Sah,
}

#[derive(Debug, Clone, Copy)]
struct Node {
    low: [f32; 3],
    high: [f32; 3],
    /// Leaf: its first triangle in `order` and how many; inner: its first child (the second follows) and 0.
    start: u32,
    count: u32,
}

const LEAF: usize = 4;

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt();
    if l > 0.0 { v.map(|c| c / l) } else { v }
}

impl Surface {
    /// The box round every triangle; empty (zeros) for none.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        self.nodes.first().map_or(([0.0; 3], [0.0; 3]), |n| (n.low, n.high))
    }

    /// Split by the median, the quicker to build (the default everywhere; `with_split` takes `Split::Sah`).
    pub fn new(positions: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>) -> Self {
        Self::with_split(positions, triangles, Split::Median)
    }

    /// As `new`, with the tree split as asked. A surface kept for many queries takes `Split::Sah`: twice as long to
    /// build, up to twice as fast to search on an uneven scene.
    pub fn with_split(positions: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>, split: Split) -> Self {
        let triangles: Vec<[u32; 3]> = triangles.into_iter().filter(|t| t.iter().all(|&i| (i as usize) < positions.len())).collect();
        let centres = triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| positions[i as usize]);
                [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0)
            })
            .collect();
        let mut surface = Surface { positions, order: (0..triangles.len() as u32).collect(), triangles, nodes: Vec::new(), centres };
        if !surface.triangles.is_empty() {
            surface.nodes.push(Node { low: [0.0; 3], high: [0.0; 3], start: 0, count: 0 });
            surface.build(0, 0, surface.order.len(), split);
        }
        surface
    }

    fn corners(&self, t: u32) -> [[f32; 3]; 3] {
        self.triangles[t as usize].map(|i| self.positions[i as usize])
    }

    fn build(&mut self, node: usize, start: usize, end: usize, split: Split) {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &t in &self.order[start..end] {
            for p in self.corners(t) {
                for k in 0..3 {
                    low[k] = low[k].min(p[k]);
                    high[k] = high[k].max(p[k]);
                }
            }
        }
        self.nodes[node].low = low;
        self.nodes[node].high = high;
        if end - start <= LEAF {
            self.nodes[node].start = start as u32;
            self.nodes[node].count = (end - start) as u32;
            return;
        }
        let sah = match split {
            Split::Sah => self.sah_split(start, end),
            Split::Median => None,
        };
        let middle = sah.unwrap_or_else(|| {
            // Split in two halves along the longest side, by the triangles' centres.
            let axis = (0..3).max_by(|&a, &b| (high[a] - low[a]).total_cmp(&(high[b] - low[b]))).unwrap_or(0);
            let middle = start + (end - start) / 2;
            let centres = &self.centres;
            self.order[start..end].select_nth_unstable_by(middle - start, |&a, &b| centres[a as usize][axis].total_cmp(&centres[b as usize][axis]));
            middle
        });
        let first = self.nodes.len();
        self.nodes.push(Node { low: [0.0; 3], high: [0.0; 3], start: 0, count: 0 });
        self.nodes.push(Node { low: [0.0; 3], high: [0.0; 3], start: 0, count: 0 });
        self.nodes[node].start = first as u32;
        self.nodes[node].count = 0;
        self.build(first, start, middle, split);
        self.build(first + 1, middle, end, split);
    }

    /// The binned-SAH split of `order[start..end]`, partitioned in place: its middle, or None when the centres don't
    /// spread or every triangle falls on one side (the median split takes over).
    fn sah_split(&mut self, start: usize, end: usize) -> Option<usize> {
        const BINS: usize = 12;
        let (mut cl, mut ch) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &t in &self.order[start..end] {
            let c = self.centres[t as usize];
            for k in 0..3 {
                cl[k] = cl[k].min(c[k]);
                ch[k] = ch[k].max(c[k]);
            }
        }
        let axis = (0..3).max_by(|&a, &b| (ch[a] - cl[a]).total_cmp(&(ch[b] - cl[b])))?;
        let extent = ch[axis] - cl[axis];
        if extent <= 0.0 {
            return None;
        }
        let bin_of = |c: [f32; 3]| (((c[axis] - cl[axis]) / extent * BINS as f32) as usize).min(BINS - 1);
        type Bounds = ([f32; 3], [f32; 3]);
        const EMPTY: Bounds = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut count = [0usize; BINS];
        let mut boxes = [EMPTY; BINS];
        for &t in &self.order[start..end] {
            let b = bin_of(self.centres[t as usize]);
            count[b] += 1;
            for p in self.corners(t) {
                let (low, high) = &mut boxes[b];
                for (k, &x) in p.iter().enumerate() {
                    low[k] = low[k].min(x);
                    high[k] = high[k].max(x);
                }
            }
        }
        let area = |(l, h): Bounds| {
            let d = [h[0] - l[0], h[1] - l[1], h[2] - l[2]];
            if d[0] < 0.0 { 0.0 } else { d[0] * d[1] + d[1] * d[2] + d[2] * d[0] }
        };
        let grow = |a: Bounds, b: Bounds| -> Bounds { ([0, 1, 2].map(|k| a.0[k].min(b.0[k])), [0, 1, 2].map(|k| a.1[k].max(b.1[k]))) };
        let mut left = [0.0f32; BINS];
        let (mut acc, mut n) = (EMPTY, 0usize);
        for i in 0..BINS - 1 {
            n += count[i];
            acc = grow(acc, boxes[i]);
            left[i] = n as f32 * area(acc);
        }
        let (mut best, mut best_cost) = (0usize, f32::MAX);
        let (mut acc, mut n) = (EMPTY, 0usize);
        for i in (1..BINS).rev() {
            n += count[i];
            acc = grow(acc, boxes[i]);
            let cost = left[i - 1] + n as f32 * area(acc);
            if cost < best_cost {
                best_cost = cost;
                best = i;
            }
        }
        let mut middle = start;
        for i in start..end {
            if bin_of(self.centres[self.order[i] as usize]) < best {
                self.order.swap(middle, i);
                middle += 1;
            }
        }
        (middle != start && middle != end).then_some(middle)
    }

    /// The first triangle the segment from `from` along `direction` (not unit) for `length` times its length meets.
    pub fn first_along(&self, from: [f32; 3], direction: [f32; 3], length: f32) -> Option<Landing> {
        let mut best: Option<(f32, Landing)> = None;
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            let Some(node) = self.nodes.get(n) else { continue };
            if !slab(node, from, direction, best.map_or(length, |b| b.0)) {
                continue;
            }
            if node.count == 0 {
                // The child the segment enters first goes on last, so it is searched first and can shorten the segment
                // before the other is tried.
                let (a, b) = (node.start as usize, node.start as usize + 1);
                if entry(&self.nodes[a], from, direction) <= entry(&self.nodes[b], from, direction) {
                    stack.push(b);
                    stack.push(a);
                } else {
                    stack.push(a);
                    stack.push(b);
                }
                continue;
            }
            for &t in &self.order[node.start as usize..(node.start + node.count) as usize] {
                let [a, b, c] = self.corners(t);
                // Möller–Trumbore.
                let (e1, e2) = (sub(b, a), sub(c, a));
                let h = cross(direction, e2);
                let det = dot(e1, h);
                if det.abs() < 1e-12 {
                    continue;
                }
                let s = sub(from, a);
                let u = dot(s, h) / det;
                let q = cross(s, e1);
                let v = dot(direction, q) / det;
                let at = dot(e2, q) / det;
                if u < -1e-6 || v < -1e-6 || u + v > 1.0 + 1e-6 || at < 0.0 || at > best.map_or(length, |b| b.0) {
                    continue;
                }
                // At the same distance, the lower triangle number: a landing on a shared edge then doesn't depend on
                // how the tree was split.
                if best.is_some_and(|b| at == b.0 && t > b.1.triangle) {
                    continue;
                }
                let point = [0, 1, 2].map(|k| from[k] + direction[k] * at);
                let mut normal = unit(cross(e1, e2));
                if dot(normal, direction) > 0.0 {
                    normal = normal.map(|c| -c);
                }
                best = Some((at, Landing { triangle: t, weights: [1.0 - u - v, u, v], point, normal }));
            }
        }
        best.map(|b| b.1)
    }

    /// How far `p` is from node `n`'s box (0 inside it).
    fn distance_to(&self, n: usize, p: [f32; 3]) -> f32 {
        let node = &self.nodes[n];
        (0..3).map(|k| (node.low[k] - p[k]).max(0.0).max(p[k] - node.high[k]).powi(2)).sum::<f32>().sqrt()
    }

    /// The nearest point on the surface to `p`, within `reach`.
    pub fn nearest(&self, p: [f32; 3], reach: f32) -> Option<Landing> {
        let mut best: Option<(f32, Landing)> = None;
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            let Some(node) = self.nodes.get(n) else { continue };
            let limit = best.map_or(reach, |b| b.0);
            if self.distance_to(n, p) > limit {
                continue;
            }
            if node.count == 0 {
                // The nearer child last, so it is searched first and the farther one is often passed over.
                let (a, b) = (node.start as usize, node.start as usize + 1);
                if self.distance_to(a, p) <= self.distance_to(b, p) {
                    stack.push(b);
                    stack.push(a);
                } else {
                    stack.push(a);
                    stack.push(b);
                }
                continue;
            }
            for &t in &self.order[node.start as usize..(node.start + node.count) as usize] {
                let [a, b, c] = self.corners(t);
                let (point, weights) = closest_on_triangle(p, a, b, c);
                let d = dot(sub(p, point), sub(p, point)).sqrt();
                if d <= best.map_or(reach, |b| b.0) && !best.is_some_and(|b| d == b.0 && t > b.1.triangle) {
                    let mut normal = unit(cross(sub(b, a), sub(c, a)));
                    if dot(normal, sub(p, point)) < 0.0 {
                        normal = normal.map(|c| -c);
                    }
                    best = Some((d, Landing { triangle: t, weights, point, normal }));
                }
            }
        }
        best.map(|b| b.1)
    }
}

/// Where along the line the box starts (for ordering children; not a hit test).
fn entry(node: &Node, from: [f32; 3], direction: [f32; 3]) -> f32 {
    let mut near = f32::MIN;
    for k in 0..3 {
        if direction[k].abs() >= 1e-12 {
            let (t1, t2) = ((node.low[k] - from[k]) / direction[k], (node.high[k] - from[k]) / direction[k]);
            near = near.max(t1.min(t2));
        }
    }
    near
}

/// Whether the segment meets the box before `length`.
fn slab(node: &Node, from: [f32; 3], direction: [f32; 3], length: f32) -> bool {
    let (mut near, mut far) = (0.0f32, length);
    for k in 0..3 {
        if direction[k].abs() < 1e-12 {
            if from[k] < node.low[k] || from[k] > node.high[k] {
                return false;
            }
            continue;
        }
        let (t1, t2) = ((node.low[k] - from[k]) / direction[k], (node.high[k] - from[k]) / direction[k]);
        near = near.max(t1.min(t2));
        far = far.min(t1.max(t2));
        if near > far + 1e-6 {
            return false;
        }
    }
    true
}

/// The closest point of triangle abc to p, and its weights on a, b, c (Ericson, Real-Time Collision Detection 5.1.5).
fn closest_on_triangle(p: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return ([0, 1, 2].map(|k| a[k] + ab[k] * v), [1.0 - v, v, 0.0]);
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return ([0, 1, 2].map(|k| a[k] + ac[k] * w), [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return ([0, 1, 2].map(|k| b[k] + (c[k] - b[k]) * w), [0.0, 1.0 - w, w]);
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    ([0, 1, 2].map(|k| a[k] + ab[k] * v + ac[k] * w), [1.0 - v - w, v, w])
}

/// Each point's landing on `surface`: with `along`, the first surface met moving along it, looking `reach` either side
/// of the point (so a point already below the surface comes back up to it); without, the nearest point within `reach`.
pub fn land(points: &[[f32; 3]], surface: &Surface, along: Option<[f32; 3]>, reach: f32) -> Vec<Option<Landing>> {
    match along.map(unit).filter(|d| dot(*d, *d) > 0.5) {
        Some(d) => points
            .iter()
            .map(|&p| {
                let from = [0, 1, 2].map(|k| p[k] - d[k] * reach);
                surface.first_along(from, d.map(|c| c * 2.0 * reach), 1.0)
            })
            .collect(),
        None => points.iter().map(|&p| surface.nearest(p, reach)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit square at z = 0, two triangles.
    fn floor() -> Surface {
        Surface::new(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]], vec![[0, 1, 2], [0, 2, 3]])
    }

    #[test]
    fn points_drop_onto_the_floor_and_come_up_to_it() {
        let landed = land(&[[0.25, 0.5, 2.0], [0.75, 0.25, -0.5], [3.0, 3.0, 1.0]], &floor(), Some([0.0, 0.0, -1.0]), 5.0);
        let a = landed[0].unwrap();
        assert!(a.point[2].abs() < 1e-6 && (a.normal[2] - 1.0).abs() < 1e-6);
        assert!(landed[1].unwrap().point[2].abs() < 1e-6);
        assert!(landed[2].is_none());
    }

    /// A bumpy sheet of many triangles, enough for the tree to split.
    fn sheet(n: u32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let mut positions = Vec::new();
        for j in 0..=n {
            for i in 0..=n {
                let (x, z) = (i as f32 / n as f32, j as f32 / n as f32);
                positions.push([x * 4.0, (x * 9.0).sin() * (z * 7.0).cos() * 0.3, z * 4.0]);
            }
        }
        let mut triangles = Vec::new();
        for j in 0..n {
            for i in 0..n {
                let a = j * (n + 1) + i;
                triangles.push([a, a + 1, a + n + 2]);
                triangles.push([a, a + n + 2, a + n + 1]);
            }
        }
        (positions, triangles)
    }

    #[test]
    fn both_splits_land_every_point_alike() {
        let (positions, triangles) = sheet(40);
        let median = Surface::with_split(positions.clone(), triangles.clone(), Split::Median);
        let sah = Surface::with_split(positions, triangles, Split::Sah);
        for k in 0..400u32 {
            let p = [(k % 20) as f32 * 0.21, 0.5 - (k / 20) as f32 * 0.05, (k / 20) as f32 * 0.2];
            assert_eq!(median.nearest(p, 2.0), sah.nearest(p, 2.0), "nearest from {p:?}");
            let down = [0.0, -2.0, 0.0];
            assert_eq!(median.first_along([p[0], 1.0, p[2]], down, 1.0), sah.first_along([p[0], 1.0, p[2]], down, 1.0), "ray from {p:?}");
        }
    }

    #[test]
    fn the_nearest_point_and_its_weights() {
        let hit = floor().nearest([0.5, 0.25, 0.3], 1.0).unwrap();
        assert!((hit.point[0] - 0.5).abs() < 1e-6 && hit.point[2].abs() < 1e-6);
        let [a, b, c] = floor().triangles[hit.triangle as usize].map(|i| floor().positions[i as usize]);
        let back = [0, 1, 2].map(|k| a[k] * hit.weights[0] + b[k] * hit.weights[1] + c[k] * hit.weights[2]);
        assert!((0..3).all(|k| (back[k] - hit.point[k]).abs() < 1e-5));
        assert!(floor().nearest([0.5, 0.25, 3.0], 1.0).is_none());
    }
}
