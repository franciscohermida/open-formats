//! Conform as a modifier: the mesh's points laid onto other objects (its targets, operands the stack
//! holds, as a Boolean's are).
//!
//! Max's own Conform modifier (2024 on) projects along the object's own Z (Method Along Axis, down or,
//! with Axis Sign, up; conform-2027: sheets over a sphere, level and tilted 30°), moving each point
//! Strength's share of the way and standing it Offset back along the way it came; a point that meets
//! nothing stays.
//!
//! Ours as well, options a generator's recipes use:
//! - Methods: along a direction of the stack's space, `along`, looking Reach either side of each point (so
//!   a point already behind the surface comes back up to it); inward along each vertex's own normal (Max's
//!   Along Vertex Normals carries the points that miss by a rule not worked out, so it is not read from a
//!   file); or to the nearest point.
//! - Stand Off: how far each point stands off the surface along the surface's own normal there.
//! - Facing: only the polygons looking back against the direction kept (a decal built as a box: its back
//!   and sides would end flat in its front's layer).
//! - Step: the mesh cut finer first, no triangle edge longer than it, so a decal follows a dent between
//!   its corners.
//! - Rigid: each connected element moved whole by where its middle lands, not bent (a bolt riding a
//!   dent). With `before` targets (the same objects as they stood before the change being followed) it
//!   moves by how far that landing moved, keeping its own gap; without, its middle is set Offset and
//!   Stand Off from the surface.
//! - Move Misses To Closest sends a point that meets nothing to the nearest point instead.
//!
//! The search is [`crate::conform::Surface`].

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, ModifierSpec, SelectionUse};
use crate::conform::{Landing, Surface};
use crate::{MapChannel, Mesh};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Along the object's Z: down, or up with `up`.
    Axis,
    /// Along `along`, looking Reach either side.
    Along,
    /// Inward along each vertex's own normal.
    Normals,
    /// To the nearest point of the targets.
    Nearest,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConformSettings {
    pub method: Method,
    pub up: bool,
    pub along: [f32; 3],
    /// The share of the way each point moves (1 all the way).
    pub strength: f32,
    /// Back along the way the point came (Max's Offset).
    pub offset: f32,
    /// Along the surface's normal where the point lands.
    pub stand_off: f32,
    /// How far a point looks; unlimited when `None`.
    pub reach: Option<f32>,
    pub misses_to_closest: bool,
    pub facing: bool,
    pub step: Option<f32>,
    pub rigid: bool,
}

