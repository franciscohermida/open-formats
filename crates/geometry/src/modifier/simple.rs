//! Small modifiers, each a few lines of math on a whole mesh: Spherify, Stretch, Relax, Material,
//! Normal, Smooth, Delete Mesh and Vertex Weld. Evidence: a scene of each saved by Max 2027.

use std::collections::{BTreeSet, HashMap};

use super::params::{self, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::poly::Poly;

pub const SPHERIFY: ModifierSpec = ModifierSpec {
    name: "spherify",
    label: "Spherify",
    parameters: &[params::extent(), params::number("percent", "Percent", 100.0).range(0.0, 100.0)],
    selection: SelectionUse::Deform,
    topology: false,
    note: None,
};

pub const STRETCH: ModifierSpec = ModifierSpec {
    name: "stretch",
    label: "Stretch",
    parameters: &[
        params::number("stretch", "Stretch", 0.0),
        params::number("amplify", "Amplify", 0.0),
        params::choice("axis", "Stretch Axis", params::AXES, "z"),
        params::boolean("limitEffect", "Limit Effect", false),
        params::number("from", "Lower Limit", 0.0).length(),
        params::number("to", "Upper Limit", 0.0).length(),
        params::extent(),
    ],
    selection: SelectionUse::Fit,
    topology: false,
    note: None,
};

pub const RELAX: ModifierSpec = ModifierSpec {
    name: "relax",
    label: "Relax",
    parameters: &[
        params::number("value", "Relax Value", 0.5).range(-1.0, 1.0),
        params::integer("iterations", "Iterations", 1.0, 0.0, 10000.0),
        params::boolean("boundary", "Keep Boundary Pts Fixed", false),
    ],
    selection: SelectionUse::Deform,
    topology: false,
    note: None,
};

pub const MATERIAL: ModifierSpec = ModifierSpec {
    name: "material",
    label: "Material",
    parameters: &[params::integer("id", "Material ID", 1.0, 1.0, 65535.0).hint("As Max shows it, from 1")],
    selection: SelectionUse::Polygons,
    topology: false,
    note: None,
};

pub const NORMAL: ModifierSpec = ModifierSpec {
    name: "normal",
    label: "Normal",
    parameters: &[params::boolean("flip", "Flip Normals", false)],
    selection: SelectionUse::Polygons,
    topology: false,
    note: None,
};

pub const AUTO_SMOOTH: ModifierSpec = ModifierSpec {
    name: "smooth",
    label: "Smooth",
    parameters: &[
        params::boolean("auto", "Auto Smooth", false),
        params::number("threshold", "Threshold", 30.0).degrees(),
        params::integer("groups", "Smoothing Groups", 0.0, 0.0, 4_294_967_295.0).hint("With Auto Smooth off, every polygon's groups: bit 0 is group 1"),
    ],
    selection: SelectionUse::Polygons,
    topology: false,
    note: None,
};

pub const DELETE_MESH: ModifierSpec = ModifierSpec {
    name: "deletemesh",
    label: "DeleteMesh",
    parameters: &[],
    selection: SelectionUse::Polygons,
    topology: true,
    note: Some("It has no settings: it deletes what is selected, or everything."),
};

pub const VERTEX_WELD: ModifierSpec = ModifierSpec {
    name: "vertexweld",
    label: "Vertex Weld",
    parameters: &[params::number("threshold", "Threshold", 0.001).length().at_least(0.0)],
    selection: SelectionUse::Whole,
    topology: true,
    note: None,
};

/// Every point toward a sphere about the box's middle whose radius is half the box's longest side,
/// `percent` of the way (MSpherify).
/// The box is `extent` where Max fitted one (a mod context's, or a selection's), else the mesh's.
pub fn spherify(mesh: &mut Mesh, percent: f32, extent: Option<([f32; 3], [f32; 3])>) {
    let (low, high) = extent.unwrap_or_else(|| mesh.bounds());
    let centre = [0, 1, 2].map(|k| (low[k] + high[k]) / 2.0);
    let radius = (0..3).map(|k| high[k] - low[k]).fold(0.0f32, f32::max) / 2.0;
    let t = percent / 100.0;
    for p in &mut mesh.positions {
        let d = [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]];
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if length > 0.0 {
            *p = [0, 1, 2].map(|k| p[k] + (centre[k] + d[k] / length * radius - p[k]) * t);
        }
    }
}

/// Along `axis` scaled from the pivot by `1 + s`, or `1 / (1 − s)` when `s` is negative. Across it, each point
/// scaled by `1 + (w − 1)(1 − u²)`, where `u` runs from 0 at the middle to 1 at the ends and the waist `w` is
/// `1 / (1 + s (a + 1))`, or `1 − s (a + 1)` when `s` is negative. The middle and ends are the box's, or with
/// limits (from, to) those of the limits, past which a point only carries the limit's move (settings-2027).
#[allow(clippy::needless_range_loop)]
pub fn stretch(mesh: &mut Mesh, stretch: f32, amplify: f32, axis: usize, limit: Option<(f32, f32)>, extent: Option<([f32; 3], [f32; 3])>) {
    let (low, high) = extent.unwrap_or_else(|| mesh.bounds());
    let (from, to) = limit.map_or((low[axis], high[axis]), |(a, b)| (a.min(b), a.max(b)));
    let (middle, half) = ((from + to) / 2.0, ((to - from) / 2.0).max(1e-6));
    let along = if stretch >= 0.0 { 1.0 + stretch } else { 1.0 / (1.0 - stretch) };
    let waist = if stretch >= 0.0 { 1.0 / (1.0 + stretch * (amplify + 1.0)).max(1e-6) } else { 1.0 - stretch * (amplify + 1.0) };
    for p in &mut mesh.positions {
        let h = p[axis];
        let u = (h - middle) / half;
        let across = if u.abs() < 1.0 { 1.0 + (waist - 1.0) * (1.0 - u * u) } else { 1.0 };
        for c in 0..3 {
            if c != axis {
                p[c] *= across;
            }
        }
        p[axis] = match limit {
            Some(_) if h > to => to * along + h - to,
            Some(_) if h < from => from * along + h - from,
            _ => h * along,
        };
    }
}

