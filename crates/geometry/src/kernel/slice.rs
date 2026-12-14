//! A mesh cut at a plane square to an axis, one side kept: what Symmetry starts from.

use std::collections::HashMap;

use crate::Mesh;
use crate::kernel::drop_unused;

/// A corner of a cut polygon in terms of its source's: corner k (when n is k), or the point `t` of the
/// way from corner k to corner n.
pub(crate) type CutCorner = (usize, usize, f32);

/// Cuts the mesh at the plane through the origin square to `axis` and keeps the positive side (or
/// the negative one with `flip`). A polygon that crosses the plane keeps its part on the kept side,
/// with new vertices where its edges cross; UVs are interpolated along the same edges.
pub(crate) fn slice(mesh: &mut Mesh, axis: usize, flip: bool) {
    let d = |p: [f32; 3]| if flip { -p[axis] } else { p[axis] };
    let mut cuts: HashMap<(u32, u32), u32> = HashMap::new();
    let mut polygons = Vec::with_capacity(mesh.polygons.len());
    // Each kept polygon's corners in terms of its source's: corner k, or the point `t` of the way
    // from corner k to corner n where the edge crosses the plane. Map channels follow them.
    let mut sources: Vec<(usize, Vec<CutCorner>)> = Vec::new();
    let mut materials = Vec::new();
    let mut smoothing = Vec::new();
    for f in 0..mesh.polygons.len() {
        let polygon = mesh.polygons[f].clone();
        let kept: Vec<bool> = polygon.iter().map(|&i| d(mesh.positions[i as usize]) >= -1e-6).collect();
        if kept.iter().all(|&k| !k) {
            continue;
        }
        let mut out = Vec::with_capacity(polygon.len() + 2);
        let mut from = Vec::with_capacity(polygon.len() + 2);
        for k in 0..polygon.len() {
            let n = (k + 1) % polygon.len();
            if kept[k] {
                out.push(polygon[k]);
                from.push((k, k, 0.0));
            }
            if kept[k] != kept[n] {
                let (a, b) = (polygon[k], polygon[n]);
                let (pa, pb) = (mesh.positions[a as usize], mesh.positions[b as usize]);
                let t = d(pa) / (d(pa) - d(pb));
                let key = (a.min(b), a.max(b));
                let at = *cuts.entry(key).or_insert_with(|| {
                    mesh.positions.push([0, 1, 2].map(|j| pa[j] + (pb[j] - pa[j]) * t));
                    mesh.positions.len() as u32 - 1
                });
                out.push(at);
                from.push((k, n, t));
            }
        }
        if out.len() >= 3 {
            polygons.push(out);
            sources.push((f, from));
            materials.push(mesh.material(f));
            smoothing.push(mesh.smoothing.get(f).copied().unwrap_or(0));
        }
    }
    mesh.polygons = polygons;
    for map in mesh.maps_mut() {
        let mut uv_cuts: HashMap<(u32, u32), u32> = HashMap::new();
        let old = std::mem::take(&mut map.faces);
        for (f, from) in &sources {
            let face = old.get(*f);
            let corner = |k: usize| face.and_then(|u| u.get(k)).copied().unwrap_or(0);
            let mut out_uv = Vec::with_capacity(from.len());
            for &(k, n, t) in from {
                if k == n {
                    out_uv.push(corner(k));
                    continue;
                }
                let (ua, ub) = (corner(k), corner(n));
                let uv_at = *uv_cuts.entry((ua.min(ub), ua.max(ub))).or_insert_with(|| {
                    let (ca, cb) = (map.coords.get(ua as usize).copied().unwrap_or_default(), map.coords.get(ub as usize).copied().unwrap_or_default());
                    map.coords.push([ca[0] + (cb[0] - ca[0]) * t, ca[1] + (cb[1] - ca[1]) * t]);
                    map.coords.len() as u32 - 1
                });
                out_uv.push(uv_at);
            }
            map.faces.push(out_uv);
        }
    }
    if !mesh.materials.is_empty() {
        mesh.materials = materials;
    }
    if !mesh.smoothing.is_empty() {
        mesh.smoothing = smoothing;
    }
    mesh.diagonals = Vec::new();
    // Only points on the cut are joined; points doubled elsewhere stay doubled, as in Max.
    mesh.weld_where(0.0, |p| d(*p).abs() <= 1e-6);
    drop_unused(mesh);
}