impl ConformSettings {
    /// Max's Along Axis with its defaults.
    pub fn along_axis(up: bool) -> Self {
        ConformSettings {
            method: Method::Axis,
            up,
            along: [0.0, 0.0, -1.0],
            strength: 1.0,
            offset: 0.0,
            stand_off: 0.0,
            reach: None,
            misses_to_closest: false,
            facing: false,
            step: None,
            rigid: false,
        }
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { a.map(|c| c / l) } else { a }
}

/// A polygon's normal (Newell's sum), not made unit.
fn polygon_normal(mesh: &Mesh, polygon: &[u32]) -> [f32; 3] {
    crate::kernel::newell(&mesh.positions, polygon)
}

/// Each vertex's normal: the sum of its polygons' (area-weighted) normals, made unit.
fn vertex_normals(mesh: &Mesh) -> Vec<[f32; 3]> {
    let mut normals = vec![[0.0f32; 3]; mesh.positions.len()];
    for polygon in &mesh.polygons {
        let face = polygon_normal(mesh, polygon);
        for &v in polygon {
            let s = &mut normals[v as usize];
            *s = [s[0] + face[0], s[1] + face[1], s[2] + face[2]];
        }
    }
    normals.into_iter().map(unit).collect()
}

/// The targets as one surface, or `None` when they have no triangles.
pub fn surface_of(targets: &[Mesh]) -> Option<Surface> {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for target in targets {
        let base = positions.len() as u32;
        positions.extend_from_slice(&target.positions);
        triangles.extend(target.triangles().as_chunks::<3>().0.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    }
    (!triangles.is_empty()).then(|| Surface::new(positions, triangles))
}

/// `mesh` with every triangle cut into n × n, n from its longest edge over `step` (one n for the whole
/// mesh, at most 24, as a `finer` option). Points on a shared edge are shared, and so are their map
/// coordinates where the two triangles share the edge's coordinates (a UV seam stays a seam, nothing else
/// splits). The original vertices keep their numbers; the new ones follow. `weights`, one per vertex, gains
/// one per new vertex, by where it falls on its triangle.
pub fn finer(mesh: &mut Mesh, step: f32) {
    finer_with(mesh, step, None);
}

// The grid is indexed by the same (i, j) its points are worked out from.
#[allow(clippy::needless_range_loop)]
fn finer_with(mesh: &mut Mesh, step: f32, mut weights: Option<&mut Vec<f32>>) {
    if step <= 0.0 {
        return;
    }
    let triangles: Vec<(usize, [usize; 3])> =
        mesh.polygons.iter().enumerate().flat_map(|(f, _)| mesh.polygon_triangles(f).into_iter().map(move |t| (f, t.map(|c| c as usize)))).collect();
    let longest = triangles
        .iter()
        .flat_map(|(f, t)| {
            let p = &mesh.polygons[*f];
            (0..3).map(move |k| (p[t[k]], p[t[(k + 1) % 3]]))
        })
        .map(|(a, b)| {
            let d = sub(mesh.positions[a as usize], mesh.positions[b as usize]);
            dot(d, d).sqrt()
        })
        .fold(0.0f32, f32::max);
    let n = ((longest / step).ceil() as usize).clamp(1, 24);
    if n <= 1 {
        return;
    }
    let source = mesh.clone();
    let mut positions = source.positions.clone();
    // A point on an edge, by its ends (lower first) and its step from the lower; inside a triangle, its own.
    let mut on_edge: std::collections::HashMap<(u32, u32, usize), u32> = std::collections::HashMap::new();
    let mut polygons = Vec::new();
    let mut materials = Vec::new();
    let mut smoothing = Vec::new();
    let maps: Vec<&MapChannel> = source.maps().collect();
    let mut map_coords: Vec<Vec<[f32; 2]>> = maps.iter().map(|m| m.coords.clone()).collect();
    let mut map_faces: Vec<Vec<Vec<u32>>> = vec![Vec::new(); maps.len()];
    // A map coordinate on an edge, by channel, the edge's two coordinates (lower first) and the step from the lower.
    let mut map_edge: std::collections::HashMap<(usize, u32, u32, usize), u32> = std::collections::HashMap::new();
    // Where (i, j) lies: on which edge of the triangle (its two corners, by position in the triangle) and how far.
    let place = |i: usize, j: usize| -> Option<(usize, usize, usize)> {
        let k = n - i - j;
        match (i, j, k) {
            (0, 0, _) | (_, 0, 0) | (0, _, 0) => None,
            (_, 0, _) => Some((0, 1, i)),
            (0, _, _) => Some((0, 2, j)),
            (_, _, 0) => Some((1, 2, j)),
            _ => None,
        }
    };
    for (f, t) in &triangles {
        let corner = t.map(|k| source.polygons[*f][k]);
        let p = corner.map(|v| source.positions[v as usize]);
        let w = weights.as_deref().map(|w| corner.map(|v| w[v as usize]));
        // The vertex at (i, j): weights (1 - u - v, u, v) on the three corners, u = i / n, v = j / n.
        let mut grid = vec![vec![0u32; n + 1]; n + 1];
        for i in 0..=n {
            for j in 0..=(n - i) {
                let k = n - i - j;
                let share = [k as f32 / n as f32, i as f32 / n as f32, j as f32 / n as f32];
                let mut fresh = |positions: &mut Vec<[f32; 3]>| {
                    positions.push([0, 1, 2].map(|c| p[0][c] * share[0] + p[1][c] * share[1] + p[2][c] * share[2]));
                    if let (Some(all), Some(w)) = (weights.as_deref_mut(), w) {
                        all.push(w[0] * share[0] + w[1] * share[1] + w[2] * share[2]);
                    }
                    positions.len() as u32 - 1
                };
                let id = match (i, j, k) {
                    (0, 0, _) => corner[0],
                    (_, 0, 0) => corner[1],
                    (0, _, 0) => corner[2],
                    _ => match place(i, j) {
                        Some((a, b, at)) => {
                            let (a, b) = (corner[a], corner[b]);
                            let key = if a < b { (a, b, at) } else { (b, a, n - at) };
                            match on_edge.get(&key) {
                                Some(&id) => id,
                                None => {
                                    let id = fresh(&mut positions);
                                    on_edge.insert(key, id);
                                    id
                                }
                            }
                        }
                        None => fresh(&mut positions),
                    },
                };
                grid[i][j] = id;
            }
        }
        // Each channel's coordinate at (i, j), shared like the positions.
        let mut map_grid: Vec<Vec<Vec<u32>>> = vec![vec![vec![0u32; n + 1]; n + 1]; maps.len()];
        for (m, map) in maps.iter().enumerate() {
            let face = map.faces.get(*f).filter(|face| face.len() == source.polygons[*f].len());
            let Some(face) = face else {
                // No coordinates for this polygon: one coordinate at the origin stands for all of it.
                if map_coords[m].is_empty() {
                    map_coords[m].push([0.0, 0.0]);
                }
                continue;
            };
            let ends = t.map(|k| face[k]);
            let uv = ends.map(|c| map.coords[c as usize]);
            for i in 0..=n {
                for j in 0..=(n - i) {
                    let k = n - i - j;
                    let share = [k as f32 / n as f32, i as f32 / n as f32, j as f32 / n as f32];
                    let fresh = |coords: &mut Vec<[f32; 2]>| {
                        coords.push([0, 1].map(|d| uv[0][d] * share[0] + uv[1][d] * share[1] + uv[2][d] * share[2]));
                        coords.len() as u32 - 1
                    };
                    map_grid[m][i][j] = match (i, j, k) {
                        (0, 0, _) => ends[0],
                        (_, 0, 0) => ends[1],
                        (0, _, 0) => ends[2],
                        _ => match place(i, j) {
                            Some((a, b, at)) => {
                                let (a, b) = (ends[a], ends[b]);
                                let key = if a < b { (m, a, b, at) } else { (m, b, a, n - at) };
                                match map_edge.get(&key) {
                                    Some(&c) => c,
                                    None => {
                                        let c = fresh(&mut map_coords[m]);
                                        map_edge.insert(key, c);
                                        c
                                    }
                                }
                            }
                            None => fresh(&mut map_coords[m]),
                        },
                    };
                }
            }
        }
        let mut cells: Vec<[(usize, usize); 3]> = Vec::new();
        for i in 0..n {
            for j in 0..(n - i) {
                cells.push([(i, j), (i + 1, j), (i, j + 1)]);
                if i + j < n - 1 {
                    cells.push([(i + 1, j), (i + 1, j + 1), (i, j + 1)]);
                }
            }
        }
        for cell in &cells {
            polygons.push(cell.iter().map(|&(i, j)| grid[i][j]).collect::<Vec<u32>>());
            if !source.materials.is_empty() {
                materials.push(source.materials[*f]);
            }
            if !source.smoothing.is_empty() {
                smoothing.push(source.smoothing[*f]);
            }
            for (m, map) in maps.iter().enumerate() {
                let covered = map.faces.get(*f).is_some_and(|face| face.len() == source.polygons[*f].len());
                map_faces[m].push(if covered { cell.iter().map(|&(i, j)| map_grid[m][i][j]).collect() } else { vec![0; 3] });
            }
        }
    }
    mesh.positions = positions;
    mesh.polygons = polygons;
    mesh.materials = materials;
    mesh.smoothing = smoothing;
    mesh.diagonals = Vec::new();
    for ((map, coords), faces) in mesh.maps_mut().zip(map_coords).zip(map_faces) {
        map.coords = coords;
        map.faces = faces;
    }
}

/// The mesh's connected elements: each vertex's element number.
fn elements(mesh: &Mesh) -> (Vec<usize>, usize) {
    let mut root: Vec<usize> = (0..mesh.positions.len()).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    for polygon in &mesh.polygons {
        for w in polygon.windows(2) {
            let (a, b) = (find(&mut root, w[0] as usize), find(&mut root, w[1] as usize));
            root[a] = b;
        }
    }
    let mut number = std::collections::HashMap::new();
    let of: Vec<usize> = (0..mesh.positions.len())
        .map(|v| {
            let r = find(&mut root, v);
            let next = number.len();
            *number.entry(r).or_insert(next)
        })
        .collect();
    (of, number.len())
}

/// A target surface made ready in its own space, and the matrix (16 numbers, column by column as three.js keeps
/// `elements`) taking it into the conformed mesh's space: one surface serves however it is placed.
#[derive(Clone, Copy)]
pub struct Placed<'a> {
    pub surface: &'a Surface,
    pub matrix: Option<[f32; 16]>,
}

impl Placed<'_> {
    /// Into the surface's space: the point, and a vector (no move).
    fn inward(&self, p: [f32; 3], vector: bool) -> [f32; 3] {
        let Some(inverse) = self.matrix.and_then(|m| invert4(&m)) else { return p };
        apply4(&inverse, p, vector)
    }
    fn landing(&self, landing: Landing) -> Landing {
        let Some(m) = self.matrix else { return landing };
        // A normal goes back through the inverse transposed.
        let normal = invert4(&m).map_or(landing.normal, |inv| {
            unit([0, 1, 2].map(|r| inv[r * 4] * landing.normal[0] + inv[r * 4 + 1] * landing.normal[1] + inv[r * 4 + 2] * landing.normal[2]))
        });
        Landing { point: apply4(&m, landing.point, false), normal, ..landing }
    }
    fn first_along(&self, from: [f32; 3], segment: [f32; 3]) -> Option<Landing> {
        self.surface.first_along(self.inward(from, false), self.inward(segment, true), 1.0).map(|l| self.landing(l))
    }
    fn nearest(&self, p: [f32; 3], reach: f32) -> Option<Landing> {
        // Nearest in the surface's space is nearest here while the matrix keeps distances (a move and a turn).
        self.surface.nearest(self.inward(p, false), reach).map(|l| self.landing(l))
    }
    /// The surface's box, in the mesh's space.
    fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let (lo, hi) = self.surface.bounds();
        let corners: Vec<[f32; 3]> = (0..8)
            .map(|c| [if c & 1 == 0 { lo[0] } else { hi[0] }, if c & 2 == 0 { lo[1] } else { hi[1] }, if c & 4 == 0 { lo[2] } else { hi[2] }])
            .map(|p| self.matrix.map_or(p, |m| apply4(&m, p, false)))
            .collect();
        crate::kernel::bounds(&corners)
    }
}

