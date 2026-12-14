//! Polygon meshes and the modifiers that change them, independent of any file format.
//!
//! A [`Mesh`] is polygons over shared vertices, with optional UVs, material ids, smoothing groups
//! and a stored triangulation. [`modifiers`] holds deformers and generators (Bend, subdivision,
//! Symmetry, Shell, UVW mapping), each written to give the result 3ds Max gives, and checked
//! against it on scenes Max saved, read by the `.max` reader.
//! [`Mesh::render_buffers`] turns a mesh into what a renderer draws.
//!
//! The `.max` reader builds these meshes from scene objects; `packages/three-modifiers` runs the
//! modifiers on three.js geometry through WebAssembly.

pub mod boolean;
pub mod conform;
pub mod degenerate;
pub mod kernel;
pub mod modifier;
pub mod noise;
pub mod poly;
pub mod primitives;
pub mod sdf;
pub mod selection;
pub mod shapes;
pub mod simplify;
#[cfg(feature = "json")]
pub mod stack;
mod transfer;

/// Polygons over shared vertices, in the object's own space.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub polygons: Vec<Vec<u32>>,
    /// Map channel 1 (the UVs), when the object has one.
    pub uvs: Option<MapChannel>,
    /// Map channels 2 and up, by channel number, in order. Every modifier carries them as it
    /// carries `uvs`; UVW Map writes the channel its `mapChannel` names.
    pub channels: Vec<(u16, MapChannel)>,
    /// Material id per polygon (0-based, as a Multi/Sub-Object's slots count them). Empty when
    /// the object stores none, which means every polygon is id 0.
    pub materials: Vec<u16>,
    /// Smoothing groups per polygon, one bit per group. Two polygons sharing a vertex are shaded
    /// smoothly across it when they share a group; 0 (or an empty list) means faceted.
    pub smoothing: Vec<u32>,
    /// Each polygon's own triangulation (3ds Max stores one): `corners - 3` diagonals, as pairs of corner
    /// positions within the polygon. Empty (for the mesh, or one polygon) means the polygon is
    /// fanned from its first corner instead.
    pub diagonals: Vec<Vec<[u32; 2]>>,
    /// Normals given for each polygon's corners, used in place of the ones its smoothing groups make (3ds Max's specified
    /// normals: Smart Bevel's, so a bevel shades round and blends into the faces beside it). Empty (for the mesh, or a
    /// polygon) means none; any modifier or edit after the one that set them clears them.
    pub normals: Vec<Vec<[f32; 3]>>,
}

impl Mesh {
    pub fn new(positions: Vec<[f32; 3]>, polygons: Vec<Vec<u32>>) -> Self {
        Self { positions, polygons, uvs: None, channels: Vec::new(), materials: Vec::new(), smoothing: Vec::new(), diagonals: Vec::new(), normals: Vec::new() }
    }

    /// The smallest and largest x, y and z of the vertices.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        kernel::bounds(&self.positions)
    }

    /// Every map channel the mesh has, channel 1 first.
    pub fn maps(&self) -> impl Iterator<Item = &MapChannel> {
        self.uvs.iter().chain(self.channels.iter().map(|(_, m)| m))
    }

    /// Every map channel the mesh has, to change, channel 1 first.
    pub fn maps_mut(&mut self) -> impl Iterator<Item = &mut MapChannel> {
        self.uvs.iter_mut().chain(self.channels.iter_mut().map(|(_, m)| m))
    }

    /// Drops every map channel (a modifier that rebuilds the faces without mapping them).
    pub fn clear_maps(&mut self) {
        self.uvs = None;
        self.channels.clear();
    }

    /// Map channel `n` (1 is `uvs`).
    pub fn channel(&self, n: u16) -> Option<&MapChannel> {
        if n == 1 { self.uvs.as_ref() } else { self.channels.iter().find(|(c, _)| *c == n).map(|(_, m)| m) }
    }

    /// Sets map channel `n` (1 is `uvs`), keeping the others in channel order.
    pub fn set_channel(&mut self, n: u16, map: MapChannel) {
        if n == 1 {
            self.uvs = Some(map);
            return;
        }
        match self.channels.binary_search_by_key(&n, |(c, _)| *c) {
            Ok(at) => self.channels[at].1 = map,
            Err(at) => self.channels.insert(at, (n, map)),
        }
    }
}

/// How [`Mesh::render_buffers_with`] decides which faces share a vertex normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shading {
    /// Faces that share a smoothing group (3ds Max's way); a face in none is flat.
    SmoothingGroups,
    /// Faces whose normals are less than this many radians apart.
    Angle(f32),
}

