//! Cap Holes.

use std::collections::HashMap;

use super::params::{ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::kernel::ear_clip;

/// Cap Holes: every open border loop (edges only one polygon uses) closed by one polygon, wound
/// against the border so it faces out. A cap takes the material id after the highest the mesh
/// uses, no smoothing group, and at each corner the UV the face beside it has there
/// (cap-holes-2027: a box's open top, both ends, a plane's outline and a hole bitten out of a
/// sphere). Returns whether every cap is flat: a curved one is cut into triangles by ear clipping
/// across its average plane, where Max cuts its own way (the bitten sphere's cap covers 153.4 in
/// Max, 119 here; a flat cap covers the same however it is cut).
pub fn cap_holes(mesh: &mut Mesh) -> bool {
    let mut used: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
    for polygon in &mesh.polygons {
        for (k, &a) in polygon.iter().enumerate() {
            used.insert((a, polygon[(k + 1) % polygon.len()]));
        }
    }
    // Border edges a→b whose twin b→a no polygon has, with the face and corner at a (for the cap's
    // UVs in each map channel).
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut border: Vec<(u32, u32)> = Vec::new();
    let mut corner_at: HashMap<u32, (usize, usize)> = HashMap::new();
    for (f, polygon) in mesh.polygons.iter().enumerate() {
        for (k, &a) in polygon.iter().enumerate() {
            let b = polygon[(k + 1) % polygon.len()];
            if !used.contains(&(b, a)) {
                next.entry(a).or_default().push(b);
                border.push((a, b));
                corner_at.entry(a).or_insert((f, k));
            }
        }
    }
    let mut taken: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
    let mut caps = Vec::new();
    for &(start, first) in &border {
        if taken.contains(&(start, first)) {
            continue;
        }
        let mut corners = vec![start];
        let (mut at, mut to) = (start, first);
        while taken.insert((at, to)) {
            if to == start {
                break;
            }
            corners.push(to);
            at = to;
            let Some(&after) = next.get(&at).and_then(|list| list.iter().find(|&&b| !taken.contains(&(at, b)))) else { break };
            to = after;
        }
        if corners.len() >= 3 && to == start {
            corners.reverse();
            caps.push(corners);
        }
    }
    if caps.is_empty() {
        return true;
    }
    let mut flat = true;
    let cuts: Vec<Vec<[u32; 2]>> = caps
        .iter()
        .map(|cap| {
            let (cut, planar) = ear_clip(&mesh.positions, cap);
            flat &= planar;
            cut
        })
        .collect();
    let id = mesh.materials.iter().copied().max().map_or(1, |m| m + 1);
    let originals = mesh.polygons.len();
    if mesh.materials.is_empty() {
        mesh.materials = vec![0; originals];
    }
    if !mesh.smoothing.is_empty() {
        mesh.smoothing.extend(std::iter::repeat_n(0, caps.len()));
    }
    if mesh.diagonals.is_empty() {
        mesh.diagonals = vec![Vec::new(); originals];
    }
    mesh.diagonals.extend(cuts);
    for uvs in mesh.maps_mut() {
        let mut origin = None;
        for cap in &caps {
            let face = cap
                .iter()
                .map(|v| {
                    corner_at.get(v).and_then(|&(f, k)| uvs.faces.get(f)?.get(k).copied()).unwrap_or_else(|| {
                        *origin.get_or_insert_with(|| {
                            uvs.coords.push([0.0, 0.0]);
                            uvs.coords.len() as u32 - 1
                        })
                    })
                })
                .collect();
            uvs.faces.push(face);
        }
    }
    mesh.materials.extend(std::iter::repeat_n(id, caps.len()));
    mesh.polygons.extend(caps);
    flat
}

pub const SPEC: ModifierSpec =
    ModifierSpec { name: "capholes", label: "Cap Holes", parameters: &[], selection: SelectionUse::Whole, topology: true, note: None };

/// Cap Holes, as the stack runs it.
pub fn apply(mesh: &mut Mesh) -> Option<&'static str> {
    // Every cap lands on Max's vertices; a curved one is cut into other triangles.
    if cap_holes(mesh) { None } else { Some("a curved cap's triangulation approximate") }
}