fn apply4(m: &[f32; 16], p: [f32; 3], vector: bool) -> [f32; 3] {
    let w = if vector { 0.0 } else { 1.0 };
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r] * w)
}

/// The inverse of a matrix that only moves, turns and scales (its last row 0 0 0 1).
fn invert4(m: &[f32; 16]) -> Option<[f32; 16]> {
    let a = [[m[0], m[4], m[8]], [m[1], m[5], m[9]], [m[2], m[6], m[10]]];
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    if det.abs() < 1e-20 {
        return None;
    }
    let c = |r: usize, k: usize| {
        let (r1, r2, k1, k2) = ((r + 1) % 3, (r + 2) % 3, (k + 1) % 3, (k + 2) % 3);
        (a[r1][k1] * a[r2][k2] - a[r1][k2] * a[r2][k1]) / det
    };
    // The inverse's row r, column k is the cofactor of (k, r) over the determinant.
    let inv = [[c(0, 0), c(1, 0), c(2, 0)], [c(0, 1), c(1, 1), c(2, 1)], [c(0, 2), c(1, 2), c(2, 2)]];
    let t = [m[12], m[13], m[14]];
    let moved = [0, 1, 2].map(|r| -(inv[r][0] * t[0] + inv[r][1] * t[1] + inv[r][2] * t[2]));
    Some([inv[0][0], inv[1][0], inv[2][0], 0.0, inv[0][1], inv[1][1], inv[2][1], 0.0, inv[0][2], inv[1][2], inv[2][2], 0.0, moved[0], moved[1], moved[2], 1.0])
}