/// One map channel: its own vertices, and one face per polygon of the mesh, corner for corner.
#[derive(Debug, Clone, PartialEq)]
pub struct MapChannel {
    pub coords: Vec<[f32; 2]>,
    pub faces: Vec<Vec<u32>>,
}

/// What a renderer needs: vertices split wherever a corner has its own UV, triangles over them, and
/// polygon borders as pairs.
pub struct RenderBuffers {
    pub positions: Vec<f32>,
    /// x y z per vertex, from the smoothing groups.
    pub normals: Vec<f32>,
    pub uvs: Option<Vec<f32>>,
    /// Map channels 2 and up, u v per vertex, by channel number.
    pub channels: Vec<(u16, Vec<f32>)>,
    pub triangles: Vec<u32>,
    pub edges: Vec<u32>,
    /// Runs of `triangles` sharing a material id, as (first index, index count, material id). The
    /// triangles are sorted by id, so each id is one run.
    pub groups: Vec<[u32; 3]>,
}

impl Mesh {
    /// Merges vertices at exactly the same position (`-0` and `0` alike) and drops corners that
    /// repeat within a polygon, so neighbouring faces share their edges (subdivision needs that).
    /// UV faces and material ids follow their polygons; a polygon that loses a corner loses its
    /// diagonals.
    pub fn weld(&mut self) {
        self.weld_within(0.0);
    }

    /// [`Mesh::weld`], merging each vertex into the first one kept that lies within `tolerance` on
    /// every axis. Generated geometry closes its seams with points that differ in the last bits
    /// (three.js's cylinder and torus end their rings at `sin 2π`, not 0), and only a tolerance
    /// joins those.
    pub fn weld_within(&mut self, tolerance: f32) {
        self.weld_where(tolerance, |_| true);
    }

    /// [`Mesh::weld_within`] for the vertices `only` picks; the rest are never merged, so points
    /// a model keeps doubled on purpose stay doubled (3ds Max's Symmetry welds its seam alone).
    pub fn weld_where(&mut self, tolerance: f32, only: impl Fn(&[f32; 3]) -> bool) {
        let mut seen: std::collections::HashMap<[i64; 3], Vec<u32>> = std::collections::HashMap::new();
        let mut positions: Vec<[f32; 3]> = Vec::new();
        let cell =
            |p: &[f32; 3]| -> [i64; 3] { if tolerance > 0.0 { p.map(|c| (c / tolerance).floor() as i64) } else { p.map(|c| (c + 0.0).to_bits() as i64) } };
        let remap: Vec<u32> = self
            .positions
            .iter()
            .map(|p| {
                if !only(p) {
                    positions.push(*p);
                    return positions.len() as u32 - 1;
                }
                let home = cell(p);
                let near = |q: &[f32; 3]| (0..3).all(|k| (p[k] - q[k]).abs() <= tolerance);
                let reach: &[i64] = if tolerance > 0.0 { &[-1, 0, 1] } else { &[0] };
                for &dx in reach {
                    for &dy in reach {
                        for &dz in reach {
                            let key = [home[0] + dx, home[1] + dy, home[2] + dz];
                            if let Some(&found) = seen.get(&key).and_then(|list| list.iter().find(|&&i| near(&positions[i as usize]))) {
                                return found;
                            }
                        }
                    }
                }
                positions.push(*p);
                let index = positions.len() as u32 - 1;
                seen.entry(home).or_default().push(index);
                index
            })
            .collect();
        let mut polygons = Vec::with_capacity(self.polygons.len());
        // Each kept polygon's source polygon and corners, for its map faces.
        let mut kept_corners: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut materials = Vec::new();
        let mut smoothing = Vec::new();
        let mut diagonals = Vec::new();
        for (f, polygon) in self.polygons.iter().enumerate() {
            let mut corners: Vec<(u32, usize)> = Vec::with_capacity(polygon.len());
            for (k, &i) in polygon.iter().enumerate() {
                let corner = (remap[i as usize], k);
                if corners.last().is_none_or(|last| last.0 != corner.0) {
                    corners.push(corner);
                }
            }
            if corners.len() > 1 && corners.first().map(|c| c.0) == corners.last().map(|c| c.0) {
                corners.pop();
            }
            if corners.len() >= 3 {
                let kept = corners.len() == polygon.len();
                polygons.push(corners.iter().map(|c| c.0).collect());
                kept_corners.push((f, corners.iter().map(|c| c.1).collect()));
                materials.push(self.materials.get(f).copied().unwrap_or(0));
                smoothing.push(self.smoothing.get(f).copied().unwrap_or(0));
                diagonals.push(if kept { self.diagonals.get(f).cloned().unwrap_or_default() } else { Vec::new() });
            }
        }
        self.polygons = polygons;
        for map in self.maps_mut() {
            map.faces =
                kept_corners.iter().map(|(f, ks)| ks.iter().map(|&k| map.faces.get(*f).and_then(|u| u.get(k)).copied().unwrap_or(0)).collect()).collect();
        }
        if !self.materials.is_empty() {
            self.materials = materials;
        }
        if !self.smoothing.is_empty() {
            self.smoothing = smoothing;
        }
        if !self.diagonals.is_empty() {
            self.diagonals = diagonals;
        }
        self.positions = positions;
    }

