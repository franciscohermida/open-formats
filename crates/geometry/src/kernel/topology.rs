//! Polygons and vertices removed or turned round, with every per-polygon list and map channel
//! kept in step.

use crate::Mesh;

/// Removes vertices no polygon uses, renumbering the rest in order. Returns each old vertex's new
/// number (`u32::MAX` for a removed one).
pub fn drop_unused(mesh: &mut Mesh) -> Vec<u32> {
    let mut used = vec![false; mesh.positions.len()];
    for &i in mesh.polygons.iter().flatten() {
        used[i as usize] = true;
    }
    let mut renumber = vec![u32::MAX; mesh.positions.len()];
    let mut positions = Vec::with_capacity(mesh.positions.len());
    for (i, p) in mesh.positions.iter().enumerate() {
        if used[i] {
            renumber[i] = positions.len() as u32;
            positions.push(*p);
        }
    }
    for i in mesh.polygons.iter_mut().flatten() {
        *i = renumber[*i as usize];
    }
    mesh.positions = positions;
    renumber
}

/// Removes the polygons marked in `remove` (one flag per polygon), with their UV faces, material
/// ids, smoothing groups and diagonals. With `drop_isolated`, vertices no remaining polygon uses
/// are removed too and the rest renumbered in order (3ds Max's Delete with "delete isolated
/// vertices", which Edit Poly does by default).
pub fn delete_polygons(mesh: &mut Mesh, remove: &[bool], drop_isolated: bool) {
    fn filter<T>(list: &mut Vec<T>, remove: &[bool]) {
        let mut f = 0;
        list.retain(|_| {
            f += 1;
            !remove.get(f - 1).copied().unwrap_or(false)
        });
    }
    filter(&mut mesh.materials, remove);
    filter(&mut mesh.smoothing, remove);
    filter(&mut mesh.diagonals, remove);
    for map in mesh.maps_mut() {
        filter(&mut map.faces, remove);
    }
    filter(&mut mesh.polygons, remove);
    if drop_isolated {
        drop_unused(mesh);
    }
}

/// Removes the vertices marked in `remove` and every polygon that uses one of them; vertices left
/// unused by that are removed as well (3ds Max's Delete at vertex level).
pub fn delete_vertices(mesh: &mut Mesh, remove: &[bool]) {
    let gone = |i: u32| remove.get(i as usize).copied().unwrap_or(false);
    let polygons: Vec<bool> = mesh.polygons.iter().map(|p| p.iter().any(|&i| gone(i))).collect();
    delete_polygons(mesh, &polygons, true);
}

/// Turns the polygons marked in `which` to face the other way: the first corner stays and the rest
/// run backwards, UVs and diagonals with them.
pub fn flip_polygons(mesh: &mut Mesh, which: &[bool]) {
    let flip = |list: &mut Vec<u32>| {
        if list.len() > 1 {
            list[1..].reverse();
        }
    };
    for (f, polygon) in mesh.polygons.iter_mut().enumerate() {
        if !which.get(f).copied().unwrap_or(false) {
            continue;
        }
        let n = polygon.len() as u32;
        flip(polygon);
        for map in mesh.uvs.iter_mut().chain(mesh.channels.iter_mut().map(|(_, m)| m)) {
            if let Some(face) = map.faces.get_mut(f) {
                flip(face);
            }
        }
        if let Some(diagonals) = mesh.diagonals.get_mut(f) {
            for d in diagonals.iter_mut() {
                *d = d.map(|k| (n - k) % n);
            }
        }
    }
}
