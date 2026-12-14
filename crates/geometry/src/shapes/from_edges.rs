//! Edit Poly's Create Shape from Selection: chosen edges of a mesh as a shape, one spline per chain. Wanted
//! (2026-12-11) for a Boolean's seam as a spline, for a weld bead swept along where two tubes meet.

use super::{Interpolation, Knot, KnotKind, Shape, Spline};
use crate::Mesh;
use std::collections::{BTreeMap, BTreeSet};

/// `edges` (vertex pairs) of `mesh` as a shape: each chain a spline, broken where a point has other than two chosen
/// edges, and a chain that comes back to its start closed. `smooth`: Max's Smooth (knots smooth, their handles as
/// Max's Smooth knots take them), else Linear (corners, straight segments).
pub fn shape_from_edges(mesh: &Mesh, edges: &[[u32; 2]], smooth: bool) -> Shape {
    let mut next: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for &[a, b] in edges {
        if a != b {
            next.entry(a).or_default().insert(b);
            next.entry(b).or_default().insert(a);
        }
    }
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut used: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut chains: Vec<(Vec<u32>, bool)> = Vec::new();
    // From each point that ends or branches, along each of its edges, until another such point.
    let ends: Vec<u32> = next.iter().filter(|(_, n)| n.len() != 2).map(|(&v, _)| v).collect();
    for &start in &ends {
        for &first in &next[&start] {
            if used.contains(&key(start, first)) {
                continue;
            }
            let mut chain = vec![start, first];
            used.insert(key(start, first));
            let mut at = first;
            while next[&at].len() == 2 {
                let Some(&step) = next[&at].iter().find(|&&n| !used.contains(&key(at, n))) else { break };
                used.insert(key(at, step));
                chain.push(step);
                at = step;
            }
            chains.push((chain, false));
        }
    }
    // What is left is loops.
    for (&start, around) in &next {
        for &first in around {
            if used.contains(&key(start, first)) {
                continue;
            }
            let mut chain = vec![start];
            let mut at = start;
            let mut step = first;
            loop {
                used.insert(key(at, step));
                if step == start {
                    break;
                }
                chain.push(step);
                at = step;
                let Some(&n) = next[&at].iter().find(|&&n| !used.contains(&key(at, n))) else { break };
                step = n;
            }
            chains.push((chain, true));
        }
    }
    let splines = chains
        .into_iter()
        .map(|(chain, closed)| {
            let knots = chain
                .iter()
                .map(|&v| {
                    let point = mesh.positions[v as usize];
                    Knot { kind: if smooth { KnotKind::Smooth } else { KnotKind::Corner }, line: !smooth, point, in_handle: point, out_handle: point }
                })
                .collect();
            let mut spline = Spline { closed, knots };
            if smooth {
                spline.update_handles();
            }
            spline
        })
        .collect();
    Shape { splines, interpolation: Interpolation { steps: 6, optimize: true }, render: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square loop closes; a line with a branch off its middle is three open splines meeting at the branch.
    #[test]
    fn chains_and_loops() {
        let positions =
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [7.0, 0.0, 0.0], [6.0, 1.0, 0.0]];
        let mesh = Mesh::new(positions, Vec::new());
        let shape = shape_from_edges(&mesh, &[[0, 1], [1, 2], [2, 3], [3, 0], [4, 5], [5, 6], [5, 7]], false);
        let closed: Vec<_> = shape.splines.iter().filter(|s| s.closed).collect();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].knots.len(), 4);
        let open: Vec<_> = shape.splines.iter().filter(|s| !s.closed).collect();
        assert_eq!(open.len(), 3);
        assert!(open.iter().all(|s| s.knots.len() == 2 && (s.knots[0].point == [6.0, 0.0, 0.0] || s.knots[1].point == [6.0, 0.0, 0.0])));
        let smooth = shape_from_edges(&mesh, &[[0, 1], [1, 2], [2, 3], [3, 0]], true);
        assert!(smooth.splines[0].knots.iter().all(|k| k.kind == KnotKind::Smooth && k.in_handle != k.point));
    }
}