/// `mesh` laid onto `targets` (in its own space); with Rigid and `before`, moved by how far each element's
/// landing moved from `before` to `targets`. Returns how many points (or elements, rigid) met nothing.
pub fn conform(mesh: &mut Mesh, targets: &[Mesh], before: &[Mesh], settings: &ConformSettings) -> usize {
    let Some(surface) = surface_of(targets) else { return mesh.positions.len() };
    let earlier = if settings.rigid { surface_of(before) } else { None };
    conform_on(mesh, Placed { surface: &surface, matrix: None }, earlier.as_ref().map(|s| Placed { surface: s, matrix: None }), None, settings)
}

/// As [`conform`], on surfaces made ready once (a target many pieces are laid on), each with its placement.
/// `weights`, one per vertex (a selection from below), moves each point by its share; Facing and Step keep them
/// in step with the vertices.
pub fn conform_on(mesh: &mut Mesh, surface: Placed, earlier: Option<Placed>, weights: Option<&[f32]>, settings: &ConformSettings) -> usize {
    let earlier = earlier.filter(|_| settings.rigid);
    let fixed = match settings.method {
        Method::Axis => Some([0.0, 0.0, if settings.up { 1.0 } else { -1.0 }]),
        Method::Along => Some(unit(settings.along)).filter(|d| dot(*d, *d) > 0.5),
        Method::Normals | Method::Nearest => None,
    };
    let mut weights: Option<Vec<f32>> = weights.filter(|w| w.len() == mesh.positions.len()).map(<[f32]>::to_vec);
    // Facing drops polygons but keeps every vertex in its place until the end, so the weights still fit.
    let mut dropped = false;
    if settings.facing
        && let Some(d) = fixed
    {
        let away: Vec<bool> = mesh.polygons.iter().map(|p| dot(unit(polygon_normal(mesh, p)), d) >= -0.5).collect();
        if away.iter().any(|&a| a) {
            crate::kernel::delete_polygons(mesh, &away, false);
            dropped = true;
        }
    }
    if let Some(step) = settings.step {
        finer_with(mesh, step, weights.as_mut());
    }
    let before = mesh.positions.clone();
    // A long way, for a search along a direction with no Reach: past any target.
    let far = settings.reach.unwrap_or_else(|| {
        let (t_lo, t_hi) = surface.bounds();
        let all: Vec<[f32; 3]> = [t_lo, t_hi].into_iter().chain(mesh.positions.iter().copied()).collect();
        let (lo, hi) = crate::kernel::bounds(&all);
        (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max) * 4.0 + 1.0
    });
    let reach = settings.reach.unwrap_or(f32::MAX);
    let land = |surface: Placed, p: [f32; 3], direction: Option<[f32; 3]>| -> Option<Landing> {
        let landing = match direction {
            // Max's Along Axis looks ahead only; ours along a direction looks Reach either side.
            Some(d) if settings.method == Method::Axis => surface.first_along(p, d.map(|c| c * far)),
            Some(d) => {
                let from = [0, 1, 2].map(|k| p[k] - d[k] * far);
                surface.first_along(from, d.map(|c| c * 2.0 * far))
            }
            None => surface.nearest(p, reach),
        };
        landing.or_else(|| settings.misses_to_closest.then(|| surface.nearest(p, f32::MAX)).flatten())
    };
    // Where a point goes when it lands: Offset back along the way it came, Stand Off along the surface's normal.
    let goal = |landing: &Landing, direction: Option<[f32; 3]>| -> [f32; 3] {
        let back = direction.map_or(landing.normal, |d| d.map(|c| -c));
        [0, 1, 2].map(|k| landing.point[k] + back[k] * settings.offset + landing.normal[k] * settings.stand_off)
    };
    let mut missed = 0;
    if settings.rigid {
        let (of, count) = elements(mesh);
        let mut low = vec![[f32::MAX; 3]; count];
        let mut high = vec![[f32::MIN; 3]; count];
        for (v, p) in mesh.positions.iter().enumerate() {
            for k in 0..3 {
                low[of[v]][k] = low[of[v]][k].min(p[k]);
                high[of[v]][k] = high[of[v]][k].max(p[k]);
            }
        }
        let mut moves = vec![[0.0f32; 3]; count];
        for e in 0..count {
            let middle = [0, 1, 2].map(|k| (low[e][k] + high[e][k]) / 2.0);
            let direction = fixed;
            let Some(now) = land(surface, middle, direction) else {
                missed += 1;
                continue;
            };
            let to = match earlier {
                Some(was) => match land(was, middle, direction) {
                    Some(then) => [0, 1, 2].map(|k| middle[k] + now.point[k] - then.point[k]),
                    None => {
                        missed += 1;
                        continue;
                    }
                },
                None => goal(&now, direction),
            };
            moves[e] = sub(to, middle).map(|c| c * settings.strength);
        }
        for (v, p) in mesh.positions.iter_mut().enumerate() {
            let m = moves[of[v]];
            *p = [p[0] + m[0], p[1] + m[1], p[2] + m[2]];
        }
    } else {
        let normals = (settings.method == Method::Normals).then(|| vertex_normals(mesh));
        for (i, p) in mesh.positions.iter_mut().enumerate() {
            let direction = fixed.or_else(|| normals.as_ref().map(|n| n[i].map(|c| -c)));
            let Some(landing) = land(surface, *p, direction) else {
                missed += 1;
                continue;
            };
            let step = sub(goal(&landing, direction), *p);
            *p = [0, 1, 2].map(|k| p[k] + step[k] * settings.strength);
        }
    }
    if let Some(weights) = &weights {
        for ((p, b), &w) in mesh.positions.iter_mut().zip(&before).zip(weights) {
            *p = [0, 1, 2].map(|k| b[k] + (p[k] - b[k]) * w);
        }
    }
    if dropped {
        crate::kernel::drop_unused(mesh);
    }
    missed
}

