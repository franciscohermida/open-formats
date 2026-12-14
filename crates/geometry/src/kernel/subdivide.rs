//! Catmull–Clark subdivision, as TurboSmooth and MeshSmooth's NURMS method do it.

use std::collections::HashMap;

use crate::Mesh;

/// One level of Catmull–Clark subdivision over the mesh's polygons, which is what TurboSmooth
/// does: a face point per polygon, an edge point per edge, every old vertex moved, and each
/// n-sided polygon split into n quads. Border edges and vertices follow the usual crease rules.
pub fn catmull_clark(mesh: &mut Mesh) {
    let (positions, polygons) = subdivide(&mesh.positions, &mesh.polygons, false);
    // Each map channel is subdivided by the same rules over its own faces, so a seam (map faces
    // that do not share map vertices) is a border there: a box's sides, each its own square,
    // split into four smaller squares each.
    for map in mesh.maps_mut() {
        let (coords, faces) = subdivide(&map.coords, &map.faces, true);
        (map.coords, map.faces) = (coords, faces);
    }
    let mut materials = Vec::new();
    if !mesh.materials.is_empty() {
        for (fi, f) in mesh.polygons.iter().enumerate() {
            materials.extend(std::iter::repeat_n(mesh.material(fi), f.len()));
        }
    }
    mesh.positions = positions;
    mesh.materials = materials;
    // TurboSmooth's result is smooth all over (its "smooth result" option, on by default).
    mesh.smoothing = vec![1; polygons.len()];
    mesh.polygons = polygons;
    // Quads need no diagonals.
    mesh.diagonals = Vec::new();
}

/// One Catmull–Clark step over points of any dimension: the new points (old ones first, then an
/// edge point per edge, then a face point per face) and the quads, each face's in its corner
/// order, so two calls over the same faces line up quad for quad.
fn subdivide<const N: usize>(points: &[[f32; N]], faces: &[Vec<u32>], corners_stay: bool) -> (Vec<[f32; N]>, Vec<Vec<u32>>) {
    let add = |a: [f32; N], b: [f32; N]| -> [f32; N] { std::array::from_fn(|k| a[k] + b[k]) };
    let scale = |a: [f32; N], s: f32| -> [f32; N] { a.map(|v| v * s) };
    let zero = [0.0; N];
    let at = |i: u32| points.get(i as usize).copied().unwrap_or(zero);

    let face_points: Vec<[f32; N]> = faces.iter().map(|f| scale(f.iter().fold(zero, |acc, &i| add(acc, at(i))), 1.0 / f.len().max(1) as f32)).collect();

    // Each edge, with the faces on either side.
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for (k, &a) in f.iter().enumerate() {
            let b = f[(k + 1) % f.len()];
            edges.entry((a.min(b), a.max(b))).or_default().push(fi);
        }
    }

    let mut positions = Vec::with_capacity(points.len() + edges.len() + faces.len());
    let mut edge_index = HashMap::with_capacity(edges.len());
    // Old vertices first, so indices stay put; their new positions are set below.
    positions.extend_from_slice(points);
    let mut edge_keys: Vec<_> = edges.keys().copied().collect();
    edge_keys.sort_unstable();
    for &(a, b) in &edge_keys {
        let mid = scale(add(at(a), at(b)), 0.5);
        let sides = &edges[&(a, b)];
        let point = if sides.len() == 2 { scale(add(add(at(a), at(b)), add(face_points[sides[0]], face_points[sides[1]])), 0.25) } else { mid };
        edge_index.insert((a, b), positions.len() as u32);
        positions.push(point);
    }
    let face_base = positions.len() as u32;
    positions.extend_from_slice(&face_points);

    // Move the old vertices.
    let mut vertex_faces: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for (fi, f) in faces.iter().enumerate() {
        for &i in f {
            if let Some(list) = vertex_faces.get_mut(i as usize) {
                list.push(fi);
            }
        }
    }
    let mut vertex_edges: Vec<Vec<(u32, u32)>> = vec![Vec::new(); points.len()];
    for &key in &edge_keys {
        for end in [key.0, key.1] {
            if let Some(list) = vertex_edges.get_mut(end as usize) {
                list.push(key);
            }
        }
    }
    for (i, p) in points.iter().enumerate() {
        let around = &vertex_edges[i];
        if around.is_empty() {
            continue;
        }
        let border: Vec<_> = around.iter().filter(|e| edges[e].len() != 2).collect();
        positions[i] = if border.is_empty() {
            let n = vertex_faces[i].len() as f32;
            let f = scale(vertex_faces[i].iter().fold(zero, |acc, &fi| add(acc, face_points[fi])), 1.0 / n);
            let r = scale(around.iter().fold(zero, |acc, &(a, b)| add(acc, scale(add(at(a), at(b)), 0.5))), 1.0 / around.len() as f32);
            scale(add(add(f, scale(r, 2.0)), scale(*p, n - 3.0)), 1.0 / n)
        } else if corners_stay && vertex_faces[i].len() == 1 {
            // A corner of a lone face (a box side's own square in UV space) stays.
            *p
        } else if border.len() == 2 {
            let other = |&&(a, b): &&(u32, u32)| if a as usize == i { b } else { a };
            let (n1, n2) = (at(other(&border[0])), at(other(&border[1])));
            add(scale(*p, 0.75), scale(add(n1, n2), 0.125))
        } else {
            *p
        };
    }

    let edge_point = |a: u32, b: u32| edge_index[&(a.min(b), a.max(b))];
    let mut quads = Vec::with_capacity(faces.iter().map(Vec::len).sum());
    for (fi, f) in faces.iter().enumerate() {
        let n = f.len();
        for k in 0..n {
            let (prev, here, next) = (f[(k + n - 1) % n], f[k], f[(k + 1) % n]);
            quads.push(vec![here, edge_point(here, next), face_base + fi as u32, edge_point(prev, here)]);
        }
    }
    (positions, quads)
}