/// Each point toward the middle of its neighbours by `value`, `iterations` times. With `boundary`, a
/// point on an open edge stays.
pub fn relax(mesh: &mut Mesh, value: f32, iterations: usize, boundary: bool) {
    let mut neighbours: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); mesh.positions.len()];
    let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
    for polygon in &mesh.polygons {
        for k in 0..polygon.len() {
            let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
            neighbours[a as usize].insert(b);
            neighbours[b as usize].insert(a);
            *uses.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let mut fixed = vec![false; mesh.positions.len()];
    if boundary {
        for (&(a, b), &count) in &uses {
            if count == 1 {
                fixed[a as usize] = true;
                fixed[b as usize] = true;
            }
        }
    }
    for _ in 0..iterations {
        let before = mesh.positions.clone();
        for (v, p) in mesh.positions.iter_mut().enumerate() {
            let around = &neighbours[v];
            if fixed[v] || around.is_empty() {
                continue;
            }
            let mut sum = [0.0f32; 3];
            for &n in around {
                let q = before[n as usize];
                sum = [sum[0] + q[0], sum[1] + q[1], sum[2] + q[2]];
            }
            let count = around.len() as f32;
            *p = [0, 1, 2].map(|k| p[k] + (sum[k] / count - p[k]) * value);
        }
    }
}

/// `faces` chooses the polygons; `None` all.
pub fn set_material(mesh: &mut Mesh, id: u16, faces: Option<&[bool]>) {
    if mesh.materials.len() != mesh.polygons.len() {
        mesh.materials = (0..mesh.polygons.len()).map(|f| mesh.material(f)).collect();
    }
    for (f, m) in mesh.materials.iter_mut().enumerate() {
        if faces.is_none_or(|on| on.get(f).copied().unwrap_or(false)) {
            *m = id;
        }
    }
}

/// Turns polygons round, their map corners with them.
pub fn flip_normals(mesh: &mut Mesh, faces: Option<&[bool]>) {
    let on = |f: usize| faces.is_none_or(|list| list.get(f).copied().unwrap_or(false));
    for (f, polygon) in mesh.polygons.iter_mut().enumerate() {
        if on(f) {
            polygon.reverse();
        }
    }
    let turn = |map: &mut crate::MapChannel| {
        for (f, face) in map.faces.iter_mut().enumerate() {
            if on(f) {
                face.reverse();
            }
        }
    };
    if let Some(map) = &mut mesh.uvs {
        turn(map);
    }
    for (_, map) in &mut mesh.channels {
        turn(map);
    }
}

/// Smoothing groups dealt by angle, or set outright.
pub fn smooth(mesh: &mut Mesh, auto: bool, threshold: f32, groups: u32) {
    if auto {
        let mut poly = Poly::new(mesh.clone());
        poly.resmooth(threshold);
        *mesh = poly.mesh;
    } else {
        mesh.smoothing = vec![groups; mesh.polygons.len()];
    }
}

/// Removes the polygons `faces` chooses, or all, and the vertices left unused.
pub fn delete_mesh(mesh: &mut Mesh, faces: Option<&[bool]>) {
    let keep: Vec<usize> = match faces {
        Some(list) => (0..mesh.polygons.len()).filter(|&f| !list.get(f).copied().unwrap_or(false)).collect(),
        None => Vec::new(),
    };
    let mut used = vec![u32::MAX; mesh.positions.len()];
    let mut positions = Vec::new();
    let polygons: Vec<Vec<u32>> = keep
        .iter()
        .map(|&f| {
            mesh.polygons[f]
                .iter()
                .map(|&v| {
                    if used[v as usize] == u32::MAX {
                        used[v as usize] = positions.len() as u32;
                        positions.push(mesh.positions[v as usize]);
                    }
                    used[v as usize]
                })
                .collect()
        })
        .collect();
    let mut next = Mesh::new(positions, polygons);
    next.materials = keep.iter().map(|&f| mesh.material(f)).collect();
    next.smoothing = keep.iter().map(|&f| mesh.smoothing.get(f).copied().unwrap_or(0)).collect();
    if let Some(map) = &mesh.uvs {
        next.uvs = Some(crate::MapChannel { coords: map.coords.clone(), faces: keep.iter().map(|&f| map.faces[f].clone()).collect() });
    }
    next.channels = mesh
        .channels
        .iter()
        .map(|(n, map)| (*n, crate::MapChannel { coords: map.coords.clone(), faces: keep.iter().map(|&f| map.faces[f].clone()).collect() }))
        .collect();
    *mesh = next;
}
