//! Shell.

use std::collections::HashMap;

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::kernel::polygon_normal;

/// Shell: the surface moved `outer` along its vertex normals and `inner` against them, the inner
/// copy turned inside out, and every open border bridged by `segments` rows of quads
/// (shell-2027: a 2 by 3 plane gives Max's 24 vertices and 44 triangles). A vertex normal is the
/// average of its polygons' normals.
pub fn shell(mesh: &mut Mesh, inner: f32, outer: f32, segments: usize) {
    let count = mesh.positions.len();
    let mut normals = vec![[0.0f32; 3]; count];
    for polygon in &mesh.polygons {
        let n = polygon_normal(&mesh.positions, polygon);
        for &i in polygon {
            let v = &mut normals[i as usize];
            *v = [v[0] + n[0], v[1] + n[1], v[2] + n[2]];
        }
    }
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 { v.map(|c| c / l) } else { v }
    };
    let normals: Vec<[f32; 3]> = normals.into_iter().map(unit).collect();
    // Rows of vertices from the outer surface (row 0) to the inner one (row `segments`).
    let at = |row: usize, i: usize| (row * count + i) as u32;
    let original = mesh.positions.clone();
    mesh.positions.clear();
    for row in 0..=segments {
        let t = row as f32 / segments as f32;
        let amount = outer + (-inner - outer) * t;
        mesh.positions.extend(original.iter().zip(&normals).map(|(p, n)| [0, 1, 2].map(|j| p[j] + n[j] * amount)));
    }
    // Open borders: edges used by one polygon, in that polygon's direction.
    let mut uses: HashMap<(u32, u32), usize> = HashMap::new();
    for polygon in &mesh.polygons {
        for k in 0..polygon.len() {
            let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
            *uses.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let originals = mesh.polygons.clone();
    // Each map channel: the outer and inner copies take the polygons' own map corners, a rim quad its border
    // corners' (so a vertex attribute carried as a map channel stays what it was along the rim).
    let old_maps: Vec<Option<Vec<Vec<u32>>>> = mesh.maps().map(|m| (m.faces.len() == originals.len()).then(|| m.faces.clone())).collect();
    let mut map_faces: Vec<Vec<Vec<u32>>> = old_maps.iter().map(|m| m.clone().unwrap_or_default()).collect();
    for (faces, old) in map_faces.iter_mut().zip(&old_maps) {
        if let Some(old) = old {
            faces.extend(old.iter().map(|f| f.iter().rev().copied().collect::<Vec<u32>>()));
        }
    }
    let mut polygons: Vec<Vec<u32>> = Vec::with_capacity(originals.len() * 2);
    polygons.extend(originals.iter().cloned());
    polygons.extend(originals.iter().map(|p| p.iter().rev().map(|&i| at(segments, i as usize)).collect::<Vec<u32>>()));
    let mut materials: Vec<u16> = (0..originals.len()).map(|f| mesh.material(f)).collect();
    materials.extend(materials.clone());
    for (f, polygon) in originals.iter().enumerate() {
        for k in 0..polygon.len() {
            let next = (k + 1) % polygon.len();
            let (a, b) = (polygon[k] as usize, polygon[next] as usize);
            if uses[&(a.min(b) as u32, a.max(b) as u32)] != 1 {
                continue;
            }
            for row in 0..segments {
                polygons.push(vec![at(row, b), at(row, a), at(row + 1, a), at(row + 1, b)]);
                materials.push(0);
                for (faces, old) in map_faces.iter_mut().zip(&old_maps) {
                    if let Some(old) = old {
                        let (ma, mb) = (old[f][k], old[f][next]);
                        faces.push(vec![mb, ma, ma, mb]);
                    }
                }
            }
        }
    }
    mesh.polygons = polygons;
    if !mesh.materials.is_empty() {
        mesh.materials = materials;
    }
    // A map channel that did not fit the polygons is dropped.
    for (map, faces) in mesh.maps_mut().zip(map_faces) {
        map.faces = faces;
    }
    let polygons_now = mesh.polygons.len();
    mesh.uvs = mesh.uvs.take().filter(|m| m.faces.len() == polygons_now);
    mesh.channels.retain(|(_, m)| m.faces.len() == polygons_now);
    mesh.smoothing = Vec::new();
    mesh.diagonals = Vec::new();
}

/// Shell on a face selection: the chosen polygons shelled as a piece of their own, beside the mesh, which keeps every
/// polygon it had (a pauldron from the shoulder's polygons, a plate from the chest's). Ours: Max's Shell takes no
/// selection.
pub fn shell_selected(mesh: &mut Mesh, faces: &[bool], inner: f32, outer: f32, segments: usize) {
    let picked: Vec<usize> = (0..mesh.polygons.len()).filter(|&f| faces.get(f).copied().unwrap_or(false)).collect();
    if picked.is_empty() {
        return;
    }
    let mut new_of: HashMap<u32, u32> = HashMap::new();
    let mut positions = Vec::new();
    let polygons: Vec<Vec<u32>> = picked
        .iter()
        .map(|&f| {
            mesh.polygons[f]
                .iter()
                .map(|&v| {
                    *new_of.entry(v).or_insert_with(|| {
                        positions.push(mesh.positions[v as usize]);
                        positions.len() as u32 - 1
                    })
                })
                .collect()
        })
        .collect();
    let mut piece = Mesh::new(positions, polygons);
    // The piece's maps: the chosen polygons' faces over each channel's own coordinates.
    let subset = |m: &crate::MapChannel| {
        (m.faces.len() == mesh.polygons.len())
            .then(|| crate::MapChannel { coords: m.coords.clone(), faces: picked.iter().map(|&f| m.faces[f].clone()).collect() })
    };
    piece.uvs = mesh.uvs.as_ref().and_then(subset);
    piece.channels = mesh.channels.iter().filter_map(|(n, m)| subset(m).map(|m| (*n, m))).collect();
    if !mesh.materials.is_empty() {
        piece.materials = picked.iter().map(|&f| mesh.material(f)).collect();
    }
    if !mesh.smoothing.is_empty() {
        piece.smoothing = picked.iter().map(|&f| mesh.smoothing.get(f).copied().unwrap_or(0)).collect();
    }
    shell(&mut piece, inner, outer, segments);
    // The mesh's own map faces stay, and the piece's follow them (its maps share the channel's coordinates).
    let base = mesh.positions.len() as u32;
    let count = piece.polygons.len();
    if !mesh.materials.is_empty() || !piece.materials.is_empty() {
        let ids: Vec<u16> = (0..mesh.polygons.len()).map(|f| mesh.material(f)).collect();
        mesh.materials = ids;
        mesh.materials.extend((0..count).map(|f| piece.material(f)));
    }
    if !mesh.smoothing.is_empty() {
        mesh.smoothing.resize(mesh.polygons.len(), 0);
        mesh.smoothing.extend((0..count).map(|f| piece.smoothing.get(f).copied().unwrap_or(0)));
    }
    if !mesh.diagonals.is_empty() {
        mesh.diagonals.resize(mesh.polygons.len(), Vec::new());
        mesh.diagonals.extend((0..count).map(|_| Vec::new()));
    }
    let piece_maps: Vec<Option<crate::MapChannel>> = piece.uvs.iter().cloned().map(Some).chain(piece.channels.iter().map(|(_, m)| Some(m.clone()))).collect();
    let fits: Vec<bool> = mesh.maps().map(|m| m.faces.len() == mesh.polygons.len()).collect();
    let mut from_piece = piece_maps.into_iter();
    for (map, fit) in mesh.maps_mut().zip(fits) {
        let own = if fit { from_piece.next().flatten() } else { None };
        match own {
            Some(m) if m.faces.len() == piece.polygons.len() => map.faces.extend(m.faces),
            _ => {
                if map.coords.is_empty() {
                    map.coords.push([0.0, 0.0]);
                }
                map.faces.extend(piece.polygons.iter().map(|p| vec![0; p.len()]));
            }
        }
    }
    mesh.positions.extend(piece.positions);
    mesh.polygons.extend(piece.polygons.into_iter().map(|p| p.into_iter().map(|v| v + base).collect()));
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shell {
    pub inner: f32,
    pub outer: f32,
    pub segments: usize,
}

impl Shell {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "shell",
        label: "Shell",
        parameters: &[
            params::number("inner", "Inner Amount", 0.0).length().at_least(0.0),
            params::number("outer", "Outer Amount", 1.0).length().at_least(0.0),
            params::integer("segments", "Segments", 1.0, 1.0, 100.0),
        ],
        selection: SelectionUse::Whole,
        topology: true,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        shell(mesh, self.inner, self.outer, self.segments.max(1));
        Some("UVs on the rim are its border's: Max's own rim mapping is not built yet")
    }
}

#[cfg(feature = "json")]
impl Shell {
    pub fn from_json(s: &Settings) -> Self {
        Shell { inner: s.number("inner"), outer: s.number("outer"), segments: s.count("segments") }
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "shell", "inner": self.inner, "outer": self.outer, "segments": self.segments })
    }
}