const METHODS: &[&str] = &["axis", "along", "normals", "nearest"];

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "conform",
    label: "Conform",
    parameters: &[
        params::choice("method", "Method", METHODS, "axis").hint("Axis is Max's Along Axis (the object's Z); Along, Normals and Nearest are ours"),
        params::boolean("axisSign", "Axis Sign", false).hint("Along +Z rather than −Z"),
        params::vector3("along", "Along", params::Default::Vector3([0.0, 0.0, -1.0])).hint("Ours: the direction for Method Along, in the stack's space"),
        params::number("strength", "Strength", 100.0).hint("Percent of the way each point moves"),
        params::number("offset", "Offset", 0.0).length().hint("How far each point stands back along the way it came"),
        params::number("standOff", "Stand Off", 0.0).length().hint("Ours: how far each point stands off the surface, along its normal there"),
        params::number("reach", "Reach", 0.0).length().at_least(0.0).hint("Ours: how far a point looks (either side, for Along); 0 for no limit"),
        params::boolean("moveMissesToClosest", "Move Misses To Closest", false),
        params::boolean("facing", "Facing Only", false).hint("Ours: keep only the polygons looking back against the direction (a decal's face)"),
        params::number("step", "Step", 0.0).length().at_least(0.0).hint("Ours: cut finer first, no triangle edge longer than this; 0 leaves it"),
        params::boolean("rigid", "Rigid Elements", false).hint("Ours: each element moved whole by where its middle lands, not bent"),
    ],
    selection: SelectionUse::Deform,
    // Facing and Step change the polygons.
    topology: true,
    note: Some(
        "Its targets are other objects, given with ModifierStack.setOperand (or applyModifiers' `operands`), named in `targets`; with Rigid, `before` names the same objects as they stood before, so each element keeps its gap.",
    ),
};