    /// Merges each vertex `is_new` picks into a vertex within `tolerance` (on every axis), old or new; the others never
    /// merge. Then each polygon drops a corner repeating the one before it and a run out
    /// and back (x, y, x), is split in two where it passes one point twice, and goes when fewer than three corners are
    /// left; the pieces keep their map coordinates, material and smoothing. For an operation that places new points
    /// near old ones: the Chamfer modifier's on an edge shorter than its amount, 0.1% of the edge from its far end
    /// (a lid after a Boolean, 2026-12-11: degenerate triangles and edges on four, to a check that welds
    /// by position).
    pub fn weld_new(&mut self, is_new: impl Fn(usize) -> bool, tolerance: f32) {
        let tolerance = tolerance.max(f32::MIN_POSITIVE);
        let cell = |p: &[f32; 3]| -> [i64; 3] { p.map(|c| (c / tolerance).floor() as i64) };
        let mut seen: std::collections::HashMap<[i64; 3], Vec<u32>> = std::collections::HashMap::new();
        let mut remap: Vec<u32> = (0..self.positions.len() as u32).collect();
        // The old vertices first, so a new one finds any of them; then the new, each into one kept before it.
        let order: Vec<usize> = (0..self.positions.len()).filter(|&i| !is_new(i)).chain((0..self.positions.len()).filter(|&i| is_new(i))).collect();
        for i in order {
            let p = self.positions[i];
            let home = cell(&p);
            if is_new(i) {
                let near = |q: &[f32; 3]| (0..3).all(|k| (p[k] - q[k]).abs() <= tolerance);
                let mut found = None;
                'search: for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            let key = [home[0] + dx, home[1] + dy, home[2] + dz];
                            if let Some(&j) = seen.get(&key).and_then(|list| list.iter().find(|&&j| near(&self.positions[j as usize]))) {
                                found = Some(j);
                                break 'search;
                            }
                        }
                    }
                }
                if let Some(j) = found {
                    remap[i] = j;
                    continue;
                }
            }
            seen.entry(home).or_default().push(i as u32);
        }
        if remap.iter().enumerate().all(|(i, &j)| i as u32 == j) {
            return;
        }
        // Each polygon as loops of (vertex, corner in the source polygon).
        let mut polygons = Vec::new();
        let mut kept: Vec<(usize, Vec<usize>)> = Vec::new();
        let (mut materials, mut smoothing, mut diagonals) = (Vec::new(), Vec::new(), Vec::new());
        for (f, polygon) in self.polygons.iter().enumerate() {
            let ring: Vec<(u32, usize)> = polygon.iter().enumerate().map(|(k, &v)| (remap[v as usize], k)).collect();
            let unchanged = ring.iter().zip(polygon).all(|(c, &v)| c.0 == v);
            for piece in clean_ring(ring) {
                let whole = unchanged && piece.len() == polygon.len();
                polygons.push(piece.iter().map(|c| c.0).collect());
                kept.push((f, piece.iter().map(|c| c.1).collect()));
                materials.push(self.materials.get(f).copied().unwrap_or(0));
                smoothing.push(self.smoothing.get(f).copied().unwrap_or(0));
                diagonals.push(if whole { self.diagonals.get(f).cloned().unwrap_or_default() } else { Vec::new() });
            }
        }
        self.polygons = polygons;
        for map in self.maps_mut() {
            map.faces = kept.iter().map(|(f, ks)| ks.iter().map(|&k| map.faces.get(*f).and_then(|u| u.get(k)).copied().unwrap_or(0)).collect()).collect();
        }
        if !self.materials.is_empty() {
            self.materials = materials;
        }
        if !self.smoothing.is_empty() {
            self.smoothing = smoothing;
        }
        if !self.diagonals.is_empty() {
            self.diagonals = diagonals;
        }
        // Vertices nothing uses now go, the rest renumbered.
        let mut used = vec![false; self.positions.len()];
        for p in &self.polygons {
            for &v in p {
                used[v as usize] = true;
            }
        }
        let mut number = vec![u32::MAX; self.positions.len()];
        let mut positions = Vec::new();
        for (i, p) in self.positions.iter().enumerate() {
            if used[i] || !is_new(i) {
                number[i] = positions.len() as u32;
                positions.push(*p);
            }
        }
        for p in &mut self.polygons {
            for v in p.iter_mut() {
                *v = number[*v as usize];
            }
        }
        self.positions = positions;
    }

    /// Joins the two polygons on each of `edges` (vertex pairs, either order) into one, where they share only that edge's
    /// run and the joined ring passes no vertex twice; an edge that can't be dissolved so stays. The joined polygon keeps
    /// the first's material and smoothing, its map faces corner for corner, and no diagonals. For an operation that
    /// needs coplanar pieces taken as one polygon (the Chamfer modifier where a Boolean cut a cap into pieces round a
    /// chamfered corner: a chair back, 2026-12-11).
    pub fn dissolve_edges(&mut self, edges: &std::collections::HashSet<(u32, u32)>) {
        let mut list: Vec<(u32, u32)> = edges.iter().map(|&(a, b)| (a.min(b), a.max(b))).collect();
        list.sort_unstable();
        self.dissolve_edges_in_order(&list);
    }

    /// [`Mesh::dissolve_edges`], trying the edges in the order given: an edge tried late is the one left when joining
    /// it too would close a ring round a hole, so the edges to keep go last.
    pub fn dissolve_edges_in_order(&mut self, edges: &[(u32, u32)]) {
        let key = |a: u32, b: u32| (a.min(b), a.max(b));
        // Rings of (vertex, source polygon, corner), polygons gone as None.
        let mut rings: Vec<Option<Vec<(u32, usize, usize)>>> =
            self.polygons.iter().enumerate().map(|(f, p)| Some(p.iter().enumerate().map(|(k, &v)| (v, f, k)).collect())).collect();
        let mut first: Vec<usize> = (0..self.polygons.len()).collect();
        let mut owner: std::collections::HashMap<(u32, u32), Vec<usize>> = std::collections::HashMap::new();
        for (f, p) in self.polygons.iter().enumerate() {
            for k in 0..p.len() {
                owner.entry(key(p[k], p[(k + 1) % p.len()])).or_default().push(f);
            }
        }
        let list: Vec<(u32, u32)> = edges.iter().map(|&(a, b)| key(a, b)).collect();
        // Which ring holds a source polygon now.
        let mut home: Vec<usize> = (0..self.polygons.len()).collect();
        let find = |home: &mut Vec<usize>, mut f: usize| {
            while home[f] != f {
                home[f] = home[home[f]];
                f = home[f];
            }
            f
        };
        for (a, b) in list {
            let Some(fs) = owner.get(&(a, b)) else { continue };
            if fs.len() != 2 {
                continue;
            }
            let (f, g) = (find(&mut home, fs[0]), find(&mut home, fs[1]));
            if f == g || self.materials.get(f) != self.materials.get(g) {
                continue;
            }
            let (Some(rf), Some(rg)) = (rings[f].clone(), rings[g].clone()) else { continue };
            // f runs x -> y along the edge, g y -> x.
            let at = |r: &Vec<(u32, usize, usize)>, x: u32, y: u32| (0..r.len()).find(|&k| r[k].0 == x && r[(k + 1) % r.len()].0 == y);
            let (kf, kg) = match (at(&rf, a, b), at(&rg, b, a)) {
                (Some(kf), Some(kg)) => (kf, kg),
                _ => match (at(&rf, b, a), at(&rg, a, b)) {
                    (Some(kf), Some(kg)) => (kf, kg),
                    _ => continue,
                },
            };
            // f from y round to x, then g from after x round to before y.
            let mut joined: Vec<(u32, usize, usize)> = (0..rf.len()).map(|i| rf[(kf + 1 + i) % rf.len()]).collect();
            joined.extend((0..rg.len() - 2).map(|i| rg[(kg + 2 + i) % rg.len()]));
            let mut seen = std::collections::HashSet::new();
            if joined.len() < 3 || !joined.iter().all(|c| seen.insert(c.0)) {
                continue;
            }
            rings[f] = Some(joined);
            rings[g] = None;
            home[g] = f;
            first[f] = first[f].min(first[g]);
        }
        type Ring = Vec<(u32, usize, usize)>;
        let kept: Vec<(usize, Ring)> = rings.into_iter().enumerate().filter_map(|(f, r)| r.map(|r| (f, r))).collect();
        if kept.len() == self.polygons.len() {
            return;
        }
        for map in self.maps_mut() {
            let faces = std::mem::take(&mut map.faces);
            map.faces = kept.iter().map(|(_, r)| r.iter().map(|&(_, g, k)| faces.get(g).and_then(|u| u.get(k)).copied().unwrap_or(0)).collect()).collect();
        }
        if !self.materials.is_empty() {
            self.materials = kept.iter().map(|(f, _)| self.materials.get(*f).copied().unwrap_or(0)).collect();
        }
        if !self.smoothing.is_empty() {
            self.smoothing = kept.iter().map(|(f, _)| self.smoothing.get(*f).copied().unwrap_or(0)).collect();
        }
        if !self.diagonals.is_empty() {
            self.diagonals = kept.iter().map(|(f, r)| if r.len() == self.polygons[*f].len() { self.diagonals[*f].clone() } else { Vec::new() }).collect();
        }
        self.polygons = kept.into_iter().map(|(_, r)| r.into_iter().map(|c| c.0).collect()).collect();
    }

    /// The material id of polygon `f`.
    pub fn material(&self, f: usize) -> u16 {
        self.materials.get(f).copied().unwrap_or(0)
    }

    /// Polygon `f` as triangles of corner positions within it: by its diagonals when it has a full
    /// set, else fanned from its first corner, or cut by ear clipping when it is concave or the fan would leave a
    /// triangle of no area.
    pub fn polygon_triangles(&self, f: usize) -> Vec<[u32; 3]> {
        let n = self.polygons[f].len() as u32;
        let diagonals = self.diagonals.get(f).filter(|d| d.len() + 3 == n as usize);
        if let Some(diagonals) = diagonals
            && let Some(triangles) = split_by_diagonals(&(0..n).collect::<Vec<_>>(), diagonals)
        {
            return triangles;
        }
        let fan: Vec<[u32; 3]> = (1..n.saturating_sub(1)).map(|i| [0, i, i + 1]).collect();
        // A concave polygon (a Cap over a notched border, an Inset of an L-shaped cluster, a quad
        // with a corner pushed in) cannot be fanned. Nor, cleanly, a convex one with a corner on a
        // side (a Boolean's, where another face's edge meets it): the fan makes a triangle of three
        // points on that side, of no area and facing anywhere, which shading and checks take for a
        // sliver turned inside out (a pipe tee, 2026-12-07). Ear clipping refuses those.
        // Nor one whose fan turns a triangle back: a wall strip 0.2 m long whose long sides bow by 16 µm, its fan from a corner
        // along the near side drawn 3 triangles inside out (the toilet lid's Chamfer, 2026-12-13).
        if n <= 3 {
            return fan;
        }
        // The polygon's size and how far it is from the origin, once for every triangle tested.
        let (low, high) = kernel::bounds(&self.polygons[f].iter().map(|&v| self.positions[v as usize]).collect::<Vec<_>>());
        let size = (0..3).map(|k| high[k] - low[k]).fold(0.0f32, f32::max).max(1e-6);
        let reach = (0..3).map(|k| low[k].abs().max(high[k].abs())).fold(0.0f32, f32::max);
        if !self.is_convex(f) || fan.iter().any(|&t| self.flat_triangle(f, t, size, reach) || self.turned_back(f, t)) {
            let (cuts, _) = kernel::ear_clip(&self.positions, &self.polygons[f]);
            if let Some(triangles) = split_by_diagonals(&(0..n).collect::<Vec<_>>(), &cuts) {
                // Ear clipping that found no ear fans what is left, and on a thin strip of nearly straight sides (a
                // Boolean's, between two turns of a thread 0.00004 apart: 2026-12-07) that folds back.
                // Then the Boolean kernel's triangulator, which weighs every ear, cuts it.
                if triangles.iter().any(|&t| self.turned_back(f, t))
                    && let Some(robust) = self.kernel_triangles(f)
                {
                    return robust;
                }
                return triangles;
            }
        }
        fan
    }

    /// Whether the triangle of polygon `f`'s corners `t` faces against the polygon (Newell's normal).
    fn turned_back(&self, f: usize, t: [u32; 3]) -> bool {
        let polygon = &self.polygons[f];
        let n = newell(&self.positions, polygon);
        let p = |c: u32| self.positions[polygon[c as usize] as usize];
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let x = kernel::cross3([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        x[0] * n[0] + x[1] * n[1] + x[2] * n[2] < 0.0
    }

    /// Polygon `f` cut by Manifold's triangulator (crates/manifold, `polygon::triangulate_idx`: ear clipping that weighs every
    /// ear and takes points within a millionth of the polygon's size as one), in the polygon's plane, as corner numbers;
    /// none when it gives no full set or one turned back. Polystrata-3d's was here until Manifold replaced it (2026-12-13).
    fn kernel_triangles(&self, f: usize) -> Option<Vec<[u32; 3]>> {
        use manifold_rust::linalg::Vec2;
        use manifold_rust::polygon::triangulate_idx;
        use manifold_rust::types::PolyVert;
        let polygon = &self.polygons[f];
        let p = |k: usize| self.positions[polygon[k] as usize].map(f64::from);
        let n = {
            let m = newell(&self.positions, polygon);
            let l = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
            if l == 0.0 {
                return None;
            }
            [m[0] / l, m[1] / l, m[2] / l].map(f64::from)
        };
        // Two axes in the plane, the first along the axis the normal leans from least.
        let along = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let u = {
            let d = dot(along, n);
            let w = [along[0] - d * n[0], along[1] - d * n[1], along[2] - d * n[2]];
            let l = dot(w, w).sqrt();
            [w[0] / l, w[1] / l, w[2] / l]
        };
        let v = [n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0]];
        let o = p(0);
        let ring: Vec<PolyVert> = (0..polygon.len())
            .map(|k| {
                let q = p(k);
                let d = [q[0] - o[0], q[1] - o[1], q[2] - o[2]];
                PolyVert { pos: Vec2::new(dot(d, u), dot(d, v)), idx: k as i32 }
            })
            .collect();
        let (lo, hi) = kernel::bounds(&polygon.iter().map(|&q| self.positions[q as usize]).collect::<Vec<_>>());
        let size = (0..3).map(|k| f64::from(hi[k] - lo[k])).fold(0.0f64, f64::max);
        let triangles: Vec<[u32; 3]> = triangulate_idx(&vec![ring], size * 1e-6, false)
            .iter()
            .filter_map(|t| Some([u32::try_from(t.x).ok()?, u32::try_from(t.y).ok()?, u32::try_from(t.z).ok()?]))
            .collect();
        (triangles.len() + 2 == polygon.len() && !triangles.iter().any(|&t| self.turned_back(f, t))).then_some(triangles)
    }

    /// Whether the triangle of polygon `f`'s corners `t` has next to no area beside `size`, the polygon's, at `reach`
    /// from the origin (ear clipping's own measure, [`kernel::flat_area`]).
    fn flat_triangle(&self, f: usize, t: [u32; 3], size: f32, reach: f32) -> bool {
        let polygon = &self.polygons[f];
        let p = |c: u32| self.positions[polygon[c as usize] as usize];
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let twice = kernel::cross3([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        (twice[0] * twice[0] + twice[1] * twice[1] + twice[2] * twice[2]).sqrt() <= kernel::flat_area(size, reach)
    }

    /// Whether polygon `f` turns the same way at every corner, seen along its normal: no corner turning back by more
    /// than a millionth of a radian. Measured as an angle, whatever the model's size (a turn measured in its units,
    /// as it was, let every corner of a polygon 0.1 mm across pass, and its fan folded back: a threaded rod,
    /// 2026-12-07).
    fn is_convex(&self, f: usize) -> bool {
        let polygon = &self.polygons[f];
        let n = kernel::normalize3(newell(&self.positions, polygon));
        let p = |k: usize| self.positions[polygon[k % polygon.len()] as usize];
        let length = |w: [f32; 3]| (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
        (0..polygon.len()).all(|k| {
            let (a, b, c) = (p(k), p(k + 1), p(k + 2));
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - b[0], c[1] - b[1], c[2] - b[2]]);
            let turn = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            turn[0] * n[0] + turn[1] * n[1] + turn[2] * n[2] >= -1e-6 * length(u) * length(v)
        })
    }

    /// Splits vertices by (position, UV, normal) so each corner can carry its own, then
    /// triangulates polygons, grouped by material id. A corner's normal averages the polygons
    /// around its vertex that share a smoothing group with its own polygon, weighted by area.
    pub fn render_buffers(&self) -> RenderBuffers {
        self.render_buffers_with(Shading::SmoothingGroups)
    }

    /// [`render_buffers`](Self::render_buffers) with the shading chosen: by smoothing groups, or
    /// smooth across any edge whose faces meet at less than an angle (for meshes that have no
    /// smoothing groups, such as three.js geometry).
    pub fn render_buffers_with(&self, shading: Shading) -> RenderBuffers {
        let face_normals: Vec<[f32; 3]> = self.polygons.iter().map(|p| newell(&self.positions, p)).collect();
        let unit: Vec<[f32; 3]> = face_normals.iter().map(|&n| normalize(n)).collect();
        let mut around: Vec<Vec<u32>> = vec![Vec::new(); self.positions.len()];
        for (f, polygon) in self.polygons.iter().enumerate() {
            for &p in polygon {
                if let Some(list) = around.get_mut(p as usize) {
                    list.push(f as u32);
                }
            }
        }
        let smoothing = |f: usize| self.smoothing.get(f).copied().unwrap_or(0);
        let shares = |f: usize, g: usize| match shading {
            Shading::SmoothingGroups => smoothing(f) & smoothing(g) != 0,
            Shading::Angle(angle) => {
                let (a, b) = (unit[f], unit[g]);
                a[0] * b[0] + a[1] * b[1] + a[2] * b[2] >= angle.cos()
            }
        };
        let corner_normal = |f: usize, p: u32| -> [f32; 3] {
            if matches!(shading, Shading::SmoothingGroups) && smoothing(f) == 0 {
                return normalize(face_normals[f]);
            }
            let mut sum = [0.0f32; 3];
            for &g in &around[p as usize] {
                if g as usize == f || shares(f, g as usize) {
                    let n = face_normals[g as usize];
                    sum = [sum[0] + n[0], sum[1] + n[1], sum[2] + n[2]];
                }
            }
            // Never facing away from its own polygon: a small polygon sharing a group with large neighbours turned more
            // than 90° from it (a bevel's corner where three faces meet) took their area-weighted normal and shaded black,
            // read as inside out (a TV housing, 2026-12-13). Its own normal then.
            let n = normalize(sum);
            let own = unit[f];
            if n[0] * own[0] + n[1] * own[1] + n[2] * own[2] <= 0.0 { own } else { n }
        };
        // A vertex is split wherever a corner's normal or its place in any map channel differs.
        let maps: Vec<&MapChannel> = self.maps().collect();
        let mut index: std::collections::HashMap<(u32, Vec<u32>, [u32; 3]), u32> = std::collections::HashMap::new();
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut coords: Vec<Vec<f32>> = vec![Vec::new(); maps.len()];
        let mut polygons: Vec<Vec<u32>> = Vec::with_capacity(self.polygons.len());
        for (f, polygon) in self.polygons.iter().enumerate() {
            let mut split = Vec::with_capacity(polygon.len());
            for (k, &p) in polygon.iter().enumerate() {
                let ts: Vec<u32> = maps.iter().map(|m| m.faces.get(f).and_then(|u| u.get(k)).copied().unwrap_or(0)).collect();
                let given = (self.normals.len() == self.polygons.len())
                    .then(|| self.normals[f].get(k).copied())
                    .flatten()
                    .filter(|_| self.normals[f].len() == polygon.len());
                let n = given.unwrap_or_else(|| corner_normal(f, p));
                let vertex = *index.entry((p, ts.clone(), n.map(f32::to_bits))).or_insert_with(|| {
                    positions.extend_from_slice(&self.positions[p as usize]);
                    normals.extend_from_slice(&n);
                    for ((map, out), &t) in maps.iter().zip(&mut coords).zip(&ts) {
                        out.extend_from_slice(&map.coords.get(t as usize).copied().unwrap_or_default());
                    }
                    (positions.len() / 3 - 1) as u32
                });
                split.push(vertex);
            }
            polygons.push(split);
        }
        let mut order: Vec<usize> = (0..polygons.len()).collect();
        order.sort_by_key(|&f| self.material(f));
        let mut triangles = Vec::new();
        let mut groups: Vec<[u32; 3]> = Vec::new();
        for f in order {
            let start = triangles.len() as u32;
            for [a, b, c] in self.polygon_triangles(f) {
                triangles.extend_from_slice(&[polygons[f][a as usize], polygons[f][b as usize], polygons[f][c as usize]]);
            }
            let count = triangles.len() as u32 - start;
            let id = u32::from(self.material(f));
            match groups.last_mut() {
                Some(group) if group[2] == id => group[1] += count,
                _ => groups.push([start, count, id]),
            }
        }
        // Borders are found on shared positions, then drawn between the split vertices.
        let mut seen = std::collections::BTreeSet::new();
        let mut edges = Vec::new();
        for (polygon, split) in self.polygons.iter().zip(&polygons) {
            for k in 0..polygon.len() {
                let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
                if seen.insert((a.min(b), a.max(b))) {
                    edges.extend_from_slice(&[split[k], split[(k + 1) % split.len()]]);
                }
            }
        }
        let mut coords = coords.into_iter();
        let uvs = self.uvs.as_ref().and_then(|_| coords.next());
        let channels = self.channels.iter().map(|(n, _)| *n).zip(coords).collect();
        RenderBuffers { positions, normals, uvs, channels, triangles, edges, groups }
    }

    /// Triangles over the shared vertices.
    pub fn triangles(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for (f, polygon) in self.polygons.iter().enumerate() {
            for [a, b, c] in self.polygon_triangles(f) {
                out.extend_from_slice(&[polygon[a as usize], polygon[b as usize], polygon[c as usize]]);
            }
        }
        out
    }

    /// Each polygon's border as pairs of vertex indices; shared edges appear once.
    pub fn edges(&self) -> Vec<u32> {
        let mut seen = std::collections::BTreeSet::new();
        for polygon in &self.polygons {
            for (i, &a) in polygon.iter().enumerate() {
                let b = polygon[(i + 1) % polygon.len()];
                seen.insert((a.min(b), a.max(b)));
            }
        }
        seen.into_iter().flat_map(|(a, b)| [a, b]).collect()
    }
}

/// A ring of polygon corners (vertex, and anything carried with it) cleaned: a vertex repeating the one before it is one,
/// a run out and back (x, y, x) has no area and goes, and a ring passing one vertex twice is two rings. Rings left with
/// fewer than three corners go.
pub fn clean_ring<T: Copy>(mut ring: Vec<(u32, T)>) -> Vec<Vec<(u32, T)>> {
    loop {
        let n = ring.len();
        if n < 3 {
            return Vec::new();
        }
        if let Some(k) = (0..n).find(|&k| ring[k].0 == ring[(k + 1) % n].0) {
            ring.remove((k + 1) % n);
            continue;
        }
        if let Some(k) = (0..n).find(|&k| ring[k].0 == ring[(k + 2) % n].0) {
            // x, y, x: y and the second x go.
            let (y, x) = ((k + 1) % n, (k + 2) % n);
            ring.remove(y.max(x));
            ring.remove(y.min(x));
            continue;
        }
        break;
    }
    let n = ring.len();
    if let Some((i, j)) = (0..n).find_map(|i| (i + 1..n).find(|&j| ring[j].0 == ring[i].0).map(|j| (i, j))) {
        let inner: Vec<_> = ring[i..j].to_vec();
        let outer: Vec<_> = ring[j..].iter().chain(&ring[..i]).copied().collect();
        let mut both = clean_ring(inner);
        both.extend(clean_ring(outer));
        return both;
    }
    vec![ring]
}

/// A polygon's normal by Newell's method: its length is twice the polygon's area, so summing
/// these weights neighbours by area. Works for any planar or near-planar polygon.
fn newell(positions: &[[f32; 3]], polygon: &[u32]) -> [f32; 3] {
    kernel::newell(positions, polygon)
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length > 0.0 { v.map(|c| c / length) } else { [0.0, 0.0, 1.0] }
}

/// Triangulates a polygon (its corners, in order) by cutting it along its diagonals, one at a
/// time. `None` when the diagonals do not describe a triangulation of it.
fn split_by_diagonals(corners: &[u32], diagonals: &[[u32; 2]]) -> Option<Vec<[u32; 3]>> {
    if corners.len() == 3 {
        return Some(vec![[corners[0], corners[1], corners[2]]]);
    }
    let (first, rest) = diagonals.split_first()?;
    let a = corners.iter().position(|&c| c == first[0])?;
    let b = corners.iter().position(|&c| c == first[1])?;
    let (a, b) = (a.min(b), a.max(b));
    if b - a < 2 || a + corners.len() - b < 2 {
        return None;
    }
    let inner: Vec<u32> = corners[a..=b].to_vec();
    let outer: Vec<u32> = corners[b..].iter().chain(&corners[..=a]).copied().collect();
    let in_side = |side: &[u32], d: &[u32; 2]| side.contains(&d[0]) && side.contains(&d[1]);
    let (inner_d, outer_d): (Vec<[u32; 2]>, Vec<[u32; 2]>) = rest.iter().partition(|d| in_side(&inner, d));
    if outer_d.iter().any(|d| !in_side(&outer, d)) {
        return None;
    }
    let mut out = split_by_diagonals(&inner, &inner_d)?;
    out.extend(split_by_diagonals(&outer, &outer_d)?);
    Some(out)
}