#[cfg(feature = "json")]
impl ConformSettings {
    pub fn from_json(s: &Settings) -> ConformSettings {
        let positive = |name: &str| Some(s.number(name)).filter(|&v| v > 0.0);
        ConformSettings {
            method: [Method::Axis, Method::Along, Method::Normals, Method::Nearest][s.choice("method")],
            up: s.flag("axisSign"),
            along: s.vector3_or_default("along"),
            strength: s.number("strength") / 100.0,
            offset: s.number("offset"),
            stand_off: s.number("standOff"),
            reach: positive("reach"),
            misses_to_closest: s.flag("moveMissesToClosest"),
            facing: s.flag("facing"),
            step: positive("step"),
            rigid: s.flag("rigid"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball of radius 50 about the origin: a fine UV sphere, near Max's 64-segment Sphere.
    fn ball() -> Mesh {
        let (rings, segments) = (64, 128);
        let mut positions = vec![[0.0, 0.0, 50.0]];
        for r in 1..rings {
            let v = std::f32::consts::PI * r as f32 / rings as f32;
            for s in 0..segments {
                let u = std::f32::consts::TAU * s as f32 / segments as f32;
                positions.push([50.0 * v.sin() * u.cos(), 50.0 * v.sin() * u.sin(), 50.0 * v.cos()]);
            }
        }
        positions.push([0.0, 0.0, -50.0]);
        let at = |r: usize, s: usize| (1 + (r - 1) * segments + s % segments) as u32;
        let mut polygons = Vec::new();
        for s in 0..segments {
            polygons.push(vec![0, at(1, s), at(1, s + 1)]);
            polygons.push(vec![positions.len() as u32 - 1, at(rings - 1, s + 1), at(rings - 1, s)]);
        }
        for r in 1..rings - 1 {
            for s in 0..segments {
                polygons.push(vec![at(r, s), at(r + 1, s), at(r + 1, s + 1), at(r, s + 1)]);
            }
        }
        Mesh::new(positions, polygons)
    }

    #[test]
    fn a_sheet_drops_onto_a_ball_as_max_drops_it() {
        // conform-2027: a sheet at z = 80 over a ball of radius 50, Max's 64-segment sphere.
        let settings = ConformSettings::along_axis(false);
        let mut sheet = Mesh::new(vec![[-20.0, -30.0, 80.0], [40.0, 0.0, 80.0], [40.0, -30.0, 80.0], [10.0, 0.0, 80.0]], Vec::new());
        let missed = conform(&mut sheet, &[ball()], &[], &settings);
        let z: Vec<f32> = sheet.positions.iter().map(|p| p[2]).collect();
        assert!((z[0] - 34.58).abs() < 0.1 && (z[1] - 29.9).abs() < 0.1 && (z[3] - 48.98).abs() < 0.1, "{z:?}");
        assert_eq!((missed, z[2]), (1, 80.0));
        let half = ConformSettings { strength: 0.5, offset: 5.0, ..settings };
        let mut point = Mesh::new(vec![[-20.0, -30.0, 80.0]], Vec::new());
        conform(&mut point, &[ball()], &[], &half);
        assert!((point.positions[0][2] - 59.79).abs() < 0.15, "{:?}", point.positions);
    }

    /// A box from `low` to `high`, six quads facing out.
    fn cube(low: [f32; 3], high: [f32; 3]) -> Mesh {
        let p = |i: usize| [if i & 1 == 0 { low[0] } else { high[0] }, if i & 2 == 0 { low[1] } else { high[1] }, if i & 4 == 0 { low[2] } else { high[2] }];
        let positions = (0..8).map(p).collect();
        let polygons = vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![1, 3, 7, 5], vec![3, 2, 6, 7], vec![2, 0, 4, 6]];
        Mesh::new(positions, polygons)
    }

    #[test]
    fn a_decal_keeps_its_face_cut_finer_and_follows_the_ball() {
        let settings = ConformSettings {
            method: Method::Along,
            along: [0.0, 0.0, -1.0],
            stand_off: 0.25,
            facing: true,
            step: Some(2.0),
            reach: Some(30.0),
            ..ConformSettings::along_axis(false)
        };
        let mut decal = cube([-10.0, -10.0, 49.0], [10.0, 10.0, 51.0]);
        conform(&mut decal, &[ball()], &[], &settings);
        // Its top only (the face looking up, against the way it is laid), its two triangles cut so no edge passes 2: the
        // diagonal of 28.3 gives 15 × 15 each.
        assert_eq!(decal.polygons.len(), 2 * 15 * 15, "{}", decal.polygons.len());
        for p in &decal.positions {
            let r = dot(*p, *p).sqrt();
            assert!((r - 50.25).abs() < 0.1, "{p:?} at {r}");
        }
    }

    #[test]
    fn a_finer_cut_shares_its_points_and_their_uvs_and_carries_weights() {
        // A 4 × 4 square of two triangles with UVs shared across its diagonal, cut so no edge passes 1.
        let mut square = Mesh::new(vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0], [0.0, 4.0, 0.0]], vec![vec![0, 1, 2], vec![0, 2, 3]]);
        square.uvs = Some(MapChannel { coords: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], faces: vec![vec![0, 1, 2], vec![0, 2, 3]] });
        let mut weights = vec![1.0, 1.0, 0.0, 0.0];
        finer_with(&mut square, 1.0, Some(&mut weights));
        // The diagonal of 5.66 gives n = 6: a grid of 7 × 7 points, each once, and one UV each.
        assert_eq!(square.positions.len(), 49, "{}", square.positions.len());
        assert_eq!(square.uvs.as_ref().unwrap().coords.len(), 49);
        assert_eq!(weights.len(), 49);
        // The original corners keep their numbers; a point halfway up an edge takes the weight halfway.
        assert_eq!(&square.positions[..4], &[[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0], [0.0, 4.0, 0.0]]);
        for (p, w) in square.positions.iter().zip(&weights) {
            assert!((w - (1.0 - p[1] / 4.0)).abs() < 1e-5, "{p:?} {w}");
        }
    }

    #[test]
    fn a_bolt_rides_the_dent_whole() {
        // A plate at z = 0, then the same plate dented down 3 under the bolt.
        let plate = cube([-50.0, -50.0, -1.0], [50.0, 50.0, 0.0]);
        let mut dented = plate.clone();
        for p in &mut dented.positions {
            p[2] -= 3.0;
        }
        let settings = ConformSettings { method: Method::Along, along: [0.0, 0.0, -1.0], rigid: true, reach: Some(10.0), ..ConformSettings::along_axis(false) };
        let mut bolt = cube([-1.0, -1.0, 0.5], [1.0, 1.0, 2.5]);
        let size_before = crate::kernel::bounds(&bolt.positions);
        conform(&mut bolt, &[dented], &[plate], &settings);
        let (lo, hi) = crate::kernel::bounds(&bolt.positions);
        // Moved down 3, keeping its 0.5 gap and its shape.
        assert!((lo[2] - -2.5).abs() < 1e-4 && (hi[2] - lo[2] - (size_before.1[2] - size_before.0[2])).abs() < 1e-4, "{lo:?} {hi:?}");
    }
}
