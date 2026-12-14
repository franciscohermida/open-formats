//! Editable Poly: the operations that change a polygon mesh's topology, written to give 3ds Max's
//! own result, the same vertices, polygons and edges in the same order, so that replaying an Edit
//! Poly from a `.max` file and editing a mesh live are one implementation. Each takes what is
//! selected (one flag per vertex, edge or polygon) and returns what Max leaves selected.
//!
//! Max numbers edges as well as vertices and polygons, and Edit Poly's edge selections count in
//! that numbering, so a [`Poly`] carries it. A mesh fresh from a primitive or a conversion is
//! numbered by walking its polygons ([`walk_edges`]); an operation then appends the edges it makes
//! and drops the ones it removes, as Max does, and never walks again.
//!
//! Evidence for each operation: scenes Max made with each operation record Max's result as its own polygons.

use std::collections::{HashMap, HashSet};

use crate::Mesh;
use crate::kernel::{delete_polygons, drop_unused, flip_polygons};

/// A sub-object level, as Edit Poly's selections count it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Vertex,
    Edge,
    Face,
}

/// What an operation leaves selected: indices at its level, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub level: Level,
    pub items: Vec<u32>,
}

impl Selection {
    fn of(level: Level, flags: &[bool]) -> Self {
        Selection { level, items: (0..flags.len() as u32).filter(|&i| flags[i as usize]).collect() }
    }
}

/// How selected polygons move together in Extrude and Bevel (Max's Extrusion Type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spread {
    /// Each cluster of neighbouring polygons moves as one, along its average normal.
    Group,
    /// Each vertex moves so that every selected polygon at it moves the height along its normal.
    LocalNormal,
    /// Each polygon on its own.
    ByPolygon,
}

/// A polygon mesh with Max's edge numbering.
#[derive(Debug, Clone, PartialEq)]
pub struct Poly {
    pub mesh: Mesh,
    /// Each edge's two vertices, in Max's numbering. Its direction is the way a polygon beside it
    /// runs.
    pub edges: Vec<[u32; 2]>,
}

/// How far a result's numbers are Max's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Numbering {
    /// Every vertex, edge and polygon numbered as Max numbers it.
    Max,
    /// Those below the bounds as Max numbers them; the rest ours.
    Anchored(Bounds),
    /// None to be relied on.
    Ours,
}

/// How many vertices, edges and polygons, from 0, are numbered as Max numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub vertices: usize,
    pub edges: usize,
    pub polygons: usize,
}

/// `made`, renumbered to keep `one`'s numbers where it has the same item: each of `one`'s vertices where `made`
/// has one at that point, the polygons `one` kept from before (the first `original_faces`) where `made` has a
/// polygon through the same of `one`'s vertices, started at the same corner, and `one`'s edges, or the piece of
/// one at its first end. What `made` adds comes after, in its own order. `None` when a vertex of `one` is missing.
fn anchored(one: &Poly, made: &Mesh, original_faces: usize, reach: f32) -> Option<(Poly, Bounds)> {
    let spot = |p: [f32; 3]| p.map(|c| (c * 1000.0).round() as i64);
    let mut at: HashMap<[i64; 3], u32> = HashMap::new();
    for (i, &p) in one.mesh.positions.iter().enumerate() {
        at.entry(spot(p)).or_insert(i as u32);
    }
    let kept = one.mesh.positions.len();
    let mut to = vec![u32::MAX; made.positions.len()];
    let mut taken = vec![false; kept];
    for (i, &p) in made.positions.iter().enumerate() {
        if let Some(&j) = at.get(&spot(p))
            && !taken[j as usize]
        {
            to[i] = j;
            taken[j as usize] = true;
        }
    }
    // Where the two forms place a point differently (one-segment Chamfer goes `amount` along an unchosen edge, the
    // curved form as far as the angle asks; a box can't tell them apart), the nearest point within `reach` is it,
    // where the curved form put it.
    let mut positions = one.mesh.positions.clone();
    for j in 0..kept {
        if taken[j] {
            continue;
        }
        let p = one.mesh.positions[j];
        let near = (0..made.positions.len())
            .filter(|&i| to[i] == u32::MAX)
            .map(|i| (i, (0..3).map(|c| (made.positions[i][c] - p[c]).powi(2)).sum::<f32>().sqrt()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|&(_, d)| d <= reach)?;
        to[near.0] = j as u32;
        taken[j] = true;
        positions[j] = made.positions[near.0];
    }
    for (i, &p) in made.positions.iter().enumerate() {
        if to[i] == u32::MAX {
            to[i] = positions.len() as u32;
            positions.push(p);
        }
    }
    let first_pass: Vec<Vec<u32>> = made.polygons.iter().map(|p| p.iter().map(|&v| to[v as usize]).collect()).collect();
    // New vertices along each of one's edges come first, edge by edge in one's order, from the edge's second end
    // (ChamferEdgeCubeSegs: 29 and 30 on edge 48, 0 to 26, 29 nearer 26); the rest after, ours.
    let mut next: Vec<Vec<u32>> = vec![Vec::new(); positions.len()];
    for polygon in &first_pass {
        for k in 0..polygon.len() {
            let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
            next[a as usize].push(b);
            next[b as usize].push(a);
        }
    }
    let mut rank = vec![u32::MAX; positions.len()];
    for (v, r) in rank.iter_mut().enumerate().take(kept) {
        *r = v as u32;
    }
    let mut placed_count = kept as u32;
    // The vertex next to a, along each split edge.
    let mut near_first: HashMap<usize, u32> = HashMap::new();
    for (e, &[a, b]) in one.edges.iter().enumerate() {
        // An edge still whole has nothing new along it.
        if next[b as usize].contains(&a) {
            continue;
        }
        // The shortest way from b to a through new vertices not yet placed.
        let mut from: HashMap<u32, u32> = HashMap::new();
        let mut queue = std::collections::VecDeque::from([b]);
        let mut reached = false;
        while let Some(v) = queue.pop_front() {
            for &w in &next[v as usize] {
                if w == a && v != b {
                    from.insert(a, v);
                    reached = true;
                    break;
                }
                if (w as usize) >= kept && rank[w as usize] == u32::MAX && w != b && !from.contains_key(&w) {
                    from.insert(w, v);
                    queue.push_back(w);
                }
            }
            if reached {
                break;
            }
        }
        if !reached {
            continue;
        }
        let mut chain = Vec::new();
        let mut v = from[&a];
        while v != b {
            chain.push(v);
            v = from[&v];
        }
        for &v in chain.iter().rev() {
            rank[v as usize] = placed_count;
            placed_count += 1;
        }
        if let Some(&v) = chain.first() {
            near_first.insert(e, v);
        }
    }
    // Only one's own vertices are sure to be Max's: the order along split edges held for one cube (ChamferEdgeCubeSegs)
    // but not for a loop (MeetLoopSegs).
    let vertex_bound = kept;
    for r in rank.iter_mut() {
        if *r == u32::MAX {
            *r = placed_count;
            placed_count += 1;
        }
    }
    let mut ranked = vec![[0.0f32; 3]; positions.len()];
    for (v, &r) in rank.iter().enumerate() {
        ranked[r as usize] = positions[v];
    }
    let positions = ranked;
    let polygons: Vec<Vec<u32>> = first_pass.iter().map(|p| p.iter().map(|&v| rank[v as usize]).collect()).collect();
    // Polygons: those from before at their numbers, as far as each is found.
    let mut order: Vec<(usize, usize)> = Vec::with_capacity(polygons.len());
    let mut used = vec![false; polygons.len()];
    let mut polygon_bound = 0;
    for f in 0..original_faces.min(one.mesh.polygons.len()) {
        let want = &one.mesh.polygons[f];
        let found = (0..polygons.len()).find(|&q| {
            if used[q] {
                return false;
            }
            let olds: HashSet<u32> = polygons[q].iter().copied().filter(|&v| (v as usize) < kept).collect();
            olds.len() == want.len() && want.iter().all(|v| olds.contains(v))
        });
        let Some(q) = found else { break };
        let Some(start) = polygons[q].iter().position(|&v| v == want[0]) else { break };
        used[q] = true;
        order.push((q, start));
        polygon_bound = f + 1;
    }
    for (q, done) in used.iter().enumerate() {
        if !done {
            order.push((q, 0));
        }
    }
    let turn = |list: &Vec<u32>, start: usize| -> Vec<u32> { (0..list.len()).map(|k| list[(start + k) % list.len()]).collect() };
    let mut mesh = Mesh::new(positions, order.iter().map(|&(q, start)| turn(&polygons[q], start)).collect());
    if !made.materials.is_empty() {
        mesh.materials = order.iter().map(|&(q, _)| made.material(q)).collect();
    }
    if !made.smoothing.is_empty() {
        mesh.smoothing = order.iter().map(|&(q, _)| made.smoothing.get(q).copied().unwrap_or(0)).collect();
    }
    let remap =
        |map: &crate::MapChannel| crate::MapChannel { coords: map.coords.clone(), faces: order.iter().map(|&(q, start)| turn(&map.faces[q], start)).collect() };
    mesh.uvs = made.uvs.as_ref().map(remap);
    mesh.channels = made.channels.iter().map(|(n, map)| (*n, remap(map))).collect();
    // Edges: one's, or the piece at its first end, as far as each is found; then the rest as walked.
    let walked = walk_edges(&mesh.polygons);
    let present: HashSet<(u32, u32)> = walked.iter().map(|e| key(e[0], e[1])).collect();
    let mut edges: Vec<[u32; 2]> = Vec::with_capacity(walked.len());
    let mut placed: HashSet<(u32, u32)> = HashSet::new();
    let mut edge_bound = 0;
    let mut sure_edges: Option<usize> = None;
    for (e, &[a, b]) in one.edges.iter().enumerate() {
        let found = if present.contains(&key(a, b)) { Some([a, b]) } else { near_first.get(&e).map(|&v| [a, rank[v as usize]]) };
        // Which piece of a split edge keeps its number varies (MeetLineSegs), so the sure ones end at the first split.
        if !present.contains(&key(a, b)) && sure_edges.is_none() {
            sure_edges = Some(edges.len());
        }
        let Some(edge) = found.filter(|e| !placed.contains(&key(e[0], e[1]))) else { break };
        placed.insert(key(edge[0], edge[1]));
        edges.push(edge);
        edge_bound += 1;
    }
    for &[a, b] in &walked {
        if placed.insert(key(a, b)) {
            edges.push([a, b]);
        }
    }
    let bounds = Bounds { vertices: vertex_bound, edges: sure_edges.unwrap_or(edge_bound).min(edge_bound), polygons: polygon_bound };
    Some((Poly::with_edges(mesh, edges), bounds))
}

/// Stands for the point inside polygon `f` where a chamfer turns its corner, among the vertices a walk lists.
fn inside_marker(f: usize) -> u32 {
    u32::MAX - f as u32
}

/// The polygon an `inside_marker` stands for.
fn inside_face(o: u32) -> Option<usize> {
    (o > u32::MAX / 2).then(|| (u32::MAX - o) as usize)
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// The mesh's edges as Max numbers them for a mesh it has just built: walking the polygons in
/// order, each new pair of neighbouring corners is the next edge, in the direction the first
/// polygon gives it. A Box converted to Editable Poly stores exactly this list (a Plane's differs:
/// the `.max` reader rebuilds it).
pub fn walk_edges(polygons: &[Vec<u32>]) -> Vec<[u32; 2]> {
    let mut seen = HashSet::new();
    let mut edges = Vec::new();
    for polygon in polygons {
        for k in 0..polygon.len() {
            let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
            if seen.insert(key(a, b)) {
                edges.push([a, b]);
            }
        }
    }
    edges
}

/// Polygon `f`'s normal by Newell's method, not normalised: its length is twice the area.
fn newell(positions: &[[f32; 3]], polygon: &[u32]) -> [f32; 3] {
    crate::kernel::newell(positions, polygon)
}

/// A polygon's unit normal (Newell's).
pub(crate) fn polygon_normal(positions: &[[f32; 3]], polygon: &[u32]) -> [f32; 3] {
    unit(newell(positions, polygon))
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { v.map(|x| x / l) } else { [0.0; 3] }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The offset that puts a point `amount` along each of several unit directions at once (exactly
/// for two or three square to each other): `amount · m / |m|²`, `m` their average. Max moves a
/// vertex this way in Local Normal extrusion (the directions are the polygons' normals) and in
/// Inset, Outline and Bevel's outline (the edges' inward perpendiculars).
fn reach(directions: &[[f32; 3]], amount: f32) -> [f32; 3] {
    if directions.is_empty() {
        return [0.0; 3];
    }
    let n = directions.len() as f32;
    let m = [0, 1, 2].map(|k| directions.iter().map(|d| d[k]).sum::<f32>() / n);
    let l2 = m[0] * m[0] + m[1] * m[1] + m[2] * m[2];
    if l2 < 1e-12 { [0.0; 3] } else { m.map(|x| amount * x / l2) }
}

/// One step along a cluster's border: from `a` to `b`, the way polygon `face` (in the cluster)
/// runs, over edge `edge`.
#[derive(Debug, Clone, Copy)]
struct Step {
    a: u32,
    b: u32,
    face: usize,
    edge: usize,
}

impl Poly {
    /// The mesh, its edges numbered by walking its polygons.
    pub fn new(mesh: Mesh) -> Self {
        let edges = walk_edges(&mesh.polygons);
        Poly { mesh, edges }
    }

    /// The mesh with the edge numbering given, when it still fits the polygons (each side as
    /// many times as the polygons need it: twice where a flip left two polygons running it the
    /// same way), else walked.
    pub fn with_edges(mesh: Mesh, edges: Vec<[u32; 2]>) -> Self {
        let mut runs: HashMap<(u32, u32), Vec<bool>> = HashMap::new();
        for p in &mesh.polygons {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                runs.entry(key(a, b)).or_default().push(a < b);
            }
        }
        let mut have: HashMap<(u32, u32), usize> = HashMap::new();
        for &[a, b] in &edges {
            *have.entry(key(a, b)).or_default() += 1;
        }
        let fits = have.len() == runs.len()
            && runs.iter().all(|(k, ways)| {
                let needed = if ways.len() == 2 && ways[0] == ways[1] { 2 } else { 1 };
                have.get(k) == Some(&needed)
            });
        if fits {
            Poly { mesh, edges }
        } else {
            let walked = walk_edges(&mesh.polygons);
            Poly { mesh, edges: walked }
        }
    }

    /// Every edge's polygons, by its two vertices.
    fn edge_faces(&self) -> HashMap<(u32, u32), Vec<usize>> {
        let mut out: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (f, p) in self.mesh.polygons.iter().enumerate() {
            for k in 0..p.len() {
                out.entry(key(p[k], p[(k + 1) % p.len()])).or_default().push(f);
            }
        }
        out
    }

    fn edge_index(&self) -> HashMap<(u32, u32), usize> {
        self.edges.iter().enumerate().map(|(i, &[a, b])| (key(a, b), i)).collect()
    }

    /// Makes the edge list exactly the polygons' sides: edges no polygon uses go, and sides with
    /// no edge are appended in the order a walk of the polygons meets them. A safety net run after
    /// every edit, for cases Max's recordings do not cover; where the numbering is Max's it
    /// changes nothing.
    #[cfg(feature = "json")]
    pub(crate) fn repair_edges(&mut self) {
        self.keep_used_edges(None);
        let mut have: HashMap<(u32, u32), usize> = HashMap::new();
        for &[a, b] in &self.edges {
            *have.entry(key(a, b)).or_default() += 1;
        }
        let mut runs: HashMap<(u32, u32), Vec<bool>> = HashMap::new();
        for p in &self.mesh.polygons {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                runs.entry(key(a, b)).or_default().push(a < b);
            }
        }
        for p in &self.mesh.polygons {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                let ways = &runs[&key(a, b)];
                let needed = if ways.len() == 2 && ways[0] == ways[1] { 2 } else { 1 };
                let count = have.entry(key(a, b)).or_default();
                if *count < needed {
                    *count += 1;
                    self.edges.push([a, b]);
                }
            }
        }
    }

    /// Whether a polygon round any of `vertices` has a side another polygon runs the same way (a
    /// flip against its neighbour) or that three or more polygons share.
    #[cfg(feature = "json")]
    fn orientation_trouble(&self, vertices: &HashSet<u32>) -> bool {
        if vertices.is_empty() {
            return false;
        }
        let mut runs: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
        for p in &self.mesh.polygons {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                let r = runs.entry(key(a, b)).or_default();
                if a < b { r.0 += 1 } else { r.1 += 1 }
            }
        }
        self.mesh.polygons.iter().filter(|p| p.iter().any(|v| vertices.contains(v))).any(|p| {
            (0..p.len()).any(|k| {
                let (forward, backward) = runs[&key(p[k], p[(k + 1) % p.len()])];
                forward > 1 || backward > 1
            })
        })
    }

    /// The edges after polygons were removed and vertices renumbered (`renumber[old]`, `u32::MAX`
    /// for a removed vertex): the edges a polygon still uses keep their order, as Max's
    /// compaction keeps it.
    fn keep_used_edges(&mut self, renumber: Option<&[u32]>) {
        // How many edges each pair still needs: two where the polygons beside it run the same way
        // along it (a flip split it), else one; the first ones in order are kept.
        let mut runs: HashMap<(u32, u32), Vec<bool>> = HashMap::new();
        for p in &self.mesh.polygons {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                runs.entry(key(a, b)).or_default().push(a < b);
            }
        }
        let mut needed: HashMap<(u32, u32), usize> = runs.into_iter().map(|(k, ways)| (k, if ways.len() == 2 && ways[0] == ways[1] { 2 } else { 1 })).collect();
        self.edges = self
            .edges
            .iter()
            .filter_map(|&[a, b]| {
                let [a, b] = match renumber {
                    Some(map) => [map[a as usize], map[b as usize]],
                    None => [a, b],
                };
                let left = needed.get_mut(&key(a, b))?;
                (*left > 0).then(|| {
                    *left -= 1;
                    [a, b]
                })
            })
            .collect();
    }

    /// Delete at polygon level. With `isolated` (Edit Poly's default), vertices no polygon uses
    /// any more go too.
    pub fn delete_faces(&mut self, faces: &[bool], isolated: bool) -> Selection {
        delete_polygons(&mut self.mesh, faces, false);
        drop_unused_map_vertices(&mut self.mesh);
        let renumber = isolated.then(|| drop_unused(&mut self.mesh));
        self.keep_used_edges(renumber.as_deref());
        Selection { level: Level::Face, items: Vec::new() }
    }

    /// Delete at vertex level: the vertices and every polygon using one.
    pub fn delete_vertices(&mut self, vertices: &[bool]) -> Selection {
        let faces: Vec<bool> = self.mesh.polygons.iter().map(|p| p.iter().any(|&i| vertices.get(i as usize).copied().unwrap_or(false))).collect();
        delete_polygons(&mut self.mesh, &faces, false);
        drop_unused_map_vertices(&mut self.mesh);
        let renumber = drop_unused(&mut self.mesh);
        self.keep_used_edges(Some(&renumber));
        Selection { level: Level::Vertex, items: Vec::new() }
    }

    /// Delete at edge level: every polygon beside a chosen edge.
    pub fn delete_edges(&mut self, chosen: &[bool]) -> Selection {
        let gone: HashSet<(u32, u32)> = self.edges.iter().zip(chosen).filter(|(_, on)| **on).map(|(&[a, b], _)| key(a, b)).collect();
        let faces: Vec<bool> = self.mesh.polygons.iter().map(|p| (0..p.len()).any(|k| gone.contains(&key(p[k], p[(k + 1) % p.len()])))).collect();
        delete_polygons(&mut self.mesh, &faces, false);
        drop_unused_map_vertices(&mut self.mesh);
        let renumber = drop_unused(&mut self.mesh);
        self.keep_used_edges(Some(&renumber));
        Selection { level: Level::Edge, items: Vec::new() }
    }

    /// Flip: the chosen polygons face the other way. An edge between a flipped polygon and one
    /// that is not would have both run the same way along it, so Max splits it: a copy is
    /// appended for each, in edge order (poly-ops: flip-two, 48 edges become 54).
    pub fn flip_faces(&mut self, faces: &[bool]) -> Selection {
        let edge_faces = self.edge_faces();
        let flipped = |f: &usize| faces.get(*f).copied().unwrap_or(false);
        let split: Vec<[u32; 2]> = self
            .edges
            .iter()
            .filter(|&&[a, b]| edge_faces.get(&key(a, b)).is_some_and(|fs| fs.len() == 2 && fs.iter().filter(|f| flipped(f)).count() == 1))
            .copied()
            .collect();
        self.edges.extend(split);
        flip_polygons(&mut self.mesh, faces);
        Selection::of(Level::Face, faces)
    }

    /// Flip Element: every polygon in an element holding a chosen polygon faces the other way.
    pub fn flip_elements(&mut self, faces: &[bool]) -> Selection {
        let elements = elements(&self.mesh.polygons);
        let chosen: HashSet<usize> = (0..faces.len()).filter(|&f| faces[f]).map(|f| elements[f]).collect();
        let which: Vec<bool> = elements.iter().map(|e| chosen.contains(e)).collect();
        flip_polygons(&mut self.mesh, &which);
        Selection::of(Level::Face, faces)
    }

    /// Smoothing groups on the chosen polygons: `clear` taken off, then `set` put on (smoothing-2027).
    pub fn set_smoothing(&mut self, faces: &[bool], set: u32, clear: u32) -> Selection {
        self.mesh.smoothing.resize(self.mesh.polygons.len(), 0);
        for (groups, _) in self.mesh.smoothing.iter_mut().zip(faces).filter(|(_, on)| **on) {
            *groups = (*groups & !clear) | set;
        }
        Selection::of(Level::Face, faces)
    }

    /// Auto Smooth on the chosen polygons: each connected run within `threshold` of each other (radians)
    /// takes the lowest group none of its neighbours has, the rest keeping theirs (smoothing-2027).
    pub fn auto_smooth(&mut self, faces: &[bool], threshold: f32) -> Selection {
        self.regroup(Some(faces), threshold);
        Selection::of(Level::Face, faces)
    }

    /// Set ID: the chosen polygons take material id `id` (0-based).
    pub fn set_material(&mut self, faces: &[bool], id: u16) -> Selection {
        let count = self.mesh.polygons.len();
        if self.mesh.materials.len() != count {
            self.mesh.materials.resize(count, 0);
        }
        for (m, _) in self.mesh.materials.iter_mut().zip(faces).filter(|(_, on)| **on) {
            *m = id;
        }
        Selection::of(Level::Face, faces)
    }

    /// Moves each vertex by its offset, by number: when the mesh has fewer or more vertices than
    /// offsets, only the ones both have (Max moves a recorded move's vertices so).
    pub fn offset(&mut self, offsets: &[[f32; 3]]) {
        for (p, d) in self.mesh.positions.iter_mut().zip(offsets) {
            *p = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
        }
    }

    /// Cap at border level: each border holding a chosen edge is closed by one new polygon at the
    /// end, running against the polygons beside it, so it faces out of the hole. Max's numbering
    /// (poly-ops: cap-top, cap-one): its corners start where the border's lowest-numbered edge
    /// ends; each corner takes the map vertex of the polygon beside the edge into it; it takes the
    /// material id of the polygon beside its first edge and the lowest smoothing group no
    /// polygon beside it uses; no edge is added. The edges stay selected.
    pub fn cap(&mut self, chosen: &[bool]) -> Selection {
        let mut capped: HashSet<usize> = HashSet::new();
        let picked: Vec<usize> = (0..self.edges.len()).filter(|&e| chosen.get(e).copied().unwrap_or(false)).collect();
        for e in picked {
            if capped.contains(&e) {
                continue;
            }
            let edge_faces = self.edge_faces();
            let index = self.edge_index();
            let border = |a: u32, b: u32| edge_faces.get(&key(a, b)).is_some_and(|fs| fs.len() == 1);
            let [x, y] = self.edges[e];
            if !border(x, y) {
                continue;
            }
            // Border steps as the polygons beside them run: `from → to` in polygon `face`.
            let mut into: HashMap<u32, (u32, usize)> = HashMap::new();
            for (f, p) in self.mesh.polygons.iter().enumerate() {
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    if border(a, b) {
                        into.insert(b, (a, f));
                    }
                }
            }
            // The cap runs against the polygons: from a vertex to the one before it in them.
            let mut corners = vec![y];
            let mut loop_edges = vec![index[&key(x, y)]];
            let mut at = y;
            while let Some(&(before, _)) = into.get(&at) {
                if before == y || corners.len() > self.mesh.positions.len() {
                    break;
                }
                loop_edges.push(index[&key(at, before)]);
                corners.push(before);
                at = before;
            }
            // Start where the lowest-numbered edge of the border ends.
            let lowest = loop_edges.iter().copied().min().unwrap_or(e);
            let [lx, ly] = self.edges[lowest];
            let start = corners.iter().position(|&v| v == ly).or_else(|| corners.iter().position(|&v| v == lx)).unwrap_or(0);
            corners.rotate_left(start);
            capped.extend(loop_edges.iter().copied());
            let n = corners.len();
            // The polygon beside the edge into each corner (the cap's previous corner to it).
            let beside: Vec<usize> = (0..n)
                .map(|k| {
                    let (prev, v) = (corners[(k + n - 1) % n], corners[k]);
                    edge_faces.get(&key(prev, v)).and_then(|fs| fs.first().copied()).unwrap_or(0)
                })
                .collect();
            let mesh = &mut self.mesh;
            let at: Vec<(usize, usize)> = (0..n).map(|k| (beside[k], mesh.polygons[beside[k]].iter().position(|&v| v == corners[k]).unwrap_or(0))).collect();
            for map in mesh.maps_mut() {
                let face: Vec<u32> = at.iter().map(|&(f, c)| map.faces.get(f).and_then(|face| face.get(c)).copied().unwrap_or(0)).collect();
                map.faces.push(face);
            }
            let first = edge_faces.get(&key(corners[0], corners[1 % n])).and_then(|fs| fs.first().copied()).unwrap_or(0);
            if !mesh.materials.is_empty() {
                let id = mesh.material(first);
                mesh.materials.push(id);
            }
            if !mesh.smoothing.is_empty() {
                let used = beside.iter().fold(0u32, |acc, &f| acc | mesh.smoothing.get(f).copied().unwrap_or(0));
                mesh.smoothing.push(if used == u32::MAX { 0 } else { 1 << (!used).trailing_zeros() });
            }
            if !mesh.diagonals.is_empty() {
                mesh.diagonals.push(Vec::new());
            }
            mesh.polygons.push(corners);
        }
        Selection::of(Level::Edge, chosen)
    }

    /// Remove at edge level (poly-ops: remove-u, remove-row, and their Clean forms; edit-poly). The
    /// polygons beside the chosen edges become one, the lowest-numbered, its corners traced round
    /// the edges that stay from its first corner that stays. A vertex left with one edge or none
    /// goes, with that edge (Max: "the vertex itself is deleted" when all or all but one of its
    /// edges are removed), and so on outward. With `clean` (Ctrl, Max's Clean Remove) a chosen
    /// edge's vertex left with exactly two edges goes too, the two becoming one under the lower
    /// number. Border edges are left. Edges that stay keep their order; vertices are numbered down.
    /// Removing every edge of a closed object leaves nothing (Max leaves a degenerate polygon).
    pub fn remove_edges_with(&mut self, chosen: &[bool], clean: bool) -> Result<Selection, String> {
        let edge_faces = self.edge_faces();
        let mut removed: HashSet<(u32, u32)> = self
            .edges
            .iter()
            .zip(chosen)
            .filter(|(e, on)| **on && edge_faces.get(&key(e[0], e[1])).is_some_and(|fs| fs.len() == 2))
            .map(|(&[a, b], _)| key(a, b))
            .collect();
        if removed.is_empty() {
            return Ok(Selection { level: Level::Edge, items: Vec::new() });
        }
        let touched: HashSet<u32> = removed.iter().flat_map(|&(a, b)| [a, b]).collect();
        // Spurs: a touched vertex left with one edge loses it, outward.
        let mut degree: HashMap<u32, usize> = HashMap::new();
        for &[a, b] in &self.edges {
            if !removed.contains(&key(a, b)) {
                *degree.entry(a).or_default() += 1;
                *degree.entry(b).or_default() += 1;
            }
        }
        let mut queue: Vec<u32> = touched.iter().copied().filter(|v| degree.get(v).copied().unwrap_or(0) == 1).collect();
        while let Some(v) = queue.pop() {
            if degree.get(&v).copied().unwrap_or(0) != 1 {
                continue;
            }
            let Some(&[a, b]) = self.edges.iter().find(|&&[a, b]| (a == v || b == v) && !removed.contains(&key(a, b))) else { continue };
            // A border edge is never removed.
            if edge_faces.get(&key(a, b)).is_none_or(|fs| fs.len() != 2) {
                continue;
            }
            removed.insert(key(a, b));
            for x in [a, b] {
                let d = degree.entry(x).or_default();
                *d = d.saturating_sub(1);
                if *d == 1 {
                    queue.push(x);
                }
            }
        }
        // The polygons each removed edge joins, grouped.
        let count = self.mesh.polygons.len();
        let mut parent: Vec<usize> = (0..count).collect();
        fn root(parent: &mut [usize], mut f: usize) -> usize {
            while parent[f] != f {
                parent[f] = parent[parent[f]];
                f = parent[f];
            }
            f
        }
        for k in &removed {
            if let Some(fs) = edge_faces.get(k) {
                for w in fs.windows(2) {
                    let (x, y) = (root(&mut parent, w[0]), root(&mut parent, w[1]));
                    parent[x.max(y)] = x.min(y);
                }
            }
        }
        let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
        for f in 0..count {
            if self.mesh.polygons[f].iter().enumerate().any(|(k, &a)| removed.contains(&key(a, self.mesh.polygons[f][(k + 1) % self.mesh.polygons[f].len()]))) {
                groups.entry(root(&mut parent, f)).or_default().push(f);
            }
        }
        let polygons = self.mesh.polygons.clone();
        let old_maps: Vec<Vec<Vec<u32>>> = self.mesh.maps().map(|m| m.faces.clone()).collect();
        let mut dead = vec![false; count];
        let mut keys: Vec<usize> = groups.keys().copied().collect();
        keys.sort_unstable();
        for g in keys {
            let mut members = groups[&g].clone();
            members.sort_unstable();
            // The sides that stay, as (from, to, polygon, corner).
            let mut sides: Vec<(u32, u32, usize, usize)> = Vec::new();
            for &f in &members {
                let p = &polygons[f];
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    if !removed.contains(&key(a, b)) {
                        sides.push((a, b, f, k));
                    }
                }
            }
            let first = members[0];
            for &f in &members[1..] {
                dead[f] = true;
            }
            if sides.is_empty() {
                dead[first] = true;
                continue;
            }
            // Start at the lowest polygon's first side that stays, then follow the sides.
            let start = sides.iter().position(|s| s.2 == first).unwrap_or(0);
            let mut used = vec![false; sides.len()];
            let mut corners: Vec<(usize, usize)> = Vec::new();
            let mut at = start;
            loop {
                used[at] = true;
                let (_, to, f, k) = sides[at];
                corners.push((f, k));
                // The next side from `to`: in the same polygon if it continues there, else any.
                let next = sides.iter().enumerate().filter(|(i, s)| !used[*i] && s.0 == to).min_by_key(|(_, s)| (s.2 != f, s.2)).map(|(i, _)| i);
                match next {
                    Some(i) => at = i,
                    None => break,
                }
            }
            if sides[at].1 != sides[start].0 || used.iter().any(|u| !u) {
                return Err("remove: the edges would leave a polygon with a hole or in pieces; not done yet".into());
            }
            for (c, map) in self.mesh.maps_mut().enumerate() {
                if map.faces.len() == count {
                    map.faces[first] = corners.iter().map(|&(f, k)| old_maps[c][f][k]).collect();
                }
            }
            self.mesh.polygons[first] = corners.iter().map(|&(f, k)| polygons[f][k]).collect();
            if let Some(d) = self.mesh.diagonals.get_mut(first) {
                d.clear();
            }
        }
        // Clean: a touched vertex left with two edges goes, the two edges becoming one.
        if clean {
            let mut degree: HashMap<u32, Vec<usize>> = HashMap::new();
            for (e, &[a, b]) in self.edges.iter().enumerate() {
                if !removed.contains(&key(a, b)) {
                    degree.entry(a).or_default().push(e);
                    degree.entry(b).or_default().push(e);
                }
            }
            let mut gone: Vec<u32> = touched.iter().copied().filter(|v| degree.get(v).is_some_and(|es| es.len() == 2)).collect();
            gone.sort_unstable();
            for v in gone {
                let es: Vec<usize> =
                    self.edges.iter().enumerate().filter(|(_, e)| e.contains(&v) && !removed.contains(&key(e[0], e[1]))).map(|(i, _)| i).collect();
                let [low, high] = es[..] else { continue };
                let other = |e: [u32; 2]| if e[0] == v { e[1] } else { e[0] };
                let (x, y) = (other(self.edges[low]), other(self.edges[high]));
                if x == y {
                    continue;
                }
                // The lower keeps its number, running as it ran.
                self.edges[low] = if self.edges[low][0] == v { [y, x] } else { [x, y] };
                removed.insert(key(self.edges[high][0], self.edges[high][1]));
                for (f, p) in self.mesh.polygons.iter_mut().enumerate() {
                    if let Some(k) = p.iter().position(|&w| w == v) {
                        p.remove(k);
                        if let Some(d) = self.mesh.diagonals.get_mut(f) {
                            d.clear();
                        }
                        for map in self.mesh.uvs.iter_mut().chain(self.mesh.channels.iter_mut().map(|(_, m)| m)) {
                            if let Some(face) = map.faces.get_mut(f) {
                                face.remove(k);
                            }
                        }
                    }
                }
            }
        }
        delete_polygons(&mut self.mesh, &dead, false);
        drop_unused_map_vertices(&mut self.mesh);
        let renumber = drop_unused(&mut self.mesh);
        self.keep_used_edges(Some(&renumber));
        Ok(Selection { level: Level::Edge, items: Vec::new() })
    }

    /// Connect at vertex level: each polygon holding two of the chosen vertices, not neighbours in
    /// it, is cut in two along a new edge between them. With them at corners `i < j`, the corners
    /// from `i` to `j` become a new polygon at the end and the polygon keeps the rest; the new
    /// edge runs from the vertex at `i` (probed on a 3 by 3 Plane: connecting 1 and 6 makes
    /// `5, 1, 6` and `1, 2, 6`).
    pub fn connect_vertices(&mut self, chosen: &[bool]) -> Result<Selection, String> {
        let on = |v: u32| chosen.get(v as usize).copied().unwrap_or(false);
        for f in 0..self.mesh.polygons.len() {
            let p = self.mesh.polygons[f].clone();
            let picked: Vec<usize> = (0..p.len()).filter(|&k| on(p[k])).collect();
            match picked[..] {
                [] | [_] => continue,
                [i, j] => {
                    if j - i == 1 || (i == 0 && j == p.len() - 1) {
                        continue;
                    }
                    self.push_part(f, &(i..=j).collect::<Vec<_>>());
                    let rest: Vec<usize> = (0..=i).chain(j..p.len()).collect();
                    self.keep_corners(f, &rest);
                    self.edges.push([p[i], p[j]]);
                }
                _ => return Err("Connect vertices with more than two chosen in one polygon is not replayed yet".into()),
            }
        }
        Ok(Selection::of(Level::Vertex, chosen))
    }

    /// Connect at edge level: each chosen edge is divided into `segments + 1` pieces, and each
    /// polygon holding two of them is cut across between their new vertices. Max's numbering
    /// (poly-ops: connect-one, connect-two, connect-row):
    ///
    /// - the edges are divided in edge order, each at `k / (segments + 1)` from its first vertex to
    ///   its second, as pinch and slide move them; the edge keeps its first piece and the
    ///   others are appended in order along it;
    /// - then each polygon, in order, is cut `segments` times between its two divided edges, the
    ///   lower-numbered one first: the k-th cut joins the k-th new vertex of one, counted from the
    ///   corner the two share a side with, to the k-th of the other, the first half of them in order
    ///   from the first edge to the second, then the rest from the far end back, from the second to
    ///   the first (so the polygon keeps the middle strip);
    /// - a cut from `s` to `e` makes a new polygon of the corners from `s` round to `e`, and the
    ///   polygon keeps the rest in their order; the cut's edge is appended, and the cuts are left
    ///   selected.
    pub fn connect_edges(&mut self, chosen: &[bool], segments: usize, pinch: f32, slide: f32) -> Selection {
        let segments = segments.max(1);
        let picked: Vec<usize> = (0..self.edges.len()).filter(|&e| chosen.get(e).copied().unwrap_or(false)).collect();
        // Where along an edge the k-th new vertex sits (k from 1). Pinch scales their spacing about
        // the middle by f = 1 + p ((n + 1) + p (3 - n)) / (2 (n - 1)), p the pinch as a fraction and n
        // the segments, and slide moves them all by its fraction of that spacing, held to the edge
        // (poly-ops: the connect-pinch and connect-slide cases, 1 to 5 segments, every vertex).
        let (p, count) = (pinch / 100.0, segments as f32);
        let f = if segments > 1 { 1.0 + p * ((count + 1.0) + p * (3.0 - count)) / (2.0 * (count - 1.0)) } else { 1.0 };
        let spacing = f / (count + 1.0);
        let at = |k: usize| (0.5 + (k as f32 / (count + 1.0) - 0.5) * f + slide / 100.0 * spacing).clamp(0.0, 1.0);
        // Each divided edge's new vertices, from its first vertex to its second.
        let mut divided: HashMap<(u32, u32), (u32, Vec<u32>)> = HashMap::new();
        let mut order: Vec<(u32, u32)> = Vec::new();
        for &e in &picked {
            let [a, b] = self.edges[e];
            if divided.contains_key(&key(a, b)) {
                continue;
            }
            let (pa, pb) = (self.mesh.positions[a as usize], self.mesh.positions[b as usize]);
            let mut fresh = Vec::with_capacity(segments);
            for k in 1..=segments {
                let t = at(k);
                self.mesh.positions.push([0, 1, 2].map(|c| pa[c] + (pb[c] - pa[c]) * t));
                fresh.push(self.mesh.positions.len() as u32 - 1);
            }
            self.edges[e] = [a, fresh[0]];
            for pair in fresh.windows(2) {
                self.edges.push([pair[0], pair[1]]);
            }
            self.edges.push([fresh[segments - 1], b]);
            divided.insert(key(a, b), (a, fresh));
            order.push((a, b));
        }
        // The new vertices go into every polygon beside a divided edge, with map vertices between
        // the map corners there (one set per pair of map vertices).
        let ts: Vec<f32> = (1..=segments).map(at).collect();
        let mut inserted: Vec<Vec<(usize, (u32, u32))>> = vec![Vec::new(); self.mesh.polygons.len()];
        // Map vertices are made edge by edge, and for each edge polygon by polygon beside it
        // (connect-cube); polygons sharing both map vertices of an edge share the new ones.
        let mut map_made: Vec<HashMap<(u32, u32, u32), u32>> = vec![HashMap::new(); self.mesh.maps().count()];
        let map_point = |a: u32, b: u32, t: f32| if a <= b { (a, b, (t * 1e5).round() as u32) } else { (b, a, ((1.0 - t) * 1e5).round() as u32) };
        let edge_faces = self.edge_faces();
        for &(a, b) in &order {
            let mut beside = edge_faces.get(&key(a, b)).cloned().unwrap_or_default();
            beside.sort_unstable();
            for f in beside {
                let p = &self.mesh.polygons[f];
                let (Some(ka), Some(kb)) = (p.iter().position(|&v| v == a), p.iter().position(|&v| v == b)) else { continue };
                for (map, made) in self.mesh.maps_mut().zip(map_made.iter_mut()) {
                    let Some(face) = map.faces.get(f) else { continue };
                    let (mi, mj) = (face.get(ka).copied().unwrap_or(0), face.get(kb).copied().unwrap_or(0));
                    for &t in &ts {
                        made.entry(map_point(mi, mj, t)).or_insert_with(|| {
                            let (ci, cj) = (map.coords.get(mi as usize).copied().unwrap_or_default(), map.coords.get(mj as usize).copied().unwrap_or_default());
                            map.coords.push([ci[0] + (cj[0] - ci[0]) * t, ci[1] + (cj[1] - ci[1]) * t]);
                            map.coords.len() as u32 - 1
                        });
                    }
                }
            }
        }
        for (f, sides) in inserted.iter_mut().enumerate() {
            let p = self.mesh.polygons[f].clone();
            let mut corners: Vec<u32> = Vec::with_capacity(p.len() + segments * 2);
            // For each corner: the old corner it is, or the two it lies between and how far.
            let mut source: Vec<Result<usize, (usize, usize, f32)>> = Vec::new();
            for k in 0..p.len() {
                let (x, y) = (p[k], p[(k + 1) % p.len()]);
                corners.push(x);
                source.push(Ok(k));
                if let Some((a, fresh)) = divided.get(&key(x, y)) {
                    let list: Vec<(u32, f32)> = if *a == x {
                        fresh.iter().copied().zip(ts.iter().copied()).collect()
                    } else {
                        fresh.iter().rev().copied().zip(ts.iter().rev().map(|t| 1.0 - t)).collect()
                    };
                    sides.push((corners.len(), key(x, y)));
                    for (v, t) in list {
                        corners.push(v);
                        source.push(Err((k, (k + 1) % p.len(), t)));
                    }
                }
            }
            if corners.len() == p.len() {
                continue;
            }
            for (map, made) in self.mesh.maps_mut().zip(map_made.iter_mut()) {
                let Some(old) = map.faces.get(f).cloned() else { continue };
                let mut face = Vec::with_capacity(corners.len());
                for &s in &source {
                    match s {
                        Ok(k) => face.push(old.get(k).copied().unwrap_or(0)),
                        Err((i, j, t)) => {
                            let (mi, mj) = (old.get(i).copied().unwrap_or(0), old.get(j).copied().unwrap_or(0));
                            // Polygons sharing both map vertices share the new one (counted from
                            // the lower-numbered map vertex).
                            let id = map_point(mi, mj, t);
                            let v = *made.entry(id).or_insert_with(|| {
                                let (ci, cj) =
                                    (map.coords.get(mi as usize).copied().unwrap_or_default(), map.coords.get(mj as usize).copied().unwrap_or_default());
                                map.coords.push([ci[0] + (cj[0] - ci[0]) * t, ci[1] + (cj[1] - ci[1]) * t]);
                                map.coords.len() as u32 - 1
                            });
                            face.push(v);
                        }
                    }
                }
                map.faces[f] = face;
            }
            self.mesh.polygons[f] = corners;
            if let Some(d) = self.mesh.diagonals.get_mut(f) {
                d.clear();
            }
        }
        // The cuts, polygon by polygon.
        let first_cut = self.edges.len();
        let index = self.edge_index();
        for (f, sides) in inserted.into_iter().enumerate() {
            let [(start_a, ka), (start_b, kb)] = sides[..] else { continue };
            let order = |k: (u32, u32)| index.get(&k).copied().unwrap_or(usize::MAX);
            let (sa, sb) = if order(ka) <= order(kb) { (start_a, start_b) } else { (start_b, start_a) };
            let p = self.mesh.polygons[f].clone();
            let (first, second) = (&p[sa..sa + segments], &p[sb..sb + segments]);
            let pairs: Vec<(u32, u32)> = (0..segments).map(|k| (first[segments - 1 - k], second[k])).collect();
            // Each cut goes into whichever piece of the polygon now holds both its vertices.
            let mut pieces = vec![f];
            // From both ends toward the middle: the first half forward, then the rest from the far
            // end, backward (connect-pinch-four and -five).
            let forward = segments.div_ceil(2);
            let order: Vec<usize> = (0..forward).chain((forward..segments).rev()).collect();
            for k in order {
                let (x, y) = pairs[k];
                let (s, e) = if k < forward { (x, y) } else { (y, x) };
                let holds = |g: &usize| self.mesh.polygons[*g].contains(&s) && self.mesh.polygons[*g].contains(&e);
                let Some(&g) = pieces.iter().find(|g| holds(g)) else { continue };
                self.cut(g, s, e);
                pieces.push(self.mesh.polygons.len() - 1);
                self.edges.push([s, e]);
            }
        }
        Selection { level: Level::Edge, items: (first_cut as u32..self.edges.len() as u32).collect() }
    }

    /// Cuts polygon `f` from corner vertex `s` to `e`: the corners from `s` round to `e` become a
    /// new polygon at the end, and `f` keeps the others in their order.
    fn cut(&mut self, f: usize, s: u32, e: u32) {
        let p = self.mesh.polygons[f].clone();
        let (Some(i), Some(j)) = (p.iter().position(|&v| v == s), p.iter().position(|&v| v == e)) else { return };
        let n = p.len();
        let mut part = vec![i];
        let mut k = i;
        while k != j {
            k = (k + 1) % n;
            part.push(k);
        }
        let inside: HashSet<usize> = part[1..part.len() - 1].iter().copied().collect();
        let rest: Vec<usize> = (0..n).filter(|k| !inside.contains(k)).collect();
        self.push_part(f, &part);
        self.keep_corners(f, &rest);
    }

    /// Extrude at vertex level: each chosen vertex is lifted `height` along its normal, and every
    /// polygon round it gives up a corner triangle `width` along its edges.
    pub fn extrude_vertices(&mut self, chosen: &[bool], height: f32, width: f32) -> Selection {
        let lifted: HashSet<u32> = (0..self.mesh.positions.len() as u32).filter(|&v| chosen.get(v as usize).copied().unwrap_or(false)).collect();
        self.extrude_points(&lifted, &HashSet::new(), height, width);
        Selection::of(Level::Vertex, chosen)
    }

    /// Extrude at edge level: each chosen edge is lifted `height` (its vertices along their
    /// normals), and the polygons beside it give up a strip `width` wide along their other edges.
    pub fn extrude_edges(&mut self, chosen: &[bool], height: f32, width: f32) -> Selection {
        let ridges: HashSet<(u32, u32)> = self.edges.iter().zip(chosen).filter(|(_, on)| **on).map(|(&[a, b], _)| key(a, b)).collect();
        let lifted: HashSet<u32> = ridges.iter().flat_map(|&(a, b)| [a, b]).collect();
        self.extrude_points(&lifted, &ridges, height, width);
        Selection::of(Level::Edge, chosen)
    }

    /// Extrude at vertex or edge level (`ridges` the chosen edges). Max's numbering (poly-ops:
    /// extrude-vertex-*, extrude-edge-*):
    ///
    /// - every other edge at a lifted vertex is divided `width` from it, in edge order; at vertex
    ///   level the edge keeps the piece from its first vertex, at edge level the piece away from
    ///   the lifted vertex, and the other piece is appended;
    /// - each polygon at a lifted vertex trades the corner for the new vertices on the edges in and
    ///   out of it (the one on the edge in goes before the corner, which for its first corner is
    ///   the end), and loses a corner on a chosen edge;
    /// - each such polygon, in order, gives one new polygon per corner, `in′, v, out′`, or per
    ///   chosen edge `a → b` in it, `in′(a), a, b, out′(b)`, with its material id and no smoothing
    ///   group; their edges `in′ → out′` follow the divided pieces;
    /// - the lifted vertices move `height` along the normalised sum of their polygons' normals.
    fn extrude_points(&mut self, lifted: &HashSet<u32>, ridges: &HashSet<(u32, u32)>, height: f32, width: f32) {
        let edge_level = !ridges.is_empty();
        // Normals before anything moves.
        let mut normals: HashMap<u32, [f32; 3]> = HashMap::new();
        // At edge level a vertex lifts along the polygons beside the chosen edges only.
        for p in &self.mesh.polygons {
            let beside_ridge = (0..p.len()).any(|k| ridges.contains(&key(p[k], p[(k + 1) % p.len()])));
            if edge_level && !beside_ridge {
                continue;
            }
            let n = unit(newell(&self.mesh.positions, p));
            for &v in p.iter().filter(|v| lifted.contains(v)) {
                let s = normals.entry(v).or_insert([0.0; 3]);
                *s = [s[0] + n[0], s[1] + n[1], s[2] + n[2]];
            }
        }
        // Divide the edges at the lifted vertices: the new vertex by (edge, lifted end).
        let mut fresh: HashMap<((u32, u32), u32), u32> = HashMap::new();
        let mut divided: Vec<((u32, u32), u32, f32)> = Vec::new();
        for e in 0..self.edges.len() {
            let [a, b] = self.edges[e];
            if ridges.contains(&key(a, b)) {
                continue;
            }
            // Both ends lifted (two neighbouring vertices chosen): neither point passes the middle.
            let both = lifted.contains(&a) && lifted.contains(&b);
            let mut points: Vec<(u32, u32)> = Vec::new();
            for (v, other) in [(a, b), (b, a)] {
                if !lifted.contains(&v) || fresh.contains_key(&(key(a, b), v)) {
                    continue;
                }
                let (pv, po) = (self.mesh.positions[v as usize], self.mesh.positions[other as usize]);
                let length = (0..3).map(|k| (po[k] - pv[k]).powi(2)).sum::<f32>().sqrt();
                let t = if length > 0.0 { (width / length).min(if both { 0.5 } else { 1.0 }) } else { 0.0 };
                self.mesh.positions.push([0, 1, 2].map(|k| pv[k] + (po[k] - pv[k]) * t));
                let n = self.mesh.positions.len() as u32 - 1;
                fresh.insert((key(a, b), v), n);
                divided.push((key(a, b), v, t));
                points.push((v, n));
            }
            // Each point divides the piece of the edge it lies on (the second, when both ends are
            // lifted, the piece the first left it on): the piece keeps its number, holding the part
            // from its first vertex at vertex level and the part away from the lifted vertex at
            // edge level (extrude-edge-two keeps the middle), and the other part is appended.
            let mut pieces = vec![e];
            for (v, n) in points {
                let Some(&at) = pieces.iter().find(|&&i| self.edges[i].contains(&v)) else { continue };
                let [x, y] = self.edges[at];
                let (kept, other_piece) = if edge_level && x == v { ([n, y], [x, n]) } else { ([x, n], [n, y]) };
                self.edges[at] = kept;
                self.edges.push(other_piece);
                pieces.push(self.edges.len() - 1);
            }
        }
        // Map vertices, edge by edge and polygon by polygon beside each, shared where polygons
        // share both map vertices.
        let edge_faces = self.edge_faces();
        let mut map_made: Vec<HashMap<(u32, u32, u32), u32>> = vec![HashMap::new(); self.mesh.maps().count()];
        let map_point = |a: u32, b: u32, t: f32| if a <= b { (a, b, (t * 1e5).round() as u32) } else { (b, a, ((1.0 - t) * 1e5).round() as u32) };
        for &(k, v, t) in &divided {
            let mut beside = edge_faces.get(&k).cloned().unwrap_or_default();
            beside.sort_unstable();
            let other = if k.0 == v { k.1 } else { k.0 };
            for f in beside {
                let p = &self.mesh.polygons[f];
                let (Some(kv), Some(ko)) = (p.iter().position(|&x| x == v), p.iter().position(|&x| x == other)) else { continue };
                for (map, made) in self.mesh.maps_mut().zip(map_made.iter_mut()) {
                    let Some(face) = map.faces.get(f) else { continue };
                    let (mv, mo) = (face.get(kv).copied().unwrap_or(0), face.get(ko).copied().unwrap_or(0));
                    made.entry(map_point(mv, mo, t)).or_insert_with(|| {
                        let (cv, co) = (map.coords.get(mv as usize).copied().unwrap_or_default(), map.coords.get(mo as usize).copied().unwrap_or_default());
                        map.coords.push([cv[0] + (co[0] - cv[0]) * t, cv[1] + (co[1] - cv[1]) * t]);
                        map.coords.len() as u32 - 1
                    });
                }
            }
        }
        let ts: HashMap<((u32, u32), u32), f32> = divided.iter().map(|&(k, v, t)| ((k, v), t)).collect();
        // Rewrite each polygon at a lifted vertex, and collect the pieces it gives.
        let count = self.mesh.polygons.len();
        // Each piece: the polygon it came from, its corners, and its face in each map channel.
        let mut pieces: Vec<(usize, Vec<u32>, Vec<Vec<u32>>)> = Vec::new();
        for f in 0..count {
            let p = self.mesh.polygons[f].clone();
            if !p.iter().any(|v| lifted.contains(v)) {
                continue;
            }
            let n = p.len();
            let new_on = |v: u32, w: u32| fresh.get(&(key(v, w), v)).copied();
            // Corners as (vertex, old corner it is, or the edge and fraction it lies on).
            type Corner = (u32, Option<usize>, Option<(u32, u32, f32)>);
            let mut out: Vec<Corner> = Vec::new();
            let mut tail: Vec<Corner> = Vec::new();
            for k in 0..n {
                let (prev, v, next) = (p[(k + n - 1) % n], p[k], p[(k + 1) % n]);
                if !lifted.contains(&v) {
                    out.push((v, Some(k), None));
                    continue;
                }
                if let Some(i) = new_on(v, prev) {
                    let c = (i, None, Some((v, prev, ts[&(key(v, prev), v)])));
                    if k == 0 { tail.push(c) } else { out.push(c) }
                }
                if let Some(o) = new_on(v, next) {
                    out.push((o, None, Some((v, next, ts[&(key(v, next), v)]))));
                }
            }
            out.extend(tail);
            // The pieces: a triangle per lifted corner whose edges in and out are both divided,
            // a strip per chosen edge.
            // In corner order, the first corner's last (as its corner moved to the end).
            let mut made: Vec<Vec<Corner>> = Vec::new();
            for k in (1..n).chain([0]) {
                let (prev, v, next) = (p[(k + n - 1) % n], p[k], p[(k + 1) % n]);
                if !lifted.contains(&v) {
                    continue;
                }
                let into_ridge = ridges.contains(&key(prev, v));
                let out_of_ridge = ridges.contains(&key(v, next));
                match (into_ridge, out_of_ridge) {
                    (false, false) => {
                        if let (Some(i), Some(o)) = (new_on(v, prev), new_on(v, next)) {
                            made.push(vec![
                                (i, None, Some((v, prev, ts[&(key(v, prev), v)]))),
                                (v, Some(k), None),
                                (o, None, Some((v, next, ts[&(key(v, next), v)]))),
                            ]);
                        }
                    }
                    (false, true) => {
                        // A strip along the chosen edge v → next.
                        let k2 = (k + 1) % n;
                        let after = p[(k2 + 1) % n];
                        if let (Some(i), Some(o)) = (new_on(v, prev), new_on(next, after)) {
                            made.push(vec![
                                (i, None, Some((v, prev, ts[&(key(v, prev), v)]))),
                                (v, Some(k), None),
                                (next, Some(k2), None),
                                (o, None, Some((next, after, ts[&(key(next, after), next)]))),
                            ]);
                        }
                    }
                    _ => {}
                }
            }
            // The polygon's map face, rewritten the same way.
            let resolve = |map: &crate::MapChannel, made: &HashMap<(u32, u32, u32), u32>, c: &Corner| -> u32 {
                match *c {
                    (_, Some(k), _) => map.faces.get(f).and_then(|face| face.get(k)).copied().unwrap_or(0),
                    (_, None, Some((v, w, t))) => {
                        let face = map.faces.get(f);
                        let at = |x: u32| p.iter().position(|&y| y == x).and_then(|k| face.and_then(|face| face.get(k)).copied()).unwrap_or(0);
                        made.get(&map_point(at(v), at(w), t)).copied().unwrap_or(0)
                    }
                    _ => 0,
                }
            };
            let mut piece_maps: Vec<Vec<Vec<u32>>> = vec![Vec::new(); made.len()];
            for (map, made_map) in self.mesh.maps_mut().zip(map_made.iter()) {
                let face: Vec<u32> = out.iter().map(|c| resolve(map, made_map, c)).collect();
                for (slot, piece) in piece_maps.iter_mut().zip(&made) {
                    slot.push(piece.iter().map(|c| resolve(map, made_map, c)).collect());
                }
                if let Some(slot) = map.faces.get_mut(f) {
                    *slot = face;
                }
            }
            self.mesh.polygons[f] = out.iter().map(|c| c.0).collect();
            if let Some(d) = self.mesh.diagonals.get_mut(f) {
                d.clear();
            }
            for (piece, maps) in made.into_iter().zip(piece_maps) {
                pieces.push((f, piece.iter().map(|c| c.0).collect(), maps));
            }
        }
        // The pieces at the end, in polygon order, and their edges in′ → out′.
        for (f, corners, maps) in &pieces {
            let mesh = &mut self.mesh;
            for (map, face) in mesh.maps_mut().zip(maps) {
                map.faces.push(face.clone());
            }
            mesh.polygons.push(corners.clone());
            if !mesh.materials.is_empty() {
                let id = mesh.material(*f);
                mesh.materials.push(id);
            }
            if !mesh.smoothing.is_empty() {
                mesh.smoothing.push(0);
            }
            if !mesh.diagonals.is_empty() {
                mesh.diagonals.push(Vec::new());
            }
            self.edges.push([corners[0], corners[corners.len() - 1]]);
        }
        // Lift.
        for &v in lifted {
            let d = unit(normals.get(&v).copied().unwrap_or([0.0; 3])).map(|x| x * height);
            let p = &mut self.mesh.positions[v as usize];
            *p = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
        }
    }

    /// Chamfer at edge level whatever is chosen: the one-segment forms checked item for item against Max
    /// ([`Self::chamfer_edges`], [`Self::chamfer_edges_quad`]); what they refuse, and more segments, through
    /// the Chamfer modifier's code, which is checked by its points and numbers the result its own way.
    /// Answers how far the numbers are Max's; refuses what neither takes, as a chosen edge on an open border.
    pub fn chamfer_any(&mut self, chosen: &[bool], amount: f32, segments: usize, quad: bool, open: bool) -> Result<(Selection, Numbering), String> {
        // Where two chosen edges turn in a polygon's corner, which point keeps a vertex's number follows a rule not
        // worked out (chamfer-meet-2027's MeetCorner, MeetTurn, MeetRim): the polygons and edges from before keep
        // theirs, and so do the vertices numbered below every chamfered one.
        let turned = self.turned_vertices(chosen);
        let before = Bounds { vertices: self.mesh.positions.len(), edges: self.edges.len(), polygons: self.mesh.polygons.len() };
        let sure = |b: Bounds| match turned {
            Some((lowest, _)) => Bounds { vertices: b.vertices.min(lowest), edges: b.edges.min(before.edges), polygons: b.polygons.min(before.polygons) },
            None => b,
        };
        let exact = if segments > 1 {
            Err(String::new())
        } else if quad {
            self.chamfer_edges_quad(chosen, amount)
        } else {
            self.chamfer_edges(chosen, amount, open)
        };
        match exact {
            // One segment: every polygon is Max's, and every edge unless a turn has more than two points (MeetTurn,
            // MeetTee: its end polygon's edges start where its first point does).
            Ok(selection) => Ok((
                selection,
                match turned {
                    Some((lowest, wide)) => {
                        Numbering::Anchored(Bounds { vertices: lowest, edges: if wide { before.edges } else { usize::MAX }, polygons: usize::MAX })
                    }
                    None => Numbering::Max,
                },
            )),
            Err(reason) => {
                let edges: Vec<[u32; 2]> = self.edges.iter().zip(chosen).filter(|(_, on)| **on).map(|(e, _)| *e).collect();
                let mitering = if quad { 0 } else { 4 };
                let chamfer = crate::modifier::Chamfer {
                    edges: Some(edges),
                    amount,
                    segments,
                    mitering,
                    depth: 0.5,
                    open,
                    limit: None,
                    limit_effect: false,
                    smooth: Some(30f32.to_radians()),
                    poly_curve: true,
                    material: None,
                    unbuilt: None,
                    amounts: None,
                    smart: false,
                    kept: None,
                };
                let mut mesh = self.mesh.clone();
                chamfer.run(&mut mesh, None);
                if mesh.positions.len() == self.mesh.positions.len() && mesh.polygons == self.mesh.polygons {
                    return Err(if reason.is_empty() { "the chosen edges cannot be chamfered".to_string() } else { reason });
                }
                // Max numbers a chamfer with segments as its one-segment chamfer, the rest after: what that one numbers
                // keeps its number (poly-ops-2027, ChamferEdgeCubeSegs beside ChamferEdgeCubeStandard).
                let mut one = self.clone();
                let base = if quad { one.chamfer_edges_quad(chosen, amount) } else { one.chamfer_edges(chosen, amount, open) };
                let original_faces = self.mesh.polygons.len();
                match base.ok().and_then(|_| anchored(&one, &mesh, original_faces, amount * 0.75)) {
                    Some((poly, bounds)) => {
                        *self = poly;
                        Ok((Selection { level: Level::Edge, items: Vec::new() }, Numbering::Anchored(sure(bounds))))
                    }
                    None => {
                        *self = Poly::new(mesh);
                        Ok((Selection { level: Level::Edge, items: Vec::new() }, Numbering::Ours))
                    }
                }
            }
        }
    }

    /// The lowest-numbered vertex at the end of a chosen edge, when two chosen edges turn in some polygon's corner away
    /// from an open border (on one, BorderCorner is Max's throughout); and whether such a vertex has four edges or more.
    fn turned_vertices(&self, chosen: &[bool]) -> Option<(usize, bool)> {
        let ridges: HashSet<(u32, u32)> =
            (0..self.edges.len()).filter(|&e| chosen.get(e).copied().unwrap_or(false)).map(|e| key(self.edges[e][0], self.edges[e][1])).collect();
        let faces = self.edge_faces();
        let on_border = |v: u32| faces.iter().any(|(&(a, b), f)| (a == v || b == v) && f.len() == 1);
        let edges_at = |v: u32| self.edges.iter().filter(|e| e[0] == v || e[1] == v).count();
        let mut turning: Vec<u32> = Vec::new();
        for p in &self.mesh.polygons {
            let n = p.len();
            for k in 0..n {
                if ridges.contains(&key(p[(k + n - 1) % n], p[k])) && ridges.contains(&key(p[k], p[(k + 1) % n])) && !on_border(p[k]) {
                    turning.push(p[k]);
                }
            }
        }
        let lowest = ridges.iter().map(|&(a, _)| a as usize).min()?;
        (!turning.is_empty()).then(|| (lowest, turning.iter().any(|&v| edges_at(v) >= 4)))
    }

    /// Chamfer at edge level, Standard with one segment: each chosen edge becomes a strip `amount`
    /// wide, with an end polygon at each of its vertices. Max's numbering (poly-ops:
    /// chamfer-edge-standard, -two, -cube-standard, -open):
    ///
    /// - the edges' vertices are taken in vertex order. Round each, starting at its lowest-numbered
    ///   polygon and stepping to the polygon across the edge into its corner, every edge that is not
    ///   chamfered gets a point `amount` along it from the vertex: the first keeps the vertex's
    ///   number (the vertex moves there), the others are appended, and the edge's end there moves
    ///   to its point;
    /// - a polygon's corner at such a vertex becomes, in place, the points on its edges in and out
    ///   of it (none on a chamfered one);
    /// - in each map channel, the polygons round the vertex sharing one map vertex share their
    ///   points' map vertices: the point met first takes the map vertex, moved along the map edge,
    ///   and the others get new ones, point by point;
    /// - then, vertex by vertex, an end polygon of its points in that order (two points make only
    ///   an edge), with the material of the polygon the edge runs backwards in (b → a); then per
    ///   edge, in edge order, a strip (a's point on the a → b polygon's side, a's on the other
    ///   side, b's on the other side, b's on the a → b side) with the a → b polygon's material.
    ///   The edge keeps the a → b side's number, the new polygons' edges are appended as they
    ///   come, and the edges and the strips' far sides are left selected;
    /// - a new polygon's map is the b → a polygon's, unfolded flat across where they meet;
    /// - smoothing groups are worked out again over the whole object (30°), as Chamfer's Smooth
    ///   does by default.
    ///
    /// Open leaves the new polygons out, keeping their edges along the old polygons.
    ///
    /// Chosen edges may meet (chamfer-meet-2027). Two running on through a vertex with one unchosen edge each
    /// side: the walk's points start after the second chosen edge it crosses. Two or more turning in a polygon's
    /// corner: that polygon gets a point inside it, square from both, met in the walk as its corner is. On an open
    /// border the walk runs from the polygon whose edge out of the vertex is on the border, taking that edge's point
    /// first, to the other border; a border edge's missing side is the point along the next border edge, or the
    /// vertex's own place where that edge is chosen too. Which point keeps the number where a turn has three or more
    /// points is not Max's (MeetTurn, MeetTee): `chamfer_any` says how far its numbers can be relied on.
    pub fn chamfer_edges(&mut self, chosen: &[bool], amount: f32, open: bool) -> Result<Selection, String> {
        let picked: Vec<usize> = (0..self.edges.len()).filter(|&e| chosen.get(e).copied().unwrap_or(false)).collect();
        let ridges: HashSet<(u32, u32)> = picked.iter().map(|&e| key(self.edges[e][0], self.edges[e][1])).collect();
        let edge_faces = self.edge_faces();
        let mut ends: Vec<u32> = Vec::new();
        for &e in &picked {
            let [a, b] = self.edges[e];
            if edge_faces.get(&key(a, b)).is_none_or(|f| f.is_empty() || f.len() > 2) {
                return Err("chamfering an edge that is not between one or two polygons is not done yet".into());
            }
            ends.extend([a, b]);
        }
        ends.sort_unstable();
        // Two chosen edges may meet at a vertex: running on through it with one unchosen edge on each side, or turning
        // in one polygon's corner, or three or more, each polygon turning between two of them (chamfer-meet-2027).
        let edge_count = |v: u32| self.edges.iter().filter(|e| e[0] == v || e[1] == v).count();
        let mut k = 0;
        while k < ends.len() {
            let v = ends[k];
            let times = ends[k..].iter().take_while(|&&w| w == v).count();
            let corner_both = self.mesh.polygons.iter().any(|p| {
                p.iter().position(|&x| x == v).is_some_and(|i| {
                    let n = p.len();
                    ridges.contains(&key(p[(i + n - 1) % n], v)) && ridges.contains(&key(p[(i + 1) % n], v))
                })
            });
            if times == 2 && !corner_both && edge_count(v) != 4 {
                return Err("chamfering edges that meet at a vertex is not done yet".into());
            }
            k += times;
        }
        ends.dedup();
        let polygons = self.mesh.polygons.clone();
        let positions = self.mesh.positions.clone();
        let corner = |f: usize, v: u32| polygons[f].iter().position(|&x| x == v);
        let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
        for (f, p) in polygons.iter().enumerate() {
            for &v in p {
                around.entry(v).or_default().push(f);
            }
        }
        // The walk round each vertex: its points, each on an edge (by its other end).
        let mut walks: Vec<(u32, Vec<u32>)> = Vec::new();
        let mut point_on: HashMap<(u32, u32), u32> = HashMap::new();
        let mut moves: Vec<(u32, [f32; 3])> = Vec::new();
        let open_edge = |a: u32, b: u32| edge_faces.get(&key(a, b)).is_some_and(|f| f.len() == 1);
        // On an open border, the point where two chosen border edges meet stays where the vertex was (BorderCorner).
        let mut corner_point: HashMap<u32, u32> = HashMap::new();
        for &v in &ends {
            // At a vertex on an open border, the walk runs from the polygon whose edge out of the vertex is on the border,
            // taking that edge's point first when it is not chosen, to the other border (BorderOne, BorderRun, BorderCorner).
            let fan_start = around[&v].iter().copied().find(|&g| {
                let p = &polygons[g];
                corner(g, v).is_some_and(|k| open_edge(v, p[(k + 1) % p.len()]))
            });
            let start = fan_start.unwrap_or(around[&v][0]);
            let (mut f, mut others) = (start, Vec::new());
            if fan_start.is_some() {
                let p = &polygons[start];
                let k = corner(start, v).ok_or("a polygon lost its corner")?;
                let next = p[(k + 1) % p.len()];
                if !ridges.contains(&key(next, v)) {
                    others.push(next);
                }
            }
            // Where the walk crosses a chosen edge.
            let mut crossed: Vec<usize> = Vec::new();
            for _ in 0..=polygons.len() {
                let p = &polygons[f];
                let k = corner(f, v).ok_or("a polygon lost its corner")?;
                let prev = p[(k + p.len() - 1) % p.len()];
                // Both its edges here chosen: a point inside it, `amount` from each.
                if ridges.contains(&key(prev, v)) && ridges.contains(&key(p[(k + 1) % p.len()], v)) {
                    others.push(inside_marker(f));
                }
                if !ridges.contains(&key(prev, v)) {
                    others.push(prev);
                } else {
                    crossed.push(others.len());
                }
                if fan_start.is_some() && open_edge(prev, v) {
                    break;
                }
                f = *edge_faces.get(&key(prev, v)).and_then(|fs| fs.iter().find(|&&g| g != f)).ok_or("a polygon round a chamfered vertex is missing")?;
                if f == start {
                    break;
                }
            }
            // Two chosen edges here: the points start after the second the walk crosses (chamfer-meet-2027's MeetLoop and
            // MeetRing, where the walk starts on one of them).
            if fan_start.is_none() && crossed.len() == 2 && !others.is_empty() {
                let at = crossed[1] % others.len();
                others.rotate_left(at);
            }
            let pv = positions[v as usize];
            let mut points = Vec::with_capacity(others.len());
            for (i, &o) in others.iter().enumerate() {
                let at = if let Some(f) = inside_face(o) {
                    // Square from both chosen edges of the polygon: along their bisector, as far as their angle asks.
                    let p = &polygons[f];
                    let k = corner(f, v).unwrap_or(0);
                    let (a, b) = (positions[p[(k + p.len() - 1) % p.len()] as usize], positions[p[(k + 1) % p.len()] as usize]);
                    let unit = |q: [f32; 3]| {
                        let d = [q[0] - pv[0], q[1] - pv[1], q[2] - pv[2]];
                        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-12);
                        d.map(|c| c / l)
                    };
                    let (u, w) = (unit(a), unit(b));
                    let cross = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                    let sine = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt().max(1e-3);
                    // Against the bisector at a reflex corner, so the point is inside the polygon there too (the Chamfer
                    // modifier's inner corners went out and folded: 2026-12-11).
                    let n = newell(&positions, p);
                    let turn = -(cross[0] * n[0] + cross[1] * n[1] + cross[2] * n[2]);
                    let inward = if turn < 0.0 { -1.0 } else { 1.0 };
                    [0, 1, 2].map(|c| pv[c] + inward * (u[c] + w[c]) * amount / sine)
                } else {
                    let po = positions[o as usize];
                    let length = (0..3).map(|c| (po[c] - pv[c]).powi(2)).sum::<f32>().sqrt();
                    let t = if length > 0.0 { (amount / length).min(1.0) } else { 0.0 };
                    [0, 1, 2].map(|c| pv[c] + (po[c] - pv[c]) * t)
                };
                let n = if i == 0 {
                    moves.push((v, at));
                    v
                } else {
                    self.mesh.positions.push(at);
                    self.mesh.positions.len() as u32 - 1
                };
                point_on.insert((v, o), n);
                points.push(n);
            }
            // Both border edges here chosen: a point where the vertex was, after the others.
            let border_both = fan_start.is_some()
                && around[&v].iter().all(|&g| {
                    let p = &polygons[g];
                    let k = corner(g, v).unwrap_or(0);
                    [p[(k + p.len() - 1) % p.len()], p[(k + 1) % p.len()]].iter().all(|&o| !open_edge(o, v) || ridges.contains(&key(o, v)))
                });
            if border_both {
                let n = if points.is_empty() {
                    v
                } else {
                    self.mesh.positions.push(pv);
                    self.mesh.positions.len() as u32 - 1
                };
                corner_point.insert(v, n);
                points.push(n);
            }
            walks.push((v, points));
        }
        for (v, at) in moves {
            self.mesh.positions[v as usize] = at;
        }
        let ends: HashSet<u32> = ends.into_iter().collect();
        // A corner's points: on its edge in, then on its edge out.
        let corner_points = |f: usize, k: usize| -> Vec<(u32, u32)> {
            let p = &polygons[f];
            let (prev, v, next) = (p[(k + p.len() - 1) % p.len()], p[k], p[(k + 1) % p.len()]);
            if ridges.contains(&key(prev, v)) && ridges.contains(&key(next, v)) {
                return vec![(inside_marker(f), point_on[&(v, inside_marker(f))])];
            }
            [prev, next].into_iter().filter(|&o| !ridges.contains(&key(o, v))).map(|o| (o, point_on[&(v, o)])).collect()
        };
        // The two sides of each chamfered edge: (a → b polygon, b → a polygon), and the points.
        struct Side {
            ends: [u32; 2],
            left: usize,
            right: usize,
            /// a's and b's points on the left side, then on the right.
            left_points: [u32; 2],
            right_points: [u32; 2],
        }
        let mut sides: Vec<(usize, Side)> = Vec::new();
        // Each end vertex's side, by number.
        let mut end_side: HashMap<u32, usize> = HashMap::new();
        for &e in &picked {
            let [a, b] = self.edges[e];
            let beside = &edge_faces[&key(a, b)];
            let runs = |f: usize| corner(f, a).is_some_and(|k| polygons[f][(k + 1) % polygons[f].len()] == b);
            // On the border, the one polygon is both: what the right side's would give comes from along the border.
            let (left, right) = match beside[..] {
                [only] => (only, only),
                _ if runs(beside[0]) => (beside[0], beside[1]),
                _ => (beside[1], beside[0]),
            };
            let along_border = |v: u32, w: u32| -> u32 {
                let c = around[&v].iter().find_map(|&g| {
                    let p = &polygons[g];
                    let k = corner(g, v)?;
                    [p[(k + p.len() - 1) % p.len()], p[(k + 1) % p.len()]].into_iter().find(|&o| o != w && open_edge(o, v))
                });
                match c {
                    Some(c) if !ridges.contains(&key(c, v)) => point_on[&(v, c)],
                    _ => corner_point.get(&v).copied().unwrap_or(v),
                }
            };
            let other = |f: usize, v: u32, w: u32| {
                let p = &polygons[f];
                let k = corner(f, v).unwrap_or(0);
                let (prev, next) = (p[(k + p.len() - 1) % p.len()], p[(k + 1) % p.len()]);
                let that = if prev == w { next } else { prev };
                if ridges.contains(&key(that, v)) { point_on[&(v, inside_marker(f))] } else { point_on[&(v, that)] }
            };
            end_side.insert(a, sides.len());
            end_side.insert(b, sides.len());
            sides.push((
                e,
                Side {
                    ends: [a, b],
                    left,
                    right,
                    left_points: [other(left, a, b), other(left, b, a)],
                    right_points: if left == right { [along_border(a, b), along_border(b, a)] } else { [other(right, a, b), other(right, b, a)] },
                },
            ));
        }
        let old_maps: Vec<Vec<Vec<u32>>> = self.mesh.maps().map(|m| m.faces.clone()).collect();
        let moved_to = self.mesh.positions.clone();
        // Map vertices: per channel, (vertex, its map vertex there, point) → the point's map vertex.
        let channels = self.mesh.maps().count();
        let mut map_of: Vec<HashMap<(u32, u32, u32), u32>> = vec![HashMap::new(); channels];
        let order: HashMap<u32, usize> = walks.iter().flat_map(|(_, pts)| pts.iter().enumerate().map(|(i, &p)| (p, i))).collect();
        for (map, made) in self.mesh.maps_mut().zip(map_of.iter_mut()) {
            if map.faces.len() != polygons.len() {
                continue;
            }
            let coords = map.coords.clone();
            // Every (vertex, map vertex, point) a corner needs, with where it lies on the map.
            let mut wanted: Vec<((u32, u32, u32), [f32; 2])> = Vec::new();
            for (f, p) in polygons.iter().enumerate() {
                for (k, &v) in p.iter().enumerate() {
                    if !ends.contains(&v) {
                        continue;
                    }
                    let m = map.faces[f][k];
                    for (o, point) in corner_points(f, k) {
                        if inside_face(o).is_some() {
                            let n = p.len();
                            let (ka, kb) = ((k + n - 1) % n, (k + 1) % n);
                            let (cv, ca, cb) = (coords[m as usize], coords[map.faces[f][ka] as usize], coords[map.faces[f][kb] as usize]);
                            let (pv, pa, pb) = (positions[v as usize], positions[p[ka] as usize], positions[p[kb] as usize]);
                            let length = |q: [f32; 3]| (0..3).map(|c| (q[c] - pv[c]).powi(2)).sum::<f32>().sqrt().max(1e-12);
                            let (ta, tb) = (amount / length(pa), amount / length(pb));
                            wanted.push((
                                (v, m, point),
                                [cv[0] + (ca[0] - cv[0]) * ta + (cb[0] - cv[0]) * tb, cv[1] + (ca[1] - cv[1]) * ta + (cb[1] - cv[1]) * tb],
                            ));
                            continue;
                        }
                        let ko = corner(f, o).unwrap_or(k);
                        let (cv, co) = (coords[m as usize], coords[map.faces[f][ko] as usize]);
                        let (pv, po, pp) = (positions[v as usize], positions[o as usize], moved_to[point as usize]);
                        let full = (0..3).map(|c| (po[c] - pv[c]).powi(2)).sum::<f32>().sqrt();
                        let part = (0..3).map(|c| (pp[c] - pv[c]).powi(2)).sum::<f32>().sqrt();
                        let t = if full > 0.0 { part / full } else { 0.0 };
                        wanted.push(((v, m, point), [cv[0] + (co[0] - cv[0]) * t, cv[1] + (co[1] - cv[1]) * t]));
                    }
                }
            }
            // A point where the vertex was, on the border, is at its map vertex too (BorderCorner).
            for (&v, &pt) in &corner_point {
                for &g in &around[&v] {
                    if let Some(k) = corner(g, v) {
                        let m = map.faces[g][k];
                        wanted.push(((v, m, pt), coords[m as usize]));
                    }
                }
            }
            // The point met first round the vertex takes the map vertex; the others, in point
            // order, get new ones.
            let mut first: HashMap<(u32, u32), u32> = HashMap::new();
            for &((v, m, point), _) in &wanted {
                let best = first.entry((v, m)).or_insert(point);
                if order[&point] < order[best] {
                    *best = point;
                }
            }
            wanted.sort_by_key(|&((_, _, point), _)| point);
            for ((v, m, point), at) in wanted {
                if made.contains_key(&(v, m, point)) {
                    continue;
                }
                let n = if first[&(v, m)] == point {
                    map.coords[m as usize] = at;
                    m
                } else {
                    map.coords.push(at);
                    map.coords.len() as u32 - 1
                };
                made.insert((v, m, point), n);
            }
        }
        // The polygons at the vertices, rewritten.
        for f in 0..polygons.len() {
            if !polygons[f].iter().any(|v| ends.contains(v)) {
                continue;
            }
            let mut corners: Vec<u32> = Vec::new();
            let mut source: Vec<(usize, Option<u32>)> = Vec::new();
            for (k, &v) in polygons[f].iter().enumerate() {
                if ends.contains(&v) {
                    for (_, point) in corner_points(f, k) {
                        corners.push(point);
                        source.push((k, Some(point)));
                    }
                } else {
                    corners.push(v);
                    source.push((k, None));
                }
            }
            for (map, made) in self.mesh.maps_mut().zip(&map_of) {
                if map.faces.len() != polygons.len() {
                    continue;
                }
                let old = map.faces[f].clone();
                map.faces[f] = source.iter().map(|&(k, point)| point.map_or(old[k], |pt| made[&(polygons[f][k], old[k], pt)])).collect();
            }
            self.mesh.polygons[f] = corners;
            if let Some(d) = self.mesh.diagonals.get_mut(f) {
                d.clear();
            }
        }
        // Edges: ends move to their points; a chamfered edge becomes its a → b side.
        for e in 0..self.edges.len() {
            let [a, b] = self.edges[e];
            if ridges.contains(&key(a, b)) {
                if let Some((_, s)) = sides.iter().find(|(x, _)| *x == e) {
                    self.edges[e] = s.left_points;
                }
                continue;
            }
            let moved = |v: u32, o: u32| if ends.contains(&v) { point_on[&(v, o)] } else { v };
            self.edges[e] = [moved(a, b), moved(b, a)];
        }
        // The new polygons, end polygons first, then strips: their corners, the polygon whose
        // material they take, the b → a polygon whose map they unfold, and each corner's vertex.
        let mut fresh: Vec<(Vec<u32>, usize, usize, Vec<u32>)> = Vec::new();
        let mut index = self.edge_index();
        let first_new = self.edges.len();
        // How many new polygons each appended edge borders (by its number less `first_new`).
        let mut uses: Vec<usize> = Vec::new();
        let add_edges = |edges: &mut Vec<[u32; 2]>, index: &mut HashMap<(u32, u32), usize>, uses: &mut Vec<usize>, corners: &[u32]| {
            for k in 0..corners.len() {
                let (x, y) = (corners[k], corners[(k + 1) % corners.len()]);
                match index.get(&key(x, y)) {
                    Some(&e) if e >= first_new => uses[e - first_new] += 1,
                    Some(_) => {}
                    None => {
                        index.insert(key(x, y), edges.len());
                        edges.push([x, y]);
                        uses.push(1);
                    }
                }
            }
        };
        for (v, points) in &walks {
            let s = &sides[end_side[v]].1;
            if points.len() >= 3 {
                add_edges(&mut self.edges, &mut index, &mut uses, points);
                fresh.push((points.clone(), s.right, s.right, vec![*v; points.len()]));
            } else if let [x, y] = points[..] {
                add_edges(&mut self.edges, &mut index, &mut uses, &[x, y]);
                // Only an edge: no polygon borders it yet.
                *uses.last_mut().unwrap() = 0;
            }
        }
        let mut far_sides = Vec::new();
        for (_, s) in &sides {
            let strip = vec![s.left_points[0], s.right_points[0], s.right_points[1], s.left_points[1]];
            add_edges(&mut self.edges, &mut index, &mut uses, &strip);
            far_sides.push(index[&key(s.right_points[0], s.right_points[1])]);
            let [a, b] = s.ends;
            fresh.push((strip, s.left, s.right, vec![a, a, b, b]));
        }
        let mut selection: Vec<u32> = sides.iter().map(|(e, _)| *e as u32).collect();
        if open {
            // The new edges along the old polygons stay, running as those do.
            let kept: Vec<[u32; 2]> = self.edges[first_new..].iter().zip(&uses).filter(|(_, n)| **n == 1).map(|(&[x, y], _)| [y, x]).collect();
            let renumber: HashMap<(u32, u32), usize> = kept.iter().enumerate().map(|(i, &[x, y])| (key(x, y), first_new + i)).collect();
            for e in far_sides {
                let [x, y] = self.edges[e];
                selection.extend(renumber.get(&key(x, y)).map(|&n| n as u32));
            }
            self.edges.truncate(first_new);
            self.edges.extend(kept);
        } else {
            selection.extend(far_sides.into_iter().map(|e| e as u32));
            for (corners, material, mapped, vertices) in fresh {
                let count = self.mesh.polygons.len();
                for c in 0..channels {
                    let Some(old) = old_maps[c].get(mapped) else { continue };
                    // A corner keeps the map vertex its point has round its vertex on the b → a polygon.
                    let known: Vec<Option<u32>> = corners
                        .iter()
                        .zip(&vertices)
                        .map(|(&pt, &v)| corner(mapped, v).and_then(|k| old.get(k)).and_then(|&m| map_of[c].get(&(v, m, pt)).copied()))
                        .collect();
                    let face = self.unfold(c, &corners, &known, mapped);
                    if let Some(map) = self.mesh.maps_mut().nth(c).filter(|m| m.faces.len() == count) {
                        map.faces.push(face);
                    }
                }
                let mesh = &mut self.mesh;
                let id = mesh.material(material);
                if !mesh.materials.is_empty() {
                    mesh.materials.push(id);
                }
                if !mesh.diagonals.is_empty() {
                    mesh.diagonals.push(Vec::new());
                }
                mesh.polygons.push(corners);
            }
        }
        self.resmooth(30f32.to_radians());
        Ok(Selection { level: Level::Edge, items: selection })
    }

    /// Map vertices for a new polygon in map channel `channel`: corners with a `known` map vertex
    /// keep it; the others get new ones, placed by unfolding the polygon flat onto the map through
    /// its first two known corners, at their scale, facing as polygon `like` faces there.
    fn unfold(&mut self, channel: usize, corners: &[u32], known: &[Option<u32>], like: usize) -> Vec<u32> {
        let at: Vec<[f32; 3]> = corners.iter().map(|&v| self.mesh.positions[v as usize]).collect();
        let n = unit(newell(&self.mesh.positions, corners));
        let Some(map) = self.mesh.maps_mut().nth(channel) else { return Vec::new() };
        let like = map.faces.get(like).cloned().unwrap_or_default();
        let area: f32 = (0..like.len())
            .map(|k| {
                let (p, q) = (map.coords[like[k] as usize], map.coords[like[(k + 1) % like.len()] as usize]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum();
        let sign = if area < 0.0 { -1.0 } else { 1.0 };
        let sub = |p: [f32; 3], q: [f32; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        let dot = |p: [f32; 3], q: [f32; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
        let with: Vec<usize> = (0..corners.len()).filter(|&k| known[k].is_some()).collect();
        let pair = with.iter().flat_map(|&i| with.iter().map(move |&j| (i, j))).find(|&(i, j)| i < j && dot(sub(at[j], at[i]), sub(at[j], at[i])) > 0.0);
        let mut out = Vec::with_capacity(corners.len());
        for k in 0..corners.len() {
            if let Some(m) = known[k] {
                out.push(m);
                continue;
            }
            let q = match pair {
                Some((i, j)) => {
                    let (q1, q2) = (map.coords[known[i].unwrap_or(0) as usize], map.coords[known[j].unwrap_or(0) as usize]);
                    let e = unit(sub(at[j], at[i]));
                    let f = [n[1] * e[2] - n[2] * e[1], n[2] * e[0] - n[0] * e[2], n[0] * e[1] - n[1] * e[0]];
                    let length = dot(sub(at[j], at[i]), sub(at[j], at[i])).sqrt();
                    let du = [q2[0] - q1[0], q2[1] - q1[1]];
                    let scale = (du[0] * du[0] + du[1] * du[1]).sqrt() / length;
                    let eu = if scale > 0.0 { [du[0] / (scale * length), du[1] / (scale * length)] } else { [1.0, 0.0] };
                    let fu = [-eu[1] * sign, eu[0] * sign];
                    let d = sub(at[k], at[i]);
                    let (a, b) = (dot(d, e) * scale, dot(d, f) * scale);
                    [q1[0] + a * eu[0] + b * fu[0], q1[1] + a * eu[1] + b * fu[1]]
                }
                None => with.first().map_or([0.0, 0.0], |&i| map.coords[known[i].unwrap_or(0) as usize]),
            };
            map.coords.push(q);
            out.push(map.coords.len() as u32 - 1);
        }
        out
    }

    /// Smoothing groups worked out again over the whole mesh: polygons joined across edges where
    /// their normals are less than `threshold` (radians) apart share a group, and each such region,
    /// in polygon order, takes the lowest group no region already beside it has.
    pub(crate) fn resmooth(&mut self, threshold: f32) {
        self.regroup(None, threshold);
    }

    fn regroup(&mut self, chosen: Option<&[bool]>, threshold: f32) {
        let count = self.mesh.polygons.len();
        let normals: Vec<[f32; 3]> = self.mesh.polygons.iter().map(|p| unit(newell(&self.mesh.positions, p))).collect();
        let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); count];
        for faces in self.edge_faces().values() {
            for &f in faces {
                neighbours[f].extend(faces.iter().copied().filter(|&g| g != f));
            }
        }
        let limit = threshold.cos();
        let close = |f: usize, g: usize| normals[f].iter().zip(&normals[g]).map(|(a, b)| a * b).sum::<f32>() >= limit;
        let (mut groups, mut done) = (vec![0u32; count], vec![false; count]);
        if let Some(chosen) = chosen {
            groups.clone_from(&self.mesh.smoothing);
            groups.resize(count, 0);
            for f in 0..count {
                done[f] = !chosen.get(f).copied().unwrap_or(false);
                if !done[f] {
                    groups[f] = 0;
                }
            }
        }
        for f in 0..count {
            if done[f] {
                continue;
            }
            done[f] = true;
            let mut region = vec![f];
            let mut i = 0;
            while let Some(&h) = region.get(i) {
                i += 1;
                for &g in &neighbours[h] {
                    if !done[g] && close(h, g) {
                        done[g] = true;
                        region.push(g);
                    }
                }
            }
            let inside: HashSet<usize> = region.iter().copied().collect();
            let used = region.iter().flat_map(|&h| &neighbours[h]).filter(|g| !inside.contains(g)).fold(0, |acc, &g| acc | groups[g]);
            let bit = (0..32).map(|b| 1u32 << b).find(|b| used & b == 0).unwrap_or(1);
            for &h in &region {
                groups[h] = bit;
            }
        }
        self.mesh.smoothing = groups;
    }
    /// Merges each group of vertices into its first one, placed at its point. A polygon's corner
    /// the same as the one before it goes (with its map corner), a polygon left with fewer than
    /// three corners goes, and so does an edge left with one vertex or doubled (the first of two
    /// is kept). The vertices merged away go and the rest are renumbered down. In each map
    /// channel, the map vertices at the two ends of a side that closes up merge too, into the kept
    /// vertex's, at the mean of theirs, or at the `anchor` vertex's (a Target Weld's target).
    /// With `rewalk` the edges are numbered again by walking the polygons, as Weld does; Collapse
    /// and Target Weld keep theirs (poly-ops: weld-vertex-sheet, collapse-*, target-weld-sheet).
    fn merge_vertices(&mut self, groups: &[(Vec<u32>, [f32; 3])], anchor: Option<u32>, rewalk: bool) {
        let mut into: Vec<u32> = (0..self.mesh.positions.len() as u32).collect();
        for (members, at) in groups {
            let Some(&keep) = members.first() else { continue };
            for &m in members {
                into[m as usize] = keep;
            }
            self.mesh.positions[keep as usize] = *at;
        }
        let polygons = self.mesh.polygons.clone();
        for map in self.mesh.maps_mut() {
            if map.faces.len() != polygons.len() {
                continue;
            }
            fn root(parent: &[u32], mut m: u32) -> u32 {
                while parent[m as usize] != m {
                    m = parent[m as usize];
                }
                m
            }
            let mut parent: Vec<u32> = (0..map.coords.len() as u32).collect();
            // The vertex each map vertex belongs to.
            let mut owner: HashMap<u32, u32> = HashMap::new();
            for (p, face) in polygons.iter().zip(&map.faces) {
                for (&v, &m) in p.iter().zip(face) {
                    owner.entry(m).or_insert(v);
                }
            }
            for (p, face) in polygons.iter().zip(&map.faces) {
                for k in 0..p.len().min(face.len()) {
                    let n = (k + 1) % p.len();
                    if p[k] == p[n] || into[p[k] as usize] != into[p[n] as usize] {
                        continue;
                    }
                    let (x, y) = (root(&parent, face[k]), root(&parent, face[n]));
                    if x == y {
                        continue;
                    }
                    // The kept vertex's map vertex stays.
                    if owner.get(&y).is_some_and(|&v| into[v as usize] == v) {
                        parent[x as usize] = y;
                    } else {
                        parent[y as usize] = x;
                    }
                }
            }
            let mut sets: HashMap<u32, Vec<u32>> = HashMap::new();
            for m in 0..map.coords.len() as u32 {
                let r = root(&parent, m);
                if r != m {
                    sets.entry(r).or_insert_with(|| vec![r]).push(m);
                }
            }
            for (&r, set) in &sets {
                let at = anchor.and_then(|a| set.iter().find(|m| owner.get(m) == Some(&a))).map(|&m| map.coords[m as usize]);
                let n = set.len() as f32;
                let mean = set.iter().fold([0.0, 0.0], |s, &m| [s[0] + map.coords[m as usize][0] / n, s[1] + map.coords[m as usize][1] / n]);
                map.coords[r as usize] = at.unwrap_or(mean);
            }
            for m in map.faces.iter_mut().flatten() {
                *m = root(&parent, *m);
            }
        }
        let mut dead = vec![false; self.mesh.polygons.len()];
        for (f, dies) in dead.iter_mut().enumerate() {
            let p: Vec<u32> = self.mesh.polygons[f].iter().map(|&v| into[v as usize]).collect();
            let mut kept: Vec<usize> = (0..p.len()).collect();
            while let Some(i) = (0..kept.len()).find(|&i| kept.len() > 1 && p[kept[i]] == p[kept[(i + kept.len() - 1) % kept.len()]]) {
                kept.remove(i);
            }
            if kept.len() != p.len() {
                for map in self.mesh.maps_mut() {
                    if let Some(face) = map.faces.get_mut(f) {
                        *face = kept.iter().map(|&k| face.get(k).copied().unwrap_or(0)).collect();
                    }
                }
                if let Some(d) = self.mesh.diagonals.get_mut(f) {
                    d.clear();
                }
            }
            self.mesh.polygons[f] = kept.iter().map(|&k| p[k]).collect();
            *dies = kept.len() < 3;
        }
        delete_polygons(&mut self.mesh, &dead, false);
        drop_unused_map_vertices(&mut self.mesh);
        for e in &mut self.edges {
            *e = e.map(|v| into[v as usize]);
        }
        let renumber = drop_unused(&mut self.mesh);
        if rewalk {
            self.edges = walk_edges(&self.mesh.polygons);
        } else {
            self.keep_used_edges(Some(&renumber));
        }
    }

    /// The vertices' groups joined by the chosen edges (or polygons' sides), each with the mean of
    /// its vertices' positions, in the order met (the first edge's first vertex, the first
    /// polygon's first corner, comes first and is kept): what Collapse merges.
    fn joined(&self, pairs: impl Iterator<Item = (u32, u32)>, alone: impl Iterator<Item = u32>) -> Vec<(Vec<u32>, [f32; 3])> {
        let mut parent: Vec<u32> = (0..self.mesh.positions.len() as u32).collect();
        fn root(parent: &mut [u32], mut v: u32) -> u32 {
            while parent[v as usize] != v {
                parent[v as usize] = parent[parent[v as usize] as usize];
                v = parent[v as usize];
            }
            v
        }
        let mut members: Vec<u32> = alone.collect();
        for (a, b) in pairs {
            let (x, y) = (root(&mut parent, a), root(&mut parent, b));
            parent[x.max(y) as usize] = x.min(y);
            members.extend([a, b]);
        }
        // In the order met: the first is kept.
        let mut seen: HashSet<u32> = HashSet::new();
        members.retain(|&v| seen.insert(v));
        let mut groups: HashMap<u32, Vec<u32>> = HashMap::new();
        for v in members {
            groups.entry(root(&mut parent, v)).or_default().push(v);
        }
        let mut out: Vec<(Vec<u32>, [f32; 3])> = groups
            .into_values()
            .map(|g| {
                let n = g.len() as f32;
                let sum = g.iter().fold([0.0; 3], |s, &v| {
                    let p = self.mesh.positions[v as usize];
                    [s[0] + p[0], s[1] + p[1], s[2] + p[2]]
                });
                (g, sum.map(|c| c / n))
            })
            .collect();
        out.sort_by_key(|(g, _)| g.iter().min().copied());
        out
    }

    /// Collapse: each group of chosen vertices joined by edges (at edge level, the chosen edges;
    /// at polygon level, the chosen polygons) becomes one vertex at their mean.
    pub fn collapse(&mut self, level: Level, chosen: &[bool]) -> Selection {
        let on = |i: usize| chosen.get(i).copied().unwrap_or(false);
        let groups = match level {
            Level::Vertex => {
                let picked: Vec<u32> = (0..self.mesh.positions.len() as u32).filter(|&v| on(v as usize)).collect();
                let set: HashSet<u32> = picked.iter().copied().collect();
                let pairs: Vec<(u32, u32)> = self.edges.iter().filter(|[a, b]| set.contains(a) && set.contains(b)).map(|&[a, b]| (a, b)).collect();
                self.joined(pairs.into_iter(), picked.into_iter())
            }
            Level::Edge => {
                let pairs: Vec<(u32, u32)> = self.edges.iter().enumerate().filter(|(e, _)| on(*e)).map(|(_, &[a, b])| (a, b)).collect();
                self.joined(pairs.into_iter(), std::iter::empty())
            }
            Level::Face => {
                let pairs: Vec<(u32, u32)> = self
                    .mesh
                    .polygons
                    .iter()
                    .enumerate()
                    .filter(|(f, _)| on(*f))
                    .flat_map(|(_, p)| (0..p.len()).map(move |k| (p[k], p[(k + 1) % p.len()])))
                    .collect();
                self.joined(pairs.into_iter(), std::iter::empty())
            }
        };
        let kept: Vec<u32> = groups.iter().map(|(g, _)| g[0]).collect();
        self.merge_vertices(&groups, None, false);
        // The merged vertices, renumbered as the ones below them were.
        let selection = if level == Level::Vertex {
            kept.iter().map(|&v| v - groups.iter().flat_map(|(g, _)| &g[1..]).filter(|&&m| m < v).count() as u32).collect()
        } else {
            Vec::new()
        };
        Selection { level, items: selection }
    }

    /// Weld at vertex level: chosen vertices within `threshold` of each other (joined through
    /// others within it) become one at their mean, and the edges are numbered again.
    pub fn weld_vertices(&mut self, chosen: &[bool], threshold: f32) -> Selection {
        let picked: Vec<u32> = (0..self.mesh.positions.len() as u32).filter(|&v| chosen.get(v as usize).copied().unwrap_or(false)).collect();
        let near = |a: u32, b: u32| {
            let (p, q) = (self.mesh.positions[a as usize], self.mesh.positions[b as usize]);
            (0..3).map(|c| (p[c] - q[c]).powi(2)).sum::<f32>().sqrt() <= threshold
        };
        let pairs: Vec<(u32, u32)> =
            picked.iter().enumerate().flat_map(|(i, &a)| picked[i + 1..].iter().filter(move |&&b| near(a, b)).map(move |&b| (a, b))).collect();
        let groups: Vec<(Vec<u32>, [f32; 3])> = self.joined(pairs.into_iter(), std::iter::empty());
        let kept: Vec<u32> = groups.iter().map(|(g, _)| g[0]).collect();
        self.merge_vertices(&groups, None, true);
        let gone: Vec<u32> = groups.iter().flat_map(|(g, _)| g[1..].to_vec()).collect();
        Selection { level: Level::Vertex, items: kept.iter().map(|&v| v - gone.iter().filter(|&&m| m < v).count() as u32).collect() }
    }

    /// Target Weld: vertex `a` onto `b`, the two becoming one at `b`'s place under the lower
    /// number. Nothing is left selected.
    pub fn target_weld(&mut self, a: u32, b: u32) -> Result<Selection, String> {
        let count = self.mesh.positions.len() as u32;
        if a >= count || b >= count || a == b {
            return Err(format!("targetWeld: no vertices {a} and {b} to weld"));
        }
        // Max welds a vertex only onto a neighbour: one joined to it by an edge.
        if !self.edges.iter().any(|&[x, y]| key(x, y) == key(a, b)) {
            return Err(format!("targetWeld: vertices {a} and {b} are not joined by an edge"));
        }
        let at = self.mesh.positions[b as usize];
        self.merge_vertices(&[(vec![a.min(b), a.max(b)], at)], Some(b), false);
        Ok(Selection { level: Level::Vertex, items: Vec::new() })
    }

    /// Remove at vertex level: each chosen vertex goes, in vertex order, and the polygons round it
    /// become one, the lowest-numbered, with its material and all their smoothing groups (poly-ops:
    /// remove-vertex-sheet, -cube). Its corners start at the corner before the vertex there, then
    /// come round: from each polygon across the edge into the vertex, its corners after that edge
    /// up to the vertex. Each corner keeps its own map vertex. The edges at the vertex go.
    pub fn remove_vertices(&mut self, chosen: &[bool]) -> Result<Selection, String> {
        let picked: Vec<u32> = (0..self.mesh.positions.len() as u32).filter(|&v| chosen.get(v as usize).copied().unwrap_or(false)).collect();
        for v in picked {
            let around: Vec<usize> = (0..self.mesh.polygons.len()).filter(|&f| self.mesh.polygons[f].contains(&v)).collect();
            let Some(&start) = around.first() else { continue };
            if around.len() < 3 {
                return Err("removing a vertex with fewer than three polygons round it is not done yet".into());
            }
            let edge_faces = self.edge_faces();
            let corner = |mesh: &Mesh, f: usize, x: u32| mesh.polygons[f].iter().position(|&y| y == x);
            // Corners as (polygon, corner).
            let mut corners: Vec<(usize, usize)> = Vec::new();
            let p = &self.mesh.polygons[start];
            let k = corner(&self.mesh, start, v).unwrap_or(0);
            let first = (k + p.len() - 1) % p.len();
            corners.push((start, first));
            let (mut f, mut last) = (start, p[first]);
            for _ in 0..=around.len() {
                let next = edge_faces
                    .get(&key(last, v))
                    .and_then(|fs| fs.iter().copied().find(|&g| g != f))
                    .ok_or("removing a vertex on an open border is not done yet")?;
                if next == start {
                    // Back round: the start polygon's corners after the last, up to the first.
                    let p = &self.mesh.polygons[start];
                    let mut c = (corner(&self.mesh, start, last).unwrap_or(k) + 1) % p.len();
                    while c != first {
                        corners.push((start, c));
                        c = (c + 1) % p.len();
                    }
                    break;
                }
                let q = &self.mesh.polygons[next];
                let (Some(kl), Some(kv)) = (corner(&self.mesh, next, last), corner(&self.mesh, next, v)) else { break };
                let mut c = (kl + 1) % q.len();
                while c != kv {
                    corners.push((next, c));
                    c = (c + 1) % q.len();
                }
                last = q[(kv + q.len() - 1) % q.len()];
                f = next;
            }
            let mesh = &mut self.mesh;
            let polygon: Vec<u32> = corners.iter().map(|&(f, c)| mesh.polygons[f][c]).collect();
            let count = mesh.polygons.len();
            for map in mesh.maps_mut() {
                if map.faces.len() == count {
                    let face: Vec<u32> = corners.iter().map(|&(f, c)| map.faces[f].get(c).copied().unwrap_or(0)).collect();
                    map.faces[start] = face;
                }
            }
            mesh.polygons[start] = polygon;
            if let Some(d) = mesh.diagonals.get_mut(start) {
                d.clear();
            }
            let all = around.iter().fold(0, |acc, &f| acc | mesh.smoothing.get(f).copied().unwrap_or(0));
            if let Some(s) = mesh.smoothing.get_mut(start) {
                *s = all;
            }
            let dead: Vec<bool> = (0..mesh.polygons.len()).map(|g| g != start && around.contains(&g)).collect();
            delete_polygons(mesh, &dead, false);
        }
        drop_unused_map_vertices(&mut self.mesh);
        let renumber = drop_unused(&mut self.mesh);
        self.keep_used_edges(Some(&renumber));
        Ok(Selection { level: Level::Vertex, items: Vec::new() })
    }

    /// Insert Vertex on edge `e`, `t` of the way from its first vertex to its second: the new
    /// vertex is appended and goes into the polygons beside the edge (with a map vertex per pair of
    /// map vertices there), the edge keeps its first piece and the second is appended (poly-ops:
    /// insert-vertex-edge). The new vertex is left selected.
    pub fn insert_vertex_in_edge(&mut self, e: usize, t: f32) -> Result<Selection, String> {
        let &[a, b] = self.edges.get(e).ok_or_else(|| format!("insertVertex: no edge {e}"))?;
        let (pa, pb) = (self.mesh.positions[a as usize], self.mesh.positions[b as usize]);
        self.mesh.positions.push([0, 1, 2].map(|c| pa[c] + (pb[c] - pa[c]) * t));
        let n = self.mesh.positions.len() as u32 - 1;
        let count = self.mesh.polygons.len();
        let mut made: Vec<HashMap<(u32, u32), u32>> = vec![HashMap::new(); self.mesh.maps().count()];
        for f in 0..count {
            let p = self.mesh.polygons[f].clone();
            let Some(k) = (0..p.len()).find(|&k| key(p[k], p[(k + 1) % p.len()]) == key(a, b)) else { continue };
            let next = (k + 1) % p.len();
            for (map, made) in self.mesh.maps_mut().zip(made.iter_mut()) {
                if map.faces.len() != count {
                    continue;
                }
                let face = &map.faces[f];
                let (mk, mn) = (face[k], face[next]);
                // The map vertices at a and b, whichever way the polygon runs.
                let (ma, mb) = if p[k] == a { (mk, mn) } else { (mn, mk) };
                let m = *made.entry((ma, mb)).or_insert_with(|| {
                    let (ca, cb) = (map.coords[ma as usize], map.coords[mb as usize]);
                    map.coords.push([ca[0] + (cb[0] - ca[0]) * t, ca[1] + (cb[1] - ca[1]) * t]);
                    map.coords.len() as u32 - 1
                });
                map.faces[f].insert(k + 1, m);
            }
            self.mesh.polygons[f].insert(k + 1, n);
            if let Some(d) = self.mesh.diagonals.get_mut(f) {
                d.clear();
            }
        }
        self.edges[e] = [a, n];
        self.edges.push([n, b]);
        Ok(Selection { level: Level::Vertex, items: vec![n] })
    }

    /// Insert Vertex in polygon `f` at `weights` of its corners (summing to 1): the polygon goes
    /// and a triangle per side, `corner, next corner, new vertex`, is appended with its material
    /// and smoothing; the map vertex is the same blend, and the triangles' new edges are appended
    /// as they come (poly-ops: insert-vertex-face). The new vertex is left selected.
    pub fn insert_vertex_in_face(&mut self, f: usize, weights: &[f32]) -> Result<Selection, String> {
        let p = self.mesh.polygons.get(f).cloned().ok_or_else(|| format!("insertVertex: no polygon {f}"))?;
        let w = |k: usize| weights.get(k).copied().unwrap_or(0.0);
        let at = p.iter().enumerate().fold([0.0; 3], |s, (k, &v)| {
            let q = self.mesh.positions[v as usize];
            [s[0] + q[0] * w(k), s[1] + q[1] * w(k), s[2] + q[2] * w(k)]
        });
        self.mesh.positions.push(at);
        let n = self.mesh.positions.len() as u32 - 1;
        let count = self.mesh.polygons.len();
        let mut tri_maps: Vec<Option<Vec<Vec<u32>>>> = Vec::new();
        for map in self.mesh.maps_mut() {
            if map.faces.len() != count {
                tri_maps.push(None);
                continue;
            }
            let face = map.faces[f].clone();
            let blend =
                face.iter().enumerate().fold([0.0, 0.0], |s, (k, &m)| [s[0] + map.coords[m as usize][0] * w(k), s[1] + map.coords[m as usize][1] * w(k)]);
            map.coords.push(blend);
            let m = map.coords.len() as u32 - 1;
            tri_maps.push(Some((0..face.len()).map(|k| vec![face[k], face[(k + 1) % face.len()], m]).collect()));
        }
        let (material, smoothing) = (self.mesh.material(f), self.mesh.smoothing.get(f).copied());
        let mut dead = vec![false; count];
        dead[f] = true;
        delete_polygons(&mut self.mesh, &dead, false);
        let mut index = self.edge_index();
        for k in 0..p.len() {
            let tri = vec![p[k], p[(k + 1) % p.len()], n];
            for (map, faces) in self.mesh.maps_mut().zip(&tri_maps) {
                if let Some(faces) = faces {
                    map.faces.push(faces[k].clone());
                }
            }
            if !self.mesh.materials.is_empty() {
                self.mesh.materials.push(material);
            }
            if let Some(s) = smoothing {
                self.mesh.smoothing.push(s);
            }
            if !self.mesh.diagonals.is_empty() {
                self.mesh.diagonals.push(Vec::new());
            }
            for j in 0..3 {
                let (x, y) = (tri[j], tri[(j + 1) % 3]);
                if let std::collections::hash_map::Entry::Vacant(slot) = index.entry(key(x, y)) {
                    slot.insert(self.edges.len());
                    self.edges.push([x, y]);
                }
            }
            self.mesh.polygons.push(tri);
        }
        Ok(Selection { level: Level::Vertex, items: vec![n] })
    }

    /// Weights of polygon `f`'s corners that blend to `point` (taken onto the polygon's plane):
    /// barycentric in the triangle of a fan from its first corner that holds it best, zero for the
    /// other corners. What Insert Vertex in a polygon takes from a click.
    fn weights_at(&self, f: usize, point: &[f32]) -> Option<Vec<f32>> {
        let p = self.mesh.polygons.get(f)?;
        let &[x, y, z] = point else { return None };
        let at = |v: u32| self.mesh.positions[v as usize];
        let n = unit(newell(&self.mesh.positions, p));
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let q = [x, y, z];
        let mut best: Option<(f32, Vec<f32>)> = None;
        for k in 1..p.len().saturating_sub(1) {
            let (a, b, c) = (at(p[0]), at(p[k]), at(p[k + 1]));
            let area = dot(cross(sub(b, a), sub(c, a)), n);
            if area.abs() < 1e-12 {
                continue;
            }
            let wa = dot(cross(sub(b, q), sub(c, q)), n) / area;
            let wb = dot(cross(sub(c, q), sub(a, q)), n) / area;
            let wc = 1.0 - wa - wb;
            let worst = wa.min(wb).min(wc);
            if best.as_ref().is_none_or(|(w, _)| worst > *w) {
                let mut weights = vec![0.0; p.len()];
                weights[0] = wa;
                weights[k] = wb;
                weights[k + 1] = wc;
                best = Some((worst, weights));
            }
        }
        best.map(|(_, w)| w)
    }

    /// Make Planar: the vertices move along one direction onto the plane through their centroid.
    /// The direction is `axis` when given (Make Planar in X, Y or Z), else the sum of the vertices'
    /// normals, each the normalised sum of the unit normals of every polygon round it (poly-ops:
    /// make-planar-corner, -z).
    pub fn make_planar(&mut self, vertices: &[u32], axis: Option<[f32; 3]>) -> Selection {
        if vertices.is_empty() {
            return Selection { level: Level::Vertex, items: Vec::new() };
        }
        let positions = &self.mesh.positions;
        let normal = axis.unwrap_or_else(|| {
            let faces: Vec<[f32; 3]> = self.mesh.polygons.iter().map(|p| unit(newell(positions, p))).collect();
            let mut sum = [0.0f32; 3];
            for &v in vertices {
                let mut vn = [0.0f32; 3];
                for (p, n) in self.mesh.polygons.iter().zip(&faces) {
                    if p.contains(&v) {
                        vn = [vn[0] + n[0], vn[1] + n[1], vn[2] + n[2]];
                    }
                }
                let vn = unit(vn);
                sum = [sum[0] + vn[0], sum[1] + vn[1], sum[2] + vn[2]];
            }
            sum
        });
        let n = unit(normal);
        let count = vertices.len() as f32;
        let centre = vertices.iter().fold([0.0f32; 3], |s, &v| {
            let p = positions[v as usize];
            [s[0] + p[0] / count, s[1] + p[1] / count, s[2] + p[2] / count]
        });
        for &v in vertices {
            let p = &mut self.mesh.positions[v as usize];
            let d = (0..3).map(|c| (p[c] - centre[c]) * n[c]).sum::<f32>();
            *p = [p[0] - d * n[0], p[1] - d * n[1], p[2] - d * n[2]];
        }
        Selection { level: Level::Vertex, items: vertices.to_vec() }
    }

    /// Tessellate the chosen polygons (poly-ops: tessellate-face, -edge). By face, each polygon
    /// goes and a triangle per side, `corner, next corner, centre`, is appended, the centre at the
    /// corners' mean, its edges to the corners appended in corner order. By edge, each side first
    /// gets a vertex at its middle (in side order, polygon by polygon; shared, and put into the
    /// polygon beside it; the edge keeps the piece from its first vertex and the other is
    /// appended), then the polygon goes and a quad per side, `middle, next corner, next middle,
    /// centre`, is appended, with the new edges as they come. Tension is not applied yet. The new
    /// polygons are left selected.
    pub fn tessellate(&mut self, chosen: &[bool], by_face: bool) -> Selection {
        let picked: Vec<usize> = (0..self.mesh.polygons.len()).filter(|&f| chosen.get(f).copied().unwrap_or(false)).collect();
        // By edge: the middles first, side by side.
        let mut middle: HashMap<(u32, u32), u32> = HashMap::new();
        if !by_face {
            for &f in &picked {
                let p = self.mesh.polygons[f].clone();
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    if middle.contains_key(&key(a, b)) {
                        continue;
                    }
                    let Some(e) = self.edges.iter().position(|&[x, y]| key(x, y) == key(a, b)) else { continue };
                    // Divides the edge; the new vertex goes into every polygon beside it.
                    if let Ok(s) = self.insert_vertex_in_edge(e, 0.5) {
                        middle.insert(key(a, b), s.items[0]);
                    }
                }
            }
        }
        let count = self.mesh.polygons.len();
        // Per chosen polygon: its new polygons, and their map faces per channel.
        type Made = (usize, Vec<Vec<u32>>, Vec<Option<Vec<Vec<u32>>>>);
        let mut made: Vec<Made> = Vec::new();
        for &f in &picked {
            let p = self.mesh.polygons[f].clone();
            // The original corners (the middles just put in are not corners).
            let corners: Vec<usize> = (0..p.len()).filter(|&k| !middle.values().any(|&m| m == p[k])).collect();
            let n = corners.len() as f32;
            let centre = corners.iter().fold([0.0f32; 3], |s, &k| {
                let q = self.mesh.positions[p[k] as usize];
                [s[0] + q[0] / n, s[1] + q[1] / n, s[2] + q[2] / n]
            });
            self.mesh.positions.push(centre);
            let c = self.mesh.positions.len() as u32 - 1;
            let polygons: Vec<Vec<usize>> = if by_face {
                (0..p.len()).map(|k| vec![k, (k + 1) % p.len()]).collect()
            } else {
                // Corner positions in `p` of each middle, then the quads round the polygon.
                (0..corners.len())
                    .map(|i| {
                        let (k, next) = (corners[i], corners[(i + 1) % corners.len()]);
                        let m1 = (k + 1) % p.len();
                        let m2 = (next + 1) % p.len();
                        vec![m1, next, m2]
                    })
                    .collect()
            };
            let mut maps: Vec<Option<Vec<Vec<u32>>>> = Vec::new();
            for map in self.mesh.maps_mut() {
                if map.faces.len() != count {
                    maps.push(None);
                    continue;
                }
                let face = map.faces[f].clone();
                let mean = corners.iter().fold([0.0, 0.0], |s, &k| [s[0] + map.coords[face[k] as usize][0] / n, s[1] + map.coords[face[k] as usize][1] / n]);
                map.coords.push(mean);
                let mc = map.coords.len() as u32 - 1;
                maps.push(Some(polygons.iter().map(|ks| ks.iter().map(|&k| face[k]).chain([mc]).collect()).collect()));
            }
            made.push((f, polygons.iter().map(|ks| ks.iter().map(|&k| p[k]).chain([c]).collect()).collect(), maps));
            if by_face {
                // The centre's edges, corner by corner.
                for &v in &p {
                    self.edges.push([v, c]);
                }
            }
        }
        let attributes: Vec<(u16, Option<u32>)> = made.iter().map(|(f, _, _)| (self.mesh.material(*f), self.mesh.smoothing.get(*f).copied())).collect();
        let dead: Vec<bool> = (0..count).map(|f| picked.contains(&f)).collect();
        delete_polygons(&mut self.mesh, &dead, false);
        let first = self.mesh.polygons.len() as u32;
        let mut index = self.edge_index();
        for ((_, polygons, maps), (material, smoothing)) in made.into_iter().zip(attributes) {
            for (i, polygon) in polygons.into_iter().enumerate() {
                for (map, faces) in self.mesh.maps_mut().zip(&maps) {
                    if let Some(faces) = faces {
                        map.faces.push(faces[i].clone());
                    }
                }
                if !self.mesh.materials.is_empty() {
                    self.mesh.materials.push(material);
                }
                if let Some(s) = smoothing {
                    self.mesh.smoothing.push(s);
                }
                if !self.mesh.diagonals.is_empty() {
                    self.mesh.diagonals.push(Vec::new());
                }
                for j in 0..polygon.len() {
                    let (x, y) = (polygon[j], polygon[(j + 1) % polygon.len()]);
                    if let std::collections::hash_map::Entry::Vacant(slot) = index.entry(key(x, y)) {
                        slot.insert(self.edges.len());
                        self.edges.push([x, y]);
                    }
                }
                self.mesh.polygons.push(polygon);
            }
        }
        Selection { level: Level::Face, items: (first..self.mesh.polygons.len() as u32).collect() }
    }

    /// Slice by the plane through `point` facing `normal`: the chosen polygons (all when `None`)
    /// are cut where it crosses them (poly-ops: slice-sheet, slice-split-sheet).
    ///
    /// - every edge of theirs that crosses it is divided there, in edge order, as Insert Vertex
    ///   divides one;
    /// - then each polygon with two corners on the plane, not side by side, is cut between them
    ///   from the earlier corner, as Connect cuts one; the cuts' edges are appended;
    /// - with `split`, each vertex on the plane with polygons on both sides gets a copy, in vertex
    ///   order, for the polygons behind it (with copies of their map vertices), and each edge on
    ///   the plane with polygons on both sides a copy, in edge order, running as the polygon
    ///   behind runs.
    ///
    /// The polygons cut and their new parts are left selected.
    pub fn slice(&mut self, chosen: Option<&[bool]>, point: [f32; 3], normal: [f32; 3], split: bool) -> Selection {
        let n = unit(normal);
        let side = |p: [f32; 3]| (0..3).map(|c| (p[c] - point[c]) * n[c]).sum::<f32>();
        let scale = self.mesh.positions.iter().flatten().fold(1.0f32, |m, &c| m.max(c.abs()));
        let eps = scale * 1e-5;
        let count = self.mesh.polygons.len();
        let inside: Vec<bool> = (0..count).map(|f| chosen.is_none_or(|c| c.get(f).copied().unwrap_or(false))).collect();
        // The edges the chosen polygons have, crossing the plane.
        let mut theirs: HashSet<(u32, u32)> = HashSet::new();
        for (f, p) in self.mesh.polygons.iter().enumerate() {
            if inside[f] {
                theirs.extend((0..p.len()).map(|k| key(p[k], p[(k + 1) % p.len()])));
            }
        }
        let mut on: HashSet<u32> = (0..self.mesh.positions.len() as u32).filter(|&v| side(self.mesh.positions[v as usize]).abs() <= eps).collect();
        let crossing: Vec<(usize, f32)> = (0..self.edges.len())
            .filter_map(|e| {
                let [a, b] = self.edges[e];
                let (da, db) = (side(self.mesh.positions[a as usize]), side(self.mesh.positions[b as usize]));
                (theirs.contains(&key(a, b)) && da.abs() > eps && db.abs() > eps && (da < 0.0) != (db < 0.0)).then(|| (e, da / (da - db)))
            })
            .collect();
        for (e, t) in crossing {
            if let Ok(s) = self.insert_vertex_in_edge(e, t) {
                on.extend(s.items);
            }
        }
        let mut cut_polygons: Vec<u32> = Vec::new();
        let mut cuts: Vec<[u32; 2]> = Vec::new();
        for (f, _) in inside.iter().enumerate().filter(|(_, i)| **i) {
            cut_polygons.push(f as u32);
            let p = self.mesh.polygons[f].clone();
            let at: Vec<usize> = (0..p.len()).filter(|&k| on.contains(&p[k])).collect();
            let [i, j] = at[..] else { continue };
            if j - i == 1 || (i == 0 && j == p.len() - 1) {
                continue;
            }
            self.cut(f, p[i], p[j]);
            self.edges.push([p[i], p[j]]);
            cuts.push([p[i], p[j]]);
            cut_polygons.push(self.mesh.polygons.len() as u32 - 1);
        }
        if split {
            self.split_along(&on, &side, eps);
        }
        cut_polygons.sort_unstable();
        Selection { level: Level::Face, items: cut_polygons }
    }

    /// Slice's Split: vertices in `on` with polygons on both sides of the plane (`side`) get a
    /// copy for the polygons behind, and so do the edges between two of them.
    fn split_along(&mut self, on: &HashSet<u32>, side: &dyn Fn([f32; 3]) -> f32, eps: f32) {
        let positions = self.mesh.positions.clone();
        // A polygon's side: by the corner farthest from the plane.
        let behind: Vec<Option<bool>> = self
            .mesh
            .polygons
            .iter()
            .map(|p| {
                let d = p.iter().map(|&v| side(positions[v as usize])).fold(0.0f32, |m, d| if d.abs() > m.abs() { d } else { m });
                (d.abs() > eps).then_some(d < 0.0)
            })
            .collect();
        let mut sides: HashMap<u32, (bool, bool)> = HashMap::new();
        for (p, b) in self.mesh.polygons.iter().zip(&behind) {
            let Some(b) = *b else { continue };
            for &v in p.iter().filter(|v| on.contains(v)) {
                let s = sides.entry(v).or_default();
                if b { s.1 = true } else { s.0 = true }
            }
        }
        let mut split: Vec<u32> = sides.iter().filter(|(_, (front, back))| *front && *back).map(|(&v, _)| v).collect();
        split.sort_unstable();
        let mut copy: HashMap<u32, u32> = HashMap::new();
        for &v in &split {
            self.mesh.positions.push(positions[v as usize]);
            copy.insert(v, self.mesh.positions.len() as u32 - 1);
        }
        // Edges on the plane between polygons on both sides, before the polygons change.
        let edge_faces = self.edge_faces();
        let doubled: Vec<(u32, u32, usize)> = self
            .edges
            .iter()
            .filter_map(|&[a, b]| {
                if !copy.contains_key(&a) || !copy.contains_key(&b) {
                    return None;
                }
                let fs = edge_faces.get(&key(a, b))?;
                let back = fs.iter().copied().find(|&f| behind[f] == Some(true))?;
                fs.iter().any(|&f| behind[f] == Some(false)).then_some((a, b, back))
            })
            .collect();
        let count = self.mesh.polygons.len();
        let polygons = self.mesh.polygons.clone();
        for map in self.mesh.maps_mut() {
            if map.faces.len() != count {
                continue;
            }
            let mut copied: HashMap<u32, u32> = HashMap::new();
            // Copies of the map vertices, vertex by vertex.
            for &v in &split {
                for f in 0..count {
                    if behind[f] != Some(true) {
                        continue;
                    }
                    let p = &polygons[f];
                    for k in (0..p.len()).filter(|&k| p[k] == v) {
                        let m = map.faces[f][k];
                        let c = *copied.entry(m).or_insert_with(|| {
                            map.coords.push(map.coords[m as usize]);
                            map.coords.len() as u32 - 1
                        });
                        map.faces[f][k] = c;
                    }
                }
            }
        }
        for (f, _) in behind.iter().enumerate().filter(|(_, b)| **b == Some(true)) {
            for v in &mut self.mesh.polygons[f] {
                if let Some(&c) = copy.get(v) {
                    *v = c;
                }
            }
        }
        // Edges from a copied vertex to a vertex behind move to the copy.
        for e in &mut self.edges {
            let [a, b] = *e;
            let back = |v: u32| side(positions[v as usize]) < -eps;
            if let Some(&c) = copy.get(&a).filter(|_| back(b)) {
                e[0] = c;
            }
            if let Some(&c) = copy.get(&b).filter(|_| back(a)) {
                e[1] = c;
            }
        }
        for (a, b, back) in doubled {
            let p = &self.mesh.polygons[back];
            let (ca, cb) = (copy[&a], copy[&b]);
            let runs = (0..p.len()).any(|k| p[k] == ca && p[(k + 1) % p.len()] == cb);
            self.edges.push(if runs { [ca, cb] } else { [cb, ca] });
        }
    }

    /// Bridge two polygons: both go and a tube of `segments` rings joins their borders (poly-ops:
    /// bridge-polygon-cube, -mats, -side). The lower-numbered is `a`; see [`Poly::bridge_loops`].
    /// Its polygons take the material one above the highest of the polygons beside the two
    /// (fitted on three cases; the rule is not known). They are left selected.
    pub fn bridge_polygons(&mut self, first: usize, second: usize, segments: usize, threshold: f32) -> Result<Selection, String> {
        let count = self.mesh.polygons.len();
        if first == second || first >= count || second >= count {
            return Err(format!("bridge: no polygons {first} and {second} to bridge"));
        }
        let (fa, fb) = (first.min(second), first.max(second));
        if self.mesh.polygons[fa].iter().any(|v| self.mesh.polygons[fb].contains(v)) {
            return Err("bridge: polygons that share a corner or a side cannot be bridged".into());
        }
        let a = self.mesh.polygons[fa].clone();
        // B's corners run backwards along the tube; its first candidate starts at its first corner.
        let mut b = self.mesh.polygons[fb].clone();
        b.reverse();
        b.rotate_right(1);
        let edge_faces = self.edge_faces();
        let beside = |f: usize| -> Vec<usize> {
            let p = &self.mesh.polygons[f];
            (0..p.len()).filter_map(|k| edge_faces.get(&key(p[k], p[(k + 1) % p.len()]))).flatten().copied().filter(|&g| g != fa && g != fb).collect()
        };
        let neighbours: Vec<usize> = beside(fa).into_iter().chain(beside(fb)).collect();
        let material = neighbours.iter().map(|&f| self.mesh.material(f)).max().map_or(0, |m| m + 1);
        self.bridge_loops(&a, &b, Some((fa, fb)), segments, threshold, material, &neighbours)?;
        let made = segments.max(1) * a.len();
        let total = self.mesh.polygons.len() as u32;
        Ok(Selection { level: Level::Face, items: (total - made as u32..total).collect() })
    }

    /// Bridge two borders, each holding chosen edges (poly-ops: bridge-border-sheet): `a` is the
    /// border with the lowest-numbered chosen edge, starting where that edge starts as the
    /// polygon beside it runs it backwards. The tube takes the material of the polygon beside
    /// `a`'s first edge. The chosen edges stay selected.
    pub fn bridge_borders(&mut self, chosen: &[bool], segments: usize, threshold: f32) -> Result<Selection, String> {
        let picked: Vec<usize> = (0..self.edges.len()).filter(|&e| chosen.get(e).copied().unwrap_or(false)).collect();
        let edge_faces = self.edge_faces();
        // A border's run: each open edge as the bridge runs it, against the polygon beside it.
        let mut next: HashMap<u32, u32> = HashMap::new();
        let mut owner: HashMap<(u32, u32), usize> = HashMap::new();
        for (f, p) in self.mesh.polygons.iter().enumerate() {
            for k in 0..p.len() {
                let (x, y) = (p[k], p[(k + 1) % p.len()]);
                if edge_faces.get(&key(x, y)).is_some_and(|fs| fs.len() == 1) {
                    next.insert(y, x);
                    owner.insert((y, x), f);
                }
            }
        }
        let walk = |start: u32| -> Vec<u32> {
            let mut out = vec![start];
            let mut v = start;
            while let Some(&n) = next.get(&v) {
                if n == start || out.len() > next.len() {
                    break;
                }
                out.push(n);
                v = n;
            }
            out
        };
        let start_of = |e: usize| {
            let [x, y] = self.edges[e];
            if next.get(&x) == Some(&y) { x } else { y }
        };
        let &first = picked.first().ok_or("bridge: no border edges chosen")?;
        let a = walk(start_of(first));
        let on_a: HashSet<u32> = a.iter().copied().collect();
        let &other = picked.iter().find(|&&e| !on_a.contains(&self.edges[e][0])).ok_or("bridge: the chosen edges are on one border")?;
        let run = walk(start_of(other));
        // B runs backwards along the tube, starting at the end of its first chosen edge.
        let mut b: Vec<u32> = run.iter().rev().copied().collect();
        let b_start = run.get(1).copied().unwrap_or(run[0]);
        let at = b.iter().position(|&v| v == b_start).unwrap_or(0);
        b.rotate_left(at);
        if a.len() != b.len() {
            return Err("bridge: borders with different numbers of edges are not done yet".into());
        }
        let neighbours: Vec<usize> = a
            .iter()
            .zip(a.iter().cycle().skip(1))
            .chain(run.iter().zip(run.iter().cycle().skip(1)))
            .filter_map(|(&x, &y)| owner.get(&(x, y)).copied())
            .collect();
        let material = neighbours.first().map_or(0, |&f| self.mesh.material(f));
        self.bridge_loops(&a, &b, None, segments, threshold, material, &neighbours)?;
        Ok(Selection { level: Level::Edge, items: picked.iter().map(|&e| e as u32).collect() })
    }

    /// The tube between loops `a` and `b` (the same length; `b` running the other way): the
    /// rotation of `b` nearest `a` (the sum of squared distances, the first on a tie), then rings
    /// of new vertices `j / segments` of the way from each `a` corner to its `b` corner, ring by
    /// ring in `a`'s order. Polygons `remove` go first. Then a quad per ring and side, row by row
    /// from `a`: `r_j(a_k), r_j(a_k+1), r_j+1(a_k+1), r_j+1(a_k)`, with `material`; then the
    /// edges from ring to ring, row by row in `a`'s order, then round each new ring. A quad's map
    /// corners on `a` and `b` are those of the polygon beside that side (or the removed polygon's
    /// where none is), and its ring map vertices are made between them, shared where the
    /// polygons beside share both. Smoothing: the quads within `threshold` of each other across
    /// the tube join by column (see the code), and each such run, in order, takes the lowest group no polygon in
    /// `neighbours` and no run beside it has.
    #[allow(clippy::too_many_arguments)]
    fn bridge_loops(
        &mut self,
        a: &[u32],
        b: &[u32],
        remove: Option<(usize, usize)>,
        segments: usize,
        threshold: f32,
        material: u16,
        neighbours: &[usize],
    ) -> Result<(), String> {
        let (n, segments) = (a.len(), segments.max(1));
        if n < 3 || b.len() != n {
            return Err("bridge: the two sides must have the same number of corners".into());
        }
        let positions = self.mesh.positions.clone();
        let pos = |v: u32| positions[v as usize];
        let distance = |shift: usize| (0..n).map(|k| (0..3).map(|c| (pos(a[k])[c] - pos(b[(k + shift) % n])[c]).powi(2)).sum::<f32>()).sum::<f32>();
        let shift = (0..n).fold((0, f32::MAX), |best, s| if distance(s) < best.1 * (1.0 - 1e-4) { (s, distance(s)) } else { best }).0;
        let b: Vec<u32> = (0..n).map(|k| b[(k + shift) % n]).collect();
        // The map corners of each side, before anything goes: by (side, end), per channel.
        let edge_faces = self.edge_faces();
        let removed = |f: usize| remove.is_some_and(|(x, y)| f == x || f == y);
        let side_map = |poly: &Poly, x: u32, y: u32, own: Option<usize>| -> Vec<Option<(u32, u32)>> {
            let f = edge_faces.get(&key(x, y)).and_then(|fs| fs.iter().copied().find(|&g| !removed(g))).or(own);
            poly.mesh
                .maps()
                .map(|map| {
                    let f = f?;
                    let p = &poly.mesh.polygons[f];
                    let face = map.faces.get(f)?;
                    Some((face[p.iter().position(|&v| v == x)?], face[p.iter().position(|&v| v == y)?]))
                })
                .collect()
        };
        let a_maps: Vec<Vec<Option<(u32, u32)>>> = (0..n).map(|k| side_map(self, a[k], a[(k + 1) % n], remove.map(|r| r.0))).collect();
        let b_maps: Vec<Vec<Option<(u32, u32)>>> = (0..n).map(|k| side_map(self, b[k], b[(k + 1) % n], remove.map(|r| r.1))).collect();
        let neighbour_groups = neighbours.iter().fold(0, |acc, &f| acc | self.mesh.smoothing.get(f).copied().unwrap_or(0));
        if let Some((x, y)) = remove {
            let dead: Vec<bool> = (0..self.mesh.polygons.len()).map(|f| f == x || f == y).collect();
            delete_polygons(&mut self.mesh, &dead, false);
        }
        // The rings: ring j's vertex for a_k.
        let mut rings: Vec<Vec<u32>> = vec![a.to_vec()];
        for j in 1..segments {
            let t = j as f32 / segments as f32;
            let ring = (0..n)
                .map(|k| {
                    let (p, q) = (pos(a[k]), pos(b[k]));
                    self.mesh.positions.push([0, 1, 2].map(|c| p[c] + (q[c] - p[c]) * t));
                    self.mesh.positions.len() as u32 - 1
                })
                .collect();
            rings.push(ring);
        }
        rings.push(b.clone());
        let first = self.mesh.polygons.len();
        let channels = self.mesh.maps().count();
        let mut made: Vec<HashMap<(u32, u32, usize), u32>> = vec![HashMap::new(); channels];
        for j in 0..segments {
            for k in 0..n {
                let next = (k + 1) % n;
                let corners = vec![rings[j][k], rings[j][next], rings[j + 1][next], rings[j + 1][k]];
                for (c, (map, made)) in self.mesh.maps_mut().zip(made.iter_mut()).enumerate() {
                    let (Some((ak, an)), Some((bk, bn))) = (a_maps[k][c], b_maps[k][c]) else { continue };
                    // a_k and a_k+1's map vertices, and b_k and b_k+1's.
                    let ends = [(ak, bk), (an, bn)];
                    let mut ring_map = |row: usize, e: usize| -> u32 {
                        let (low, high) = ends[e];
                        if row == 0 {
                            return low;
                        }
                        if row == segments {
                            return high;
                        }
                        *made.entry((low, high, row)).or_insert_with(|| {
                            let t = row as f32 / segments as f32;
                            let (p, q) = (map.coords[low as usize], map.coords[high as usize]);
                            map.coords.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
                            map.coords.len() as u32 - 1
                        })
                    };
                    let (r0, r1) = (ring_map(j + 1, 0), ring_map(j + 1, 1));
                    let face = vec![ring_map(j, 0), ring_map(j, 1), r1, r0];
                    map.faces.push(face);
                }
                self.mesh.polygons.push(corners);
                if !self.mesh.materials.is_empty() || material != 0 {
                    let count = self.mesh.polygons.len() - 1;
                    self.mesh.materials.resize(count, 0);
                    self.mesh.materials.push(material);
                }
                if !self.mesh.diagonals.is_empty() {
                    self.mesh.diagonals.push(Vec::new());
                }
            }
        }
        for pair in rings.windows(2) {
            for (&low, &high) in pair[0].iter().zip(&pair[1]) {
                self.edges.push([low, high]);
            }
        }
        for ring in &rings[1..segments] {
            for k in 0..n {
                self.edges.push([ring[k], ring[(k + 1) % n]]);
            }
        }
        // Smoothing by column, the polygons along the tube from one side of `a` (Max's Bridge
        // "Smoothing": the most angle between columns that are smoothed together). Each column's
        // normal is the sum of its quads'; columns side by side within `threshold` join.
        let quads: Vec<usize> = (first..self.mesh.polygons.len()).collect();
        // A column with no area (a bridge between two holes in one plane) has no normal.
        let area = |k: usize| {
            (0..segments).fold([0.0f32; 3], |s, j| {
                let m = newell(&self.mesh.positions, &self.mesh.polygons[first + j * n + k]);
                [s[0] + m[0], s[1] + m[1], s[2] + m[2]]
            })
        };
        let largest = (0..n).map(|k| area(k).iter().map(|c| c * c).sum::<f32>()).fold(0.0f32, f32::max);
        let column_normal = |k: usize| {
            let s = area(k);
            if s.iter().map(|c| c * c).sum::<f32>() <= largest * 1e-8 { [0.0; 3] } else { unit(s) }
        };
        let normals: Vec<[f32; 3]> = (0..n).map(column_normal).collect();
        let limit = threshold.cos();
        let joined = |k: usize, l: usize| (0..3).map(|c| normals[k][c] * normals[l][c]).sum::<f32>() >= limit;
        let mut run = vec![usize::MAX; n];
        let mut runs = 0;
        for k in 0..n {
            if run[k] != usize::MAX {
                continue;
            }
            run[k] = runs;
            let mut stack = vec![k];
            while let Some(h) = stack.pop() {
                for g in [(h + 1) % n, (h + n - 1) % n] {
                    if run[g] == usize::MAX && joined(h, g) {
                        run[g] = runs;
                        stack.push(g);
                    }
                }
            }
            runs += 1;
        }
        let mut group = vec![0u32; runs];
        for r in 0..runs {
            let used = (0..n)
                .filter(|&k| run[k] == r)
                .flat_map(|k| [(k + 1) % n, (k + n - 1) % n])
                .filter(|&g| run[g] != r)
                .fold(neighbour_groups, |acc, g| acc | group[run[g]]);
            group[r] = (0..32).map(|bit| 1u32 << bit).find(|bit| used & bit == 0).unwrap_or(0);
        }
        if !self.mesh.smoothing.is_empty() {
            self.mesh.smoothing.truncate(first);
            self.mesh.smoothing.extend((0..quads.len()).map(|i| group[run[i % n]]));
        }
        drop_unused_map_vertices(&mut self.mesh);
        Ok(())
    }

    /// Bridge two edges with `segments` polygons (poly-ops: bridge-edge-sheet, -segs, -swap).
    /// The polygons start on `second`, running it against the polygon beside it, and end on
    /// `first`: `r_j(x_0), r_j(x_1), r_j+1(x_1), r_j+1(x_0)`, row by row. New vertices and edges
    /// are appended as each polygon meets them, corner by corner. The polygons take the material
    /// of the polygon beside `first` and no smoothing group; their map corners are those of the
    /// polygons beside, the rows between made between them. They are left selected.
    pub fn bridge_edges(&mut self, first: usize, second: usize, segments: usize) -> Result<Selection, String> {
        let segments = segments.max(1);
        let edge_faces = self.edge_faces();
        let side = |e: usize| -> Result<(u32, u32, usize), String> {
            let &[x, y] = self.edges.get(e).ok_or_else(|| format!("bridge: no edge {e}"))?;
            let f = *edge_faces.get(&key(x, y)).filter(|fs| fs.len() == 1).and_then(|fs| fs.first()).ok_or("bridge: only open edges can be bridged")?;
            let p = &self.mesh.polygons[f];
            let k = p.iter().position(|&v| v == x).unwrap_or(0);
            // As the polygon beside runs it.
            Ok(if p[(k + 1) % p.len()] == y { (x, y, f) } else { (y, x, f) })
        };
        let (y0, y1, fy) = side(first)?;
        let (s0, s1, fx) = side(second)?;
        let (x0, x1) = (s1, s0);
        let map_at = |poly: &Poly, f: usize, v: u32| -> Vec<Option<u32>> {
            let k = poly.mesh.polygons[f].iter().position(|&x| x == v);
            poly.mesh.maps().map(|m| k.and_then(|k| m.faces.get(f).and_then(|face| face.get(k)).copied())).collect()
        };
        let (mx0, mx1, my0, my1) = (map_at(self, fx, x0), map_at(self, fx, x1), map_at(self, fy, y0), map_at(self, fy, y1));
        let material = self.mesh.material(fy);
        let mut rows: Vec<[u32; 2]> = vec![[x0, x1]];
        let mut row_maps: Vec<Vec<[Option<u32>; 2]>> = vec![mx0.iter().zip(&mx1).map(|(a, b)| [*a, *b]).collect()];
        let first_polygon = self.mesh.polygons.len() as u32;
        let mut index = self.edge_index();
        for j in 1..=segments {
            let t = j as f32 / segments as f32;
            // Each polygon's far side: new vertices (as met: x_1's first), or the first edge.
            let far: [u32; 2] = if j == segments {
                [y0, y1]
            } else {
                let mut out = [0; 2];
                for (slot, (x, y)) in [(x1, y1), (x0, y0)].into_iter().enumerate() {
                    let (p, q) = (self.mesh.positions[x as usize], self.mesh.positions[y as usize]);
                    self.mesh.positions.push([0, 1, 2].map(|c| p[c] + (q[c] - p[c]) * t));
                    out[1 - slot] = self.mesh.positions.len() as u32 - 1;
                }
                out
            };
            let far_maps: Vec<[Option<u32>; 2]> = if j == segments {
                my0.iter().zip(&my1).map(|(a, b)| [*a, *b]).collect()
            } else {
                let mut out = Vec::new();
                for (c, map) in self.mesh.maps_mut().enumerate() {
                    let mut pair = [None; 2];
                    for (slot, (x, y)) in [(mx1[c], my1[c]), (mx0[c], my0[c])].into_iter().enumerate() {
                        let (Some(x), Some(y)) = (x, y) else { continue };
                        let (p, q) = (map.coords[x as usize], map.coords[y as usize]);
                        map.coords.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
                        pair[1 - slot] = Some(map.coords.len() as u32 - 1);
                    }
                    out.push(pair);
                }
                out
            };
            let near = *rows.last().unwrap();
            let corners = vec![near[0], near[1], far[1], far[0]];
            let near_maps = row_maps.last().unwrap().clone();
            for (c, map) in self.mesh.maps_mut().enumerate() {
                let ([Some(a), Some(b)], [Some(d), Some(e)]) = (near_maps[c], far_maps[c]) else { continue };
                map.faces.push(vec![a, b, e, d]);
            }
            for k in 0..4 {
                let (u, v) = (corners[k], corners[(k + 1) % 4]);
                if let std::collections::hash_map::Entry::Vacant(slot) = index.entry(key(u, v)) {
                    slot.insert(self.edges.len());
                    self.edges.push([u, v]);
                }
            }
            if !self.mesh.materials.is_empty() || material != 0 {
                let count = self.mesh.polygons.len();
                self.mesh.materials.resize(count, 0);
                self.mesh.materials.push(material);
            }
            if !self.mesh.smoothing.is_empty() {
                self.mesh.smoothing.push(0);
            }
            if !self.mesh.diagonals.is_empty() {
                self.mesh.diagonals.push(Vec::new());
            }
            self.mesh.polygons.push(corners);
            rows.push(far);
            row_maps.push(far_maps);
        }
        Ok(Selection { level: Level::Face, items: (first_polygon..self.mesh.polygons.len() as u32).collect() })
    }

    /// Hinge From Edge (poly-ops: hinge-sheet): polygon `f` turns `angle` (radians) about edge
    /// `hinge`, one of its sides, in `segments` steps, the sides it sweeps closed. Positive turns it
    /// toward its normal (about the hinge as the polygon runs it, right-handed).
    ///
    /// - each corner off the hinge gets a copy per step, step by step in corner order (the hinge's
    ///   two stay), and the polygon takes the last copies;
    /// - then per step a polygon per side off the hinge, round the polygon from the hinge's end:
    ///   `r_j(u), r_j(v), r_j+1(v), r_j+1(u)`, a triangle where a corner is on the hinge, with the
    ///   polygon's material;
    /// - edges: each step's copy of the polygon's sides off the hinge, step by step, then from
    ///   step to step for each corner off the hinge;
    /// - smoothing by column, the polygons swept by one side, as Bridge does (45°), avoiding the
    ///   polygon's own groups and its neighbours';
    /// - the polygon's map vertices are copied (in their order) for it alone; the sides get a
    ///   strip: across, the distance round the polygon from the hinge's end over its perimeter,
    ///   along, the step over the steps; the hinge's corners one map vertex each, half way, last.
    ///
    /// The polygon stays selected.
    pub fn hinge(&mut self, f: usize, hinge: usize, angle: f32, segments: usize) -> Result<Selection, String> {
        let segments = segments.max(1);
        let p = self.mesh.polygons.get(f).cloned().ok_or_else(|| format!("hinge: no polygon {f}"))?;
        let &[ha, hb] = self.edges.get(hinge).ok_or_else(|| format!("hinge: no edge {hinge}"))?;
        let n = p.len();
        // The hinge as the polygon runs it: corner s to s + 1.
        let s = (0..n).find(|&k| key(p[k], p[(k + 1) % n]) == key(ha, hb)).ok_or("hinge: the hinge must be a side of the polygon")?;
        let (u, v) = (p[s], p[(s + 1) % n]);
        // Round the polygon from the hinge's end: v, then the corners off the hinge, then u.
        let path: Vec<u32> = (0..n).map(|i| p[(s + 1 + i) % n]).collect();
        let positions = self.mesh.positions.clone();
        let (pu, pv) = (positions[u as usize], positions[v as usize]);
        let axis = unit([pv[0] - pu[0], pv[1] - pu[1], pv[2] - pu[2]]);
        let turn = |q: [f32; 3], t: f32| -> [f32; 3] {
            // Rodrigues' rotation of q about the hinge through u.
            let d = [q[0] - pu[0], q[1] - pu[1], q[2] - pu[2]];
            let (c, sn) = (t.cos(), t.sin());
            let k = axis;
            let cross = [k[1] * d[2] - k[2] * d[1], k[2] * d[0] - k[0] * d[2], k[0] * d[1] - k[1] * d[0]];
            let dot = k[0] * d[0] + k[1] * d[1] + k[2] * d[2];
            [0, 1, 2].map(|i| pu[i] + d[i] * c + cross[i] * sn + k[i] * dot * (1.0 - c))
        };
        let free: Vec<u32> = p.iter().copied().filter(|&x| x != u && x != v).collect();
        // ring[j][x]: corner x's copy at step j (the corner itself at 0; the hinge's always).
        let mut rings: Vec<HashMap<u32, u32>> = vec![p.iter().map(|&x| (x, x)).collect()];
        for j in 1..=segments {
            let t = angle * j as f32 / segments as f32;
            let mut ring: HashMap<u32, u32> = [(u, u), (v, v)].into_iter().collect();
            for &x in &free {
                self.mesh.positions.push(turn(positions[x as usize], t));
                ring.insert(x, self.mesh.positions.len() as u32 - 1);
            }
            rings.push(ring);
        }
        let last = &rings[segments];
        let count = self.mesh.polygons.len();
        let neighbours: Vec<usize> = {
            let edge_faces = self.edge_faces();
            (0..n).filter_map(|k| edge_faces.get(&key(p[k], p[(k + 1) % n]))).flatten().copied().filter(|&g| g != f).collect()
        };
        let neighbour_groups = neighbours.iter().chain([&f]).fold(0, |acc, &g| acc | self.mesh.smoothing.get(g).copied().unwrap_or(0));
        // The sides: per step, per side off the hinge (path[i] to path[i + 1]).
        let sides = n - 1;
        let mut made: Vec<Vec<u32>> = Vec::new();
        for j in 0..segments {
            for i in 0..sides {
                let (x, y) = (path[i], path[i + 1]);
                let quad = [rings[j][&x], rings[j][&y], rings[j + 1][&y], rings[j + 1][&x]];
                let mut corners: Vec<u32> = Vec::with_capacity(4);
                for c in quad {
                    if corners.last() != Some(&c) && corners.first() != Some(&c) {
                        corners.push(c);
                    }
                }
                made.push(corners);
            }
        }
        // Maps: the polygon's own copies, then the strip.
        let perimeter: Vec<f32> = {
            let mut out = vec![0.0];
            for i in 0..n {
                let (a, b) = (positions[path[i] as usize], positions[path[(i + 1) % n] as usize]);
                out.push(out[i] + (0..3).map(|c| (b[c] - a[c]).powi(2)).sum::<f32>().sqrt());
            }
            out
        };
        let total = perimeter[n].max(f32::EPSILON);
        let mut strip_faces: Vec<Option<Vec<Vec<u32>>>> = Vec::new();
        for map in self.mesh.maps_mut() {
            if map.faces.len() != count {
                strip_faces.push(None);
                continue;
            }
            let old = map.faces[f].clone();
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by_key(|&k| old[k]);
            let mut copied = vec![0u32; n];
            for k in order {
                map.coords.push(map.coords[old[k] as usize]);
                copied[k] = map.coords.len() as u32 - 1;
            }
            map.faces[f] = copied;
            // The strip: rows of the corners off the hinge, then the hinge's two.
            let mut at: HashMap<(u32, usize), u32> = HashMap::new();
            for j in 0..=segments {
                for (i, &x) in path.iter().enumerate().take(n - 1).skip(1) {
                    map.coords.push([perimeter[i] / total, j as f32 / segments as f32]);
                    at.insert((x, j), map.coords.len() as u32 - 1);
                }
            }
            for (i, x) in [(0, v), (n - 1, u)] {
                map.coords.push([perimeter[i] / total, 0.5]);
                let m = map.coords.len() as u32 - 1;
                for j in 0..=segments {
                    at.insert((x, j), m);
                }
            }
            let faces = (0..segments)
                .flat_map(|j| (0..sides).map(move |i| (j, i)))
                .map(|(j, i)| {
                    let (x, y) = (path[i], path[i + 1]);
                    let quad = [at[&(x, j)], at[&(y, j)], at[&(y, j + 1)], at[&(x, j + 1)]];
                    let mut corners: Vec<u32> = Vec::with_capacity(4);
                    for c in quad {
                        if corners.last() != Some(&c) && corners.first() != Some(&c) {
                            corners.push(c);
                        }
                    }
                    corners
                })
                .collect();
            strip_faces.push(Some(faces));
        }
        self.mesh.polygons[f] = p.iter().map(|x| last[x]).collect();
        if let Some(d) = self.mesh.diagonals.get_mut(f) {
            d.clear();
        }
        let material = self.mesh.material(f);
        let first = self.mesh.polygons.len();
        for (i, corners) in made.into_iter().enumerate() {
            for (map, faces) in self.mesh.maps_mut().zip(&strip_faces) {
                if let Some(faces) = faces {
                    map.faces.push(faces[i].clone());
                }
            }
            if !self.mesh.materials.is_empty() {
                self.mesh.materials.push(material);
            }
            if !self.mesh.diagonals.is_empty() {
                self.mesh.diagonals.push(Vec::new());
            }
            self.mesh.polygons.push(corners);
        }
        for ring in &rings[1..] {
            for i in 0..sides {
                self.edges.push([ring[&path[i]], ring[&path[i + 1]]]);
            }
        }
        for pair in rings.windows(2) {
            for &x in path.iter().take(n - 1).skip(1) {
                self.edges.push([pair[0][&x], pair[1][&x]]);
            }
        }
        // Smoothing by column, as Bridge does.
        let normal = |i: usize| {
            let s = (0..segments).fold([0.0f32; 3], |acc, j| {
                let m = newell(&self.mesh.positions, &self.mesh.polygons[first + j * sides + i]);
                [acc[0] + m[0], acc[1] + m[1], acc[2] + m[2]]
            });
            unit(s)
        };
        let normals: Vec<[f32; 3]> = (0..sides).map(normal).collect();
        let limit = std::f32::consts::FRAC_PI_4.cos();
        let mut run = vec![0usize; sides];
        for i in 1..sides {
            let joined = (0..3).map(|c| normals[i][c] * normals[i - 1][c]).sum::<f32>() >= limit;
            run[i] = if joined { run[i - 1] } else { run[i - 1] + 1 };
        }
        let runs = run.last().map_or(0, |r| r + 1);
        let mut group = vec![0u32; runs];
        for r in 0..runs {
            let used = (0..sides)
                .filter(|&i| run[i] == r)
                .flat_map(|i| [i.wrapping_sub(1), i + 1])
                .filter(|&g| g < sides && run[g] != r)
                .fold(neighbour_groups, |acc, g| acc | group[run[g]]);
            group[r] = (0..32).map(|bit| 1u32 << bit).find(|bit| used & bit == 0).unwrap_or(0);
        }
        if !self.mesh.smoothing.is_empty() {
            self.mesh.smoothing.extend((0..segments * sides).map(|k| group[run[k % sides]]));
        }
        Ok(Selection { level: Level::Face, items: vec![f as u32] })
    }

    /// MeshSmooth on part of the mesh (poly-ops: meshsmooth-sheet), one iteration: the polygons
    /// using a chosen vertex are divided, the rest kept.
    ///
    /// - a centre per divided polygon, in polygon order, then a middle per edge between two
    ///   divided polygons, in edge order (the map vertices the same way, a middle per pair of map
    ///   vertices);
    /// - the polygons kept stay first, in order; then each divided polygon, in order, gives per corner: a quad `v, out middle, centre, in
    ///   middle` where both its sides are divided, else a triangle `v, next, centre` (`next` the
    ///   out side's middle when it has one) and, when only the in side is divided, `in middle,
    ///   v, centre`; with its material and smoothing groups;
    /// - the edges are numbered again by walking the polygons.
    ///
    /// Positions are Catmull-Clark's: the centres the corners' mean, a middle the mean of its ends
    /// and the two centres, and a vertex all of whose polygons are divided and whose edges all
    /// are `(F + 2R + (n - 3) P) / n`; the others stay (meshsmooth-cube: a box corner goes to
    /// (-7.778, -7.778, 17.778)).
    pub fn mesh_smooth(&mut self, vertices: &[bool]) -> Selection {
        let count = self.mesh.polygons.len();
        let chosen = |v: u32| vertices.get(v as usize).copied().unwrap_or(false);
        let divided: Vec<bool> = self.mesh.polygons.iter().map(|p| p.iter().any(|&v| chosen(v))).collect();
        let positions = self.mesh.positions.clone();
        let edge_faces = self.edge_faces();
        let mean = |pts: &mut dyn Iterator<Item = [f32; 3]>| {
            let (mut s, mut n) = ([0.0f32; 3], 0.0f32);
            for p in pts {
                s = [s[0] + p[0], s[1] + p[1], s[2] + p[2]];
                n += 1.0;
            }
            s.map(|c| c / n.max(1.0))
        };
        let mut centre: HashMap<usize, u32> = HashMap::new();
        for f in (0..count).filter(|&f| divided[f]) {
            let at = mean(&mut self.mesh.polygons[f].iter().map(|&v| positions[v as usize]));
            self.mesh.positions.push(at);
            centre.insert(f, self.mesh.positions.len() as u32 - 1);
        }
        let split = |a: u32, b: u32| edge_faces.get(&key(a, b)).is_some_and(|fs| fs.len() == 2 && fs.iter().all(|&f| divided[f]));
        let mut middle: HashMap<(u32, u32), u32> = HashMap::new();
        for &[a, b] in &self.edges {
            if !split(a, b) || middle.contains_key(&key(a, b)) {
                continue;
            }
            let fs = &edge_faces[&key(a, b)];
            let at = mean(
                &mut [positions[a as usize], positions[b as usize], self.mesh.positions[centre[&fs[0]] as usize], self.mesh.positions[centre[&fs[1]] as usize]]
                    .into_iter(),
            );
            self.mesh.positions.push(at);
            middle.insert(key(a, b), self.mesh.positions.len() as u32 - 1);
        }
        // Map vertices: centres, then middles per pair of map vertices, edge by edge.
        let polygons = self.mesh.polygons.clone();
        let mut map_centre: Vec<HashMap<usize, u32>> = Vec::new();
        let mut map_middle: Vec<HashMap<(u32, u32), u32>> = Vec::new();
        for map in self.mesh.maps_mut() {
            let (mut centres, mut middles) = (HashMap::new(), HashMap::new());
            if map.faces.len() == count {
                for f in (0..count).filter(|&f| divided[f]) {
                    let face = &map.faces[f];
                    let n = face.len() as f32;
                    let at = face.iter().fold([0.0f32; 2], |s, &m| [s[0] + map.coords[m as usize][0] / n, s[1] + map.coords[m as usize][1] / n]);
                    map.coords.push(at);
                    centres.insert(f, map.coords.len() as u32 - 1);
                }
                for e in 0..self.edges.len() {
                    let [a, b] = self.edges[e];
                    let Some(fs) = edge_faces.get(&key(a, b)).filter(|_| split(a, b)) else { continue };
                    for &f in fs {
                        let p = &polygons[f];
                        let (Some(ka), Some(kb)) = (p.iter().position(|&v| v == a), p.iter().position(|&v| v == b)) else { continue };
                        let (ma, mb) = (map.faces[f][ka], map.faces[f][kb]);
                        middles.entry((ma.min(mb), ma.max(mb))).or_insert_with(|| {
                            let (p, q) = (map.coords[ma as usize], map.coords[mb as usize]);
                            map.coords.push([(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0]);
                            map.coords.len() as u32 - 1
                        });
                    }
                }
            }
            map_centre.push(centres);
            map_middle.push(middles);
        }
        // The vertices that move: every polygon round them divided, no open edge.
        let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
        for (f, p) in polygons.iter().enumerate() {
            for &v in p {
                around.entry(v).or_default().push(f);
            }
        }
        let mut moved: Vec<(u32, [f32; 3])> = Vec::new();
        for (&v, fs) in &around {
            if !fs.iter().all(|&f| divided[f]) {
                continue;
            }
            let edges: Vec<(u32, u32)> = self.edges.iter().filter(|e| e.contains(&v)).map(|&[a, b]| key(a, b)).collect();
            if edges.iter().any(|&(a, b)| !split(a, b)) {
                continue;
            }
            let n = fs.len() as f32;
            let f_mean = mean(&mut fs.iter().map(|f| self.mesh.positions[centre[f] as usize]));
            let r_mean = mean(&mut edges.iter().map(|&(a, b)| {
                let (p, q) = (positions[a as usize], positions[b as usize]);
                [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, (p[2] + q[2]) / 2.0]
            }));
            let p = positions[v as usize];
            moved.push((v, [0, 1, 2].map(|c| (f_mean[c] + 2.0 * r_mean[c] + (n - 3.0) * p[c]) / n)));
        }
        for (v, at) in moved {
            self.mesh.positions[v as usize] = at;
        }
        // The polygons: the ones kept, in order, then the divided ones' pieces.
        let mut out_polygons: Vec<Vec<u32>> = Vec::new();
        let mut out_maps: Vec<Vec<Vec<u32>>> = vec![Vec::new(); map_centre.len()];
        let mut from: Vec<usize> = Vec::new();
        let mut selected: Vec<u32> = Vec::new();
        let order: Vec<usize> = (0..count).filter(|&f| !divided[f]).chain((0..count).filter(|&f| divided[f])).collect();
        for f in order {
            let p = &polygons[f];
            if !divided[f] {
                out_polygons.push(p.clone());
                for (c, map) in self.mesh.maps().enumerate() {
                    out_maps[c].push(map.faces.get(f).cloned().unwrap_or_default());
                }
                from.push(f);
                continue;
            }
            let n = p.len();
            let mut pieces: Vec<Vec<usize>> = Vec::new();
            // Corners as indices: 0..n the corners, n + k the out middle of corner k, 2n the centre.
            for k in 0..n {
                let (prev, v, next) = (p[(k + n - 1) % n], p[k], p[(k + 1) % n]);
                let (out_split, in_split) = (split(v, next), split(prev, v));
                let out = if out_split { n + k } else { (k + 1) % n };
                let in_middle = n + (k + n - 1) % n;
                if out_split && in_split {
                    pieces.push(vec![k, n + k, 2 * n, in_middle]);
                    continue;
                }
                pieces.push(vec![k, out, 2 * n]);
                if in_split {
                    pieces.push(vec![in_middle, k, 2 * n]);
                }
            }
            let resolve = |i: usize| -> u32 {
                if i < n {
                    p[i]
                } else if i < 2 * n {
                    middle[&key(p[i - n], p[(i - n + 1) % n])]
                } else {
                    centre[&f]
                }
            };
            for piece in &pieces {
                if p.iter().any(|&v| chosen(v)) {
                    selected.push(out_polygons.len() as u32);
                }
                out_polygons.push(piece.iter().map(|&i| resolve(i)).collect());
                for (c, map) in self.mesh.maps().enumerate() {
                    let Some(face) = map.faces.get(f).filter(|_| map.faces.len() == count) else {
                        out_maps[c].push(Vec::new());
                        continue;
                    };
                    let m = |i: usize| -> u32 {
                        if i < n {
                            face[i]
                        } else if i < 2 * n {
                            let (a, b) = (face[i - n], face[(i - n + 1) % n]);
                            map_middle[c][&(a.min(b), a.max(b))]
                        } else {
                            map_centre[c][&f]
                        }
                    };
                    out_maps[c].push(piece.iter().map(|&i| m(i)).collect());
                }
                from.push(f);
            }
        }
        let mesh = &mut self.mesh;
        if !mesh.materials.is_empty() {
            mesh.materials = from.iter().map(|&f| mesh.materials.get(f).copied().unwrap_or(0)).collect();
        }
        if !mesh.smoothing.is_empty() {
            mesh.smoothing = from.iter().map(|&f| mesh.smoothing.get(f).copied().unwrap_or(0)).collect();
        }
        if !mesh.diagonals.is_empty() {
            mesh.diagonals = vec![Vec::new(); from.len()];
        }
        for (map, faces) in mesh.maps_mut().zip(out_maps) {
            if map.faces.len() == count {
                map.faces = faces;
            }
        }
        mesh.polygons = out_polygons;
        self.edges = walk_edges(&self.mesh.polygons);
        Selection { level: Level::Face, items: selected }
    }

    /// The chosen polygons as a mesh of their own (Detach): their vertices in their old order,
    /// their map vertices the same way, material ids and smoothing
    /// groups kept, edges walked. Unless `clone`, they go from this mesh as Delete takes them
    /// (`isolated`: the vertices left unused go too). Edit Poly records a detach as that delete
    /// (poly-ops: detach-sheet); the new object is the caller's to make.
    pub fn detach(&mut self, faces: &[bool], clone: bool, isolated: bool) -> (Selection, Poly) {
        let picked: Vec<usize> = (0..self.mesh.polygons.len()).filter(|&f| faces.get(f).copied().unwrap_or(false)).collect();
        // In their old order: the lowest-numbered first.
        let mut used: Vec<u32> = picked.iter().flat_map(|&f| self.mesh.polygons[f].iter().copied()).collect();
        used.sort_unstable();
        used.dedup();
        let renumber: HashMap<u32, u32> = used.iter().enumerate().map(|(i, &v)| (v, i as u32)).collect();
        let positions: Vec<[f32; 3]> = used.iter().map(|&v| self.mesh.positions[v as usize]).collect();
        let polygons: Vec<Vec<u32>> = picked.iter().map(|&f| self.mesh.polygons[f].iter().map(|v| renumber[v]).collect()).collect();
        let mut part = Mesh::new(positions, polygons);
        if !self.mesh.materials.is_empty() {
            part.materials = picked.iter().map(|&f| self.mesh.material(f)).collect();
        }
        if !self.mesh.smoothing.is_empty() {
            part.smoothing = picked.iter().map(|&f| self.mesh.smoothing.get(f).copied().unwrap_or(0)).collect();
        }
        let count = self.mesh.polygons.len();
        let channel = |map: &crate::MapChannel| -> Option<crate::MapChannel> {
            if map.faces.len() != count {
                return None;
            }
            let mut used: Vec<u32> = picked.iter().flat_map(|&f| map.faces[f].iter().copied()).collect();
            used.sort_unstable();
            used.dedup();
            let renumber: HashMap<u32, u32> = used.iter().enumerate().map(|(i, &m)| (m, i as u32)).collect();
            let coords: Vec<[f32; 2]> = used.iter().map(|&m| map.coords[m as usize]).collect();
            let faces: Vec<Vec<u32>> = picked.iter().map(|&f| map.faces[f].iter().map(|m| renumber[m]).collect()).collect();
            Some(crate::MapChannel { coords, faces })
        };
        part.uvs = self.mesh.uvs.as_ref().and_then(channel);
        part.channels = self.mesh.channels.iter().filter_map(|(n, map)| channel(map).map(|m| (*n, m))).collect();
        let part = Poly::new(part);
        let selection = if clone { Selection::of(Level::Face, faces) } else { self.delete_faces(faces, isolated) };
        (selection, part)
    }

    /// Attach: `other`'s vertices, polygons, edges (in its own numbering) and map vertices are
    /// appended after this mesh's, with its material ids and smoothing groups (poly-ops:
    /// attach-sheet). It must already be in this mesh's object space. A map channel only one
    /// side has gets a map vertex at 0, 0 for the other side's corners.
    pub fn attach(&mut self, other: &Poly) -> Selection {
        let (vertices, faces) = (self.mesh.positions.len() as u32, self.mesh.polygons.len());
        let theirs = other.mesh.polygons.len();
        let blank = |polygons: &[Vec<u32>]| crate::MapChannel { coords: vec![[0.0, 0.0]], faces: polygons.iter().map(|p| vec![0; p.len()]).collect() };
        let join = |mine: Option<crate::MapChannel>, theirs_map: Option<&crate::MapChannel>, host: &[Vec<u32>]| -> crate::MapChannel {
            let mut out = mine.unwrap_or_else(|| blank(host));
            let add = theirs_map.cloned().unwrap_or_else(|| blank(&other.mesh.polygons));
            let offset = out.coords.len() as u32;
            out.coords.extend(add.coords);
            out.faces.extend(add.faces.into_iter().map(|f| f.into_iter().map(|m| m + offset).collect()));
            out
        };
        let host = self.mesh.polygons.clone();
        if self.mesh.uvs.is_some() || other.mesh.uvs.is_some() {
            self.mesh.uvs = Some(join(self.mesh.uvs.take(), other.mesh.uvs.as_ref(), &host));
        }
        let mut numbers: Vec<u16> = self.mesh.channels.iter().chain(&other.mesh.channels).map(|(n, _)| *n).collect();
        numbers.sort_unstable();
        numbers.dedup();
        let mut mine = std::mem::take(&mut self.mesh.channels);
        self.mesh.channels = numbers
            .into_iter()
            .map(|n| {
                let own = mine.iter().position(|(m, _)| *m == n).map(|i| mine.remove(i).1);
                (n, join(own, other.mesh.channels.iter().find(|(m, _)| *m == n).map(|(_, c)| c), &host))
            })
            .collect();
        self.mesh.positions.extend(other.mesh.positions.iter().copied());
        self.mesh.polygons.extend(other.mesh.polygons.iter().map(|p| p.iter().map(|v| v + vertices).collect::<Vec<u32>>()));
        self.edges.extend(other.edges.iter().map(|e| e.map(|v| v + vertices)));
        if !self.mesh.materials.is_empty() || !other.mesh.materials.is_empty() {
            self.mesh.materials.resize(faces, 0);
            self.mesh.materials.extend((0..theirs).map(|f| other.mesh.material(f)));
        }
        if !self.mesh.smoothing.is_empty() || !other.mesh.smoothing.is_empty() {
            self.mesh.smoothing.resize(faces, 0);
            self.mesh.smoothing.extend((0..theirs).map(|f| other.mesh.smoothing.get(f).copied().unwrap_or(0)));
        }
        if !self.mesh.diagonals.is_empty() || !other.mesh.diagonals.is_empty() {
            self.mesh.diagonals.resize(faces, Vec::new());
            self.mesh.diagonals.extend((0..theirs).map(|f| other.mesh.diagonals.get(f).cloned().unwrap_or_default()));
        }
        Selection { level: Level::Face, items: Vec::new() }
    }

    /// Cut, point to point (poly-ops: cut-edges, cut-vertices, cut-inside). Each point is given
    /// with a polygon it lies in: on a corner, on a side (which it divides, as Insert Vertex
    /// does), or inside it, where a new vertex is joined by an edge to the polygon's nearest
    /// corner. From point to point the cut runs straight across the polygons between, dividing
    /// each side it crosses; each polygon it crosses is split along it, the corners from where it
    /// enters round to where it leaves becoming a new polygon at the end. Edges as they come: a
    /// divided side's second piece, a join, then the segment just cut. The segments are left
    /// selected.
    pub fn cut_points(&mut self, points: &[(usize, [f32; 3])]) -> Result<Selection, String> {
        let [(f0, p0), ..] = points[..] else { return Err("cut: at least two points".into()) };
        if points.len() < 2 {
            return Err("cut: at least two points".into());
        }
        let mut inner: HashMap<u32, Vec<Option<u32>>> = HashMap::new();
        let mut segments: Vec<u32> = Vec::new();
        let mut face = f0;
        // The cut so far in `face`: from the corner it came in by to where it is.
        let mut path = self.cut_point(f0, p0, &mut inner)?;
        path.reverse();
        for &(f1, p1) in &points[1..] {
            let mut visited: HashSet<usize> = HashSet::new();
            loop {
                let at = *path.last().unwrap();
                if face == f1 {
                    let end = self.cut_point(face, p1, &mut inner)?;
                    let mut whole = path.clone();
                    whole.extend(end.iter());
                    self.split_path(face, &whole, &inner);
                    let reached = end[0];
                    segments.push(self.edges.len() as u32);
                    self.edges.push([at, reached]);
                    // An end inside goes on from its own vertex, in the same polygon.
                    path = if end.len() > 1 { vec![end[1], end[0]] } else { vec![reached] };
                    break;
                }
                if !visited.insert(face) {
                    return Err("cut: could not find a way to the next point".into());
                }
                let start = self.mesh.positions[at as usize];
                let n = unit(newell(&self.mesh.positions, &self.mesh.polygons[face]));
                let d = [p1[0] - start[0], p1[1] - start[1], p1[2] - start[2]];
                let m = unit([d[1] * n[2] - d[2] * n[1], d[2] * n[0] - d[0] * n[2], d[0] * n[1] - d[1] * n[0]]);
                let side = |q: [f32; 3]| (0..3).map(|c| (q[c] - start[c]) * m[c]).sum::<f32>();
                let ahead = |q: [f32; 3]| (0..3).map(|c| (q[c] - start[c]) * d[c]).sum::<f32>();
                let p = self.mesh.polygons[face].clone();
                let mut best: Option<(f32, u32, u32, f32)> = None;
                for i in 0..p.len() {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    if a == at || b == at {
                        continue;
                    }
                    let (pa, pb) = (self.mesh.positions[a as usize], self.mesh.positions[b as usize]);
                    let (sa, sb) = (side(pa), side(pb));
                    if (sa > 0.0 && sb > 0.0) || (sa < 0.0 && sb < 0.0) {
                        continue;
                    }
                    let t = if (sa - sb).abs() > f32::EPSILON { sa / (sa - sb) } else { 0.5 };
                    let q = [0, 1, 2].map(|c| pa[c] + (pb[c] - pa[c]) * t);
                    let progress = ahead(q);
                    if progress > 0.0 && best.is_none_or(|b| progress < b.0) {
                        best = Some((progress, a, b, t));
                    }
                }
                let (_, a, b, t) = best.ok_or("cut: the line leaves the mesh")?;
                let e = self.edge_index().get(&key(a, b)).copied().ok_or("cut: a side without an edge")?;
                let exit = if t <= 1e-4 {
                    a
                } else if t >= 1.0 - 1e-4 {
                    b
                } else {
                    let [ea, _] = self.edges[e];
                    self.insert_vertex_in_edge(e, if ea == a { t } else { 1.0 - t })?.items[0]
                };
                let mut whole = path.clone();
                whole.push(exit);
                self.split_path(face, &whole, &inner);
                segments.push(self.edges.len() as u32);
                self.edges.push([at, exit]);
                // On to the polygon across: it holds the exit and the side's two ends (or, at a
                // corner, the exit and lies farther along).
                let previous = face;
                face = (0..self.mesh.polygons.len())
                    .filter(|&g| g != previous && !visited.contains(&g))
                    .filter(|&g| {
                        let q = &self.mesh.polygons[g];
                        q.contains(&exit) && (exit == a || exit == b || (q.contains(&a) && q.contains(&b)))
                    })
                    .max_by(|&g, &h| {
                        let centre = |f: usize| {
                            let q = &self.mesh.polygons[f];
                            let c = q.iter().fold([0.0f32; 3], |s, &v| {
                                let x = self.mesh.positions[v as usize];
                                [s[0] + x[0], s[1] + x[1], s[2] + x[2]]
                            });
                            ahead(c.map(|x| x / q.len() as f32))
                        };
                        centre(g).total_cmp(&centre(h))
                    })
                    .ok_or("cut: the line leaves the mesh")?;
                path = vec![exit];
            }
        }
        Ok(Selection { level: Level::Edge, items: segments })
    }

    /// Where a cut point in polygon `f` lands: `[v]` for a corner or a side's point (dividing
    /// the side), `[v, corner]` for a point inside, `v` new and joined to the nearest corner.
    fn cut_point(&mut self, f: usize, point: [f32; 3], inner: &mut HashMap<u32, Vec<Option<u32>>>) -> Result<Vec<u32>, String> {
        let p = self.mesh.polygons.get(f).cloned().ok_or_else(|| format!("cut: no polygon {f}"))?;
        let (lo, hi) = p.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), &v| {
            let q = self.mesh.positions[v as usize];
            ([0, 1, 2].map(|c| lo[c].min(q[c])), [0, 1, 2].map(|c| hi[c].max(q[c])))
        });
        let tolerance = (0..3).map(|c| (hi[c] - lo[c]).powi(2)).sum::<f32>().sqrt() * 1e-3;
        let dist = |q: [f32; 3]| (0..3).map(|c| (q[c] - point[c]).powi(2)).sum::<f32>().sqrt();
        if let Some(&v) = p.iter().find(|&&v| dist(self.mesh.positions[v as usize]) <= tolerance) {
            return Ok(vec![v]);
        }
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let (pa, pb) = (self.mesh.positions[a as usize], self.mesh.positions[b as usize]);
            let ab = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
            let length = ab.iter().map(|c| c * c).sum::<f32>();
            let t = ((0..3).map(|c| (point[c] - pa[c]) * ab[c]).sum::<f32>() / length.max(f32::EPSILON)).clamp(0.0, 1.0);
            if dist([0, 1, 2].map(|c| pa[c] + ab[c] * t)) <= tolerance {
                let e = self.edge_index().get(&key(a, b)).copied().ok_or("cut: a side without an edge")?;
                let [ea, _] = self.edges[e];
                return Ok(vec![self.insert_vertex_in_edge(e, if ea == a { t } else { 1.0 - t })?.items[0]]);
            }
        }
        let weights = self.weights_at(f, &point).ok_or("cut: the point is not in its polygon")?;
        self.mesh.positions.push(point);
        let v = self.mesh.positions.len() as u32 - 1;
        let count = self.mesh.polygons.len();
        let mut maps = Vec::new();
        for map in self.mesh.maps_mut() {
            let Some(face) = map.faces.get(f).filter(|_| map.faces.len() == count).cloned() else {
                maps.push(None);
                continue;
            };
            let at = face.iter().zip(&weights).fold([0.0f32; 2], |s, (&m, &w)| [s[0] + map.coords[m as usize][0] * w, s[1] + map.coords[m as usize][1] * w]);
            map.coords.push(at);
            maps.push(Some(map.coords.len() as u32 - 1));
        }
        inner.insert(v, maps);
        let positions = &self.mesh.positions;
        let corner = *p.iter().min_by(|&&a, &&b| dist(positions[a as usize]).total_cmp(&dist(positions[b as usize]))).unwrap();
        self.edges.push([corner, v]);
        Ok(vec![v, corner])
    }

    /// Splits polygon `f` along `path`: its first and last are corners of `f`, those between new
    /// vertices inside it (with their map vertices in `inner`). The corners from the first round
    /// to the last, then the inside ones back, become a new polygon at the end (starting at the
    /// first inside one, if any); `f` keeps its other corners in order, the inside ones after the
    /// first.
    fn split_path(&mut self, f: usize, path: &[u32], inner: &HashMap<u32, Vec<Option<u32>>>) {
        let p = self.mesh.polygons[f].clone();
        let n = p.len();
        let (Some(s), Some(e)) = (p.iter().position(|&v| v == path[0]), p.iter().position(|&v| v == path[path.len() - 1])) else { return };
        if s == e {
            return;
        }
        let between = &path[1..path.len() - 1];
        // As (corner of f, or inside vertex) items.
        #[derive(Clone, Copy)]
        enum Item {
            Corner(usize),
            Inside(u32),
        }
        let mut new: Vec<Item> = Vec::new();
        let mut k = s;
        loop {
            new.push(Item::Corner(k));
            if k == e {
                break;
            }
            k = (k + 1) % n;
        }
        new.extend(between.iter().rev().map(|&v| Item::Inside(v)));
        if !between.is_empty() {
            new.rotate_right(1);
        }
        let mut kept: Vec<Item> = Vec::new();
        let inside_new: HashSet<usize> =
            new.iter().filter_map(|i| if let Item::Corner(k) = i { Some(*k) } else { None }).filter(|&k| k != s && k != e).collect();
        for k in 0..n {
            if inside_new.contains(&k) {
                continue;
            }
            kept.push(Item::Corner(k));
            if k == s {
                kept.extend(between.iter().map(|&v| Item::Inside(v)));
            }
        }
        let corner = |i: &Item| match *i {
            Item::Corner(k) => p[k],
            Item::Inside(v) => v,
        };
        let count = self.mesh.polygons.len();
        for (c, map) in self.mesh.maps_mut().enumerate() {
            if map.faces.len() != count {
                continue;
            }
            let face = map.faces[f].clone();
            let m = |i: &Item| match *i {
                Item::Corner(k) => face[k],
                Item::Inside(v) => inner.get(&v).and_then(|ms| ms.get(c).copied().flatten()).unwrap_or(0),
            };
            map.faces[f] = kept.iter().map(m).collect();
            map.faces.push(new.iter().map(m).collect());
        }
        self.mesh.polygons[f] = kept.iter().map(corner).collect();
        self.mesh.polygons.push(new.iter().map(corner).collect());
        let mesh = &mut self.mesh;
        if !mesh.materials.is_empty() {
            let id = mesh.material(f);
            mesh.materials.push(id);
        }
        if !mesh.smoothing.is_empty() {
            let group = mesh.smoothing.get(f).copied().unwrap_or(0);
            mesh.smoothing.push(group);
        }
        if !mesh.diagonals.is_empty() {
            mesh.diagonals[f].clear();
            mesh.diagonals.push(Vec::new());
        }
    }

    /// Chamfer at edge level, Quad (Max 2027's default) with one segment, on edges whose ends no
    /// other chosen edge shares (poly-ops: chamfer-edge-cube-quad). For each chosen edge `a → b`
    /// (as its left polygon runs it; the right polygon runs it back):
    ///
    /// - its ends, in vertex order, each get a middle point, then a point `amount` along each other
    ///   edge there, in the order of a walk round the vertex from its lowest-numbered polygon,
    ///   leaving each polygon by its side out of the corner; the middle sits half way between the
    ///   points on the left and right polygons;
    /// - each polygon at an end trades the corner for the point on its side in (unless chamfered),
    ///   the middle (when it is the only polygon there off the chamfer), and the point on its side
    ///   out (unless chamfered);
    /// - at an end with more than three edges, a fan of triangles `p_i, middle, p_i+1` closes the
    ///   gap between the points, each with the material of the polygon it borders;
    /// - then two quads across the edge, `l(b), l(a), m(a), m(b)` with the left polygon's material
    ///   and `r(a), r(b), m(b), m(a)` with the right's;
    /// - the end vertices go (the others are numbered down), the edges are numbered again by
    ///   walking the polygons, and the smoothing groups are worked out again (30°).
    pub fn chamfer_edges_quad(&mut self, chosen: &[bool], amount: f32) -> Result<Selection, String> {
        let picked: Vec<usize> = (0..self.edges.len()).filter(|&e| chosen.get(e).copied().unwrap_or(false)).collect();
        let edge_faces = self.edge_faces();
        let mut ends: Vec<u32> = Vec::new();
        let ridges: HashSet<(u32, u32)> = picked.iter().map(|&e| key(self.edges[e][0], self.edges[e][1])).collect();
        let polygons = self.mesh.polygons.clone();
        let corner = |f: usize, v: u32| polygons[f].iter().position(|&x| x == v);
        // Each chosen edge as (a, b, left, right).
        let mut sides: Vec<(u32, u32, usize, usize)> = Vec::new();
        for &e in &picked {
            let [x, y] = self.edges[e];
            let beside = edge_faces.get(&key(x, y)).filter(|fs| fs.len() == 2).ok_or("chamfering an edge on an open border is not done yet")?;
            let runs = |f: usize, a: u32, b: u32| corner(f, a).is_some_and(|k| polygons[f][(k + 1) % polygons[f].len()] == b);
            let (left, right) = if runs(beside[0], x, y) { (beside[0], beside[1]) } else { (beside[1], beside[0]) };
            let (a, b) = if runs(left, x, y) { (x, y) } else { (y, x) };
            sides.push((a, b, left, right));
            ends.extend([a, b]);
        }
        ends.sort_unstable();
        if ends.windows(2).any(|w| w[0] == w[1]) {
            return Err("chamfering edges that meet at a vertex is not done yet".into());
        }
        let side_of: HashMap<u32, usize> = sides.iter().enumerate().flat_map(|(i, s)| [(s.0, i), (s.1, i)]).collect();
        let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
        for (f, p) in polygons.iter().enumerate() {
            for &v in p {
                around.entry(v).or_default().push(f);
            }
        }
        let positions = self.mesh.positions.clone();
        // Per end: its middle, its points (by the other vertex) in walk order.
        let mut middle: HashMap<u32, u32> = HashMap::new();
        let mut point: HashMap<(u32, u32), u32> = HashMap::new();
        let mut point_t: HashMap<(u32, u32), f32> = HashMap::new();
        let mut walk: HashMap<u32, Vec<(u32, usize)>> = HashMap::new();
        for &v in &ends {
            self.mesh.positions.push([0.0; 3]);
            middle.insert(v, self.mesh.positions.len() as u32 - 1);
            let start = around[&v][0];
            let mut f = start;
            let mut order: Vec<(u32, usize)> = Vec::new();
            for _ in 0..=polygons.len() {
                let p = &polygons[f];
                let k = corner(f, v).ok_or("a polygon lost its corner")?;
                let next = p[(k + 1) % p.len()];
                if !ridges.contains(&key(v, next)) {
                    let pv = positions[v as usize];
                    let po = positions[next as usize];
                    let length = (0..3).map(|c| (po[c] - pv[c]).powi(2)).sum::<f32>().sqrt();
                    let t = if length > 0.0 { (amount / length).min(1.0) } else { 0.0 };
                    self.mesh.positions.push([0, 1, 2].map(|c| pv[c] + (po[c] - pv[c]) * t));
                    point.insert((v, next), self.mesh.positions.len() as u32 - 1);
                    point_t.insert((v, next), t);
                    order.push((next, f));
                }
                f = *edge_faces.get(&key(v, next)).and_then(|fs| fs.iter().find(|&&g| g != f)).ok_or("chamfering at an open border is not done yet")?;
                if f == start {
                    break;
                }
            }
            walk.insert(v, order);
        }
        // The point on polygon f's other side at end v.
        let other_side = |f: usize, v: u32| -> Option<u32> {
            let p = &polygons[f];
            let k = corner(f, v)?;
            let (prev, next) = (p[(k + p.len() - 1) % p.len()], p[(k + 1) % p.len()]);
            let o = if ridges.contains(&key(prev, v)) { next } else { prev };
            point.get(&(v, o)).copied()
        };
        for &(a, b, left, right) in &sides {
            for v in [a, b] {
                let (Some(l), Some(r)) = (other_side(left, v), other_side(right, v)) else { return Err("chamfer: a side without its point".into()) };
                let (pl, pr) = (self.mesh.positions[l as usize], self.mesh.positions[r as usize]);
                self.mesh.positions[middle[&v] as usize] = [0, 1, 2].map(|c| (pl[c] + pr[c]) / 2.0);
            }
        }
        let is_end = |v: u32| side_of.contains_key(&v);
        // Corners in terms of where they come from, so the map can follow: a corner kept (by its
        // place in the polygon), a point (end, other vertex) or a middle; each read in polygon
        // `from`'s map.
        #[derive(Clone, Copy)]
        enum Corner {
            Kept(usize),
            Point(u32, u32),
            Middle(u32),
        }
        let mut rewritten: Vec<(usize, Vec<Corner>)> = Vec::new();
        for (f, p) in polygons.iter().enumerate() {
            if !p.iter().any(|&v| is_end(v)) {
                continue;
            }
            let n = p.len();
            let mut out: Vec<Corner> = Vec::new();
            for k in 0..n {
                let (prev, v, next) = (p[(k + n - 1) % n], p[k], p[(k + 1) % n]);
                if !is_end(v) {
                    out.push(Corner::Kept(k));
                    continue;
                }
                let (_, _, left, right) = sides[side_of[&v]];
                if !ridges.contains(&key(prev, v)) {
                    out.push(Corner::Point(v, prev));
                }
                if f != left && f != right && around[&v].len() == 3 {
                    out.push(Corner::Middle(v));
                }
                if !ridges.contains(&key(v, next)) {
                    out.push(Corner::Point(v, next));
                }
            }
            rewritten.push((f, out));
        }
        // The new polygons: per edge, the fans at its ends, then its two quads; with the polygon
        // whose material and map they take.
        let other_vertex = |f: usize, v: u32| -> u32 {
            let p = &polygons[f];
            let k = corner(f, v).unwrap_or(0);
            let (prev, next) = (p[(k + p.len() - 1) % p.len()], p[(k + 1) % p.len()]);
            if ridges.contains(&key(prev, v)) { next } else { prev }
        };
        let mut made: Vec<(usize, Vec<Corner>)> = Vec::new();
        for &(a, b, left, right) in &sides {
            for v in [a, b] {
                if around[&v].len() <= 3 {
                    continue;
                }
                let order = &walk[&v];
                let count = order.len();
                let across = [other_vertex(left, v), other_vertex(right, v)];
                for i in 0..count {
                    let (o1, f1) = order[i];
                    let (o2, _) = order[(i + 1) % count];
                    // The pair across the chamfer is not filled.
                    if across.contains(&o1) && across.contains(&o2) {
                        continue;
                    }
                    // The polygon between them: where o1's side comes in and o2's goes out.
                    let between = around[&v]
                        .iter()
                        .copied()
                        .find(|&g| {
                            let q = &polygons[g];
                            let Some(k) = corner(g, v) else { return false };
                            q[(k + q.len() - 1) % q.len()] == o1 && q[(k + 1) % q.len()] == o2
                        })
                        .unwrap_or(f1);
                    made.push((between, vec![Corner::Point(v, o1), Corner::Middle(v), Corner::Point(v, o2)]));
                }
            }
            let (la, lb) = (other_vertex(left, a), other_vertex(left, b));
            let (ra, rb) = (other_vertex(right, a), other_vertex(right, b));
            made.push((left, vec![Corner::Point(b, lb), Corner::Point(a, la), Corner::Middle(a), Corner::Middle(b)]));
            made.push((right, vec![Corner::Point(a, ra), Corner::Point(b, rb), Corner::Middle(b), Corner::Middle(a)]));
        }
        let vertex = |c: &Corner, f: usize| match *c {
            Corner::Kept(k) => polygons[f][k],
            Corner::Point(v, o) => point[&(v, o)],
            Corner::Middle(v) => middle[&v],
        };
        // Map vertices: a point's per pair of map vertices along its side, point by point in walk
        // order, the polygon its side runs into first; a middle takes the polygon's own map vertex
        // of the end.
        let count = polygons.len();
        let mut point_maps: Vec<HashMap<(usize, u32, u32), u32>> = Vec::new();
        for map in self.mesh.maps_mut() {
            let mut made_here: HashMap<(usize, u32, u32), u32> = HashMap::new();
            if map.faces.len() == count {
                let mut by_pair: HashMap<(u32, u32), u32> = HashMap::new();
                for &v in &ends {
                    for &(o, _) in &walk[&v] {
                        let mut beside = edge_faces.get(&key(v, o)).cloned().unwrap_or_default();
                        let runs_in = |f: usize| corner(f, o).is_some_and(|k| polygons[f][(k + 1) % polygons[f].len()] == v);
                        beside.sort_by_key(|&f| !runs_in(f));
                        for f in beside {
                            let (Some(kv), Some(ko)) = (corner(f, v), corner(f, o)) else { continue };
                            let (mv, mo) = (map.faces[f][kv], map.faces[f][ko]);
                            let id = *by_pair.entry((mv, mo)).or_insert_with(|| {
                                let t = point_t[&(v, o)];
                                let (p, q) = (map.coords[mv as usize], map.coords[mo as usize]);
                                map.coords.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
                                map.coords.len() as u32 - 1
                            });
                            made_here.insert((f, v, o), id);
                        }
                    }
                }
            }
            point_maps.push(made_here);
        }
        let old_maps: Vec<Vec<Vec<u32>>> = self.mesh.maps().map(|m| m.faces.clone()).collect();
        let map_of = |c: usize, x: &Corner, f: usize| -> u32 {
            let face = old_maps[c].get(f);
            match *x {
                Corner::Kept(k) => face.and_then(|m| m.get(k)).copied().unwrap_or(0),
                Corner::Point(v, o) => point_maps[c].get(&(f, v, o)).copied().unwrap_or(0),
                Corner::Middle(v) => corner(f, v).and_then(|k| face.and_then(|m| m.get(k))).copied().unwrap_or(0),
            }
        };
        for (f, corners) in &rewritten {
            let f = *f;
            for (c, map) in self.mesh.maps_mut().enumerate() {
                if map.faces.len() == count {
                    map.faces[f] = corners.iter().map(|x| map_of(c, x, f)).collect();
                }
            }
            self.mesh.polygons[f] = corners.iter().map(|x| vertex(x, f)).collect();
            if let Some(d) = self.mesh.diagonals.get_mut(f) {
                d.clear();
            }
        }
        for (from, corners) in made {
            let id = self.mesh.material(from);
            if !self.mesh.materials.is_empty() {
                self.mesh.materials.push(id);
            }
            if !self.mesh.smoothing.is_empty() {
                self.mesh.smoothing.push(0);
            }
            if !self.mesh.diagonals.is_empty() {
                self.mesh.diagonals.push(Vec::new());
            }
            for (c, map) in self.mesh.maps_mut().enumerate() {
                if map.faces.len() >= count {
                    map.faces.push(corners.iter().map(|x| map_of(c, x, from)).collect());
                }
            }
            self.mesh.polygons.push(corners.iter().map(|x| vertex(x, from)).collect());
        }
        drop_unused(&mut self.mesh);
        drop_unused_map_vertices(&mut self.mesh);
        self.edges = walk_edges(&self.mesh.polygons);
        self.resmooth(30f32.to_radians());
        Ok(Selection { level: Level::Edge, items: Vec::new() })
    }

    /// Smart Extrude (Max 2021+; Shift+Move on polygons): the chosen polygons move `height` along
    /// their average normal, the sides between closed. When what that sweeps touches nothing
    /// else, it is the plain extrude, numbered as Max numbers an extrude. When it does (a wall on
    /// an existing face, the cap reaching another surface, the sweep entering another part of
    /// the mesh), the swept prism is cut from the mesh going in, and joined to it going out, as a
    /// Boolean on a closed mesh: carving through leaves a hole, and walls on faces cancel. The
    /// moved polygons are left selected (none where a carve took them away). Not checked against
    /// Max, which offers no script call to record it by.
    pub fn smart_extrude(&mut self, chosen: &[bool], height: f32) -> Result<Selection, String> {
        let count = self.mesh.polygons.len();
        let picked: Vec<usize> = (0..count).filter(|&f| chosen.get(f).copied().unwrap_or(false)).collect();
        if picked.is_empty() {
            return Err("smartExtrude: no polygons chosen".into());
        }
        let n = unit(picked.iter().fold([0.0f32; 3], |s, &f| {
            let m = newell(&self.mesh.positions, &self.mesh.polygons[f]);
            [s[0] + m[0], s[1] + m[1], s[2] + m[2]]
        }));
        let d = n.map(|c| c * height);
        if height == 0.0 {
            return Ok(Selection { level: Level::Face, items: picked.iter().map(|&f| f as u32).collect() });
        }
        // The plain extrude, the cap moved straight.
        let mut plain = self.clone();
        let cap = plain.extrude_faces(chosen, Spread::Group, 0.0);
        let mut moved: HashSet<u32> = HashSet::new();
        for &f in &cap.items {
            for &v in &plain.mesh.polygons[f as usize] {
                if moved.insert(v) {
                    let p = &mut plain.mesh.positions[v as usize];
                    *p = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                }
            }
        }
        let walls: Vec<usize> = (count..plain.mesh.polygons.len()).collect();
        let new_faces: Vec<usize> = cap.items.iter().map(|&f| f as usize).chain(walls.iter().copied()).collect();
        if !touches(&plain, &new_faces) {
            *self = plain;
            return Ok(cap);
        }
        // A Boolean needs to know inside from outside, so an open mesh keeps the plain extrude; so
        // does a selection with a polygon facing against the push, whose swept prism would cross
        // itself.
        let facing = picked.iter().all(|&f| {
            let m = unit(newell(&self.mesh.positions, &self.mesh.polygons[f]));
            (0..3).map(|c| m[c] * n[c]).sum::<f32>() > 1e-3
        });
        if !crate::boolean::is_closed(&self.mesh) || !facing {
            *self = plain;
            return Ok(cap);
        }
        // The swept prism: the polygons where they were, the walls and the cap, facing out of it.
        let inward = height < 0.0;
        let mut polygons: Vec<Vec<u32>> = Vec::new();
        let mut faces_of: Vec<(bool, usize, bool)> = Vec::new(); // (from self, polygon, reversed)
        for &f in &picked {
            polygons.push(self.mesh.polygons[f].clone());
            faces_of.push((true, f, !inward));
        }
        let first_cap = polygons.len();
        for &f in &cap.items {
            polygons.push(plain.mesh.polygons[f as usize].clone());
            faces_of.push((false, f as usize, inward));
        }
        let caps = first_cap..polygons.len();
        for &f in &walls {
            polygons.push(plain.mesh.polygons[f].clone());
            faces_of.push((false, f, inward));
        }
        for (p, &(_, _, reversed)) in polygons.iter_mut().zip(&faces_of) {
            if reversed {
                p.reverse();
            }
        }
        // The prism's own copies of the polygons' vertices, where they were (the extrude moved the ones inside the selection
        // with the cap). On the mesh's own polygons exactly: polystrata-3d could not carve that, so they stood 1e-4 of the
        // model back from it until Manifold replaced it (2026-12-13), which can.
        let mut positions = plain.mesh.positions.clone();
        let mut copy: HashMap<u32, u32> = HashMap::new();
        for &f in &picked {
            for &v in &self.mesh.polygons[f] {
                copy.entry(v).or_insert_with(|| {
                    let q = self.mesh.positions[v as usize];
                    positions.push(q);
                    positions.len() as u32 - 1
                });
            }
        }
        for (i, p) in polygons.iter_mut().enumerate() {
            // The cap keeps its moved vertices (those inside the selection keep their numbers there);
            // the top and the walls' near ends take the copies.
            if !caps.contains(&i) {
                for v in p.iter_mut() {
                    if let Some(&c) = copy.get(v) {
                        *v = c;
                    }
                }
            }
        }
        let mut prism = crate::Mesh::new(positions, polygons);
        let pick_face =
            |map_self: Option<&crate::MapChannel>, map_plain: Option<&crate::MapChannel>, (from_self, f, reversed): (bool, usize, bool)| -> Vec<u32> {
                let face = if from_self { map_self.and_then(|m| m.faces.get(f)) } else { map_plain.and_then(|m| m.faces.get(f)) };
                let mut face = face.cloned().unwrap_or_default();
                if reversed {
                    face.reverse();
                }
                face
            };
        if let Some(map) = plain.mesh.uvs.as_ref() {
            let faces = faces_of.iter().map(|&x| pick_face(self.mesh.uvs.as_ref(), Some(map), x)).collect();
            prism.uvs = Some(crate::MapChannel { coords: map.coords.clone(), faces });
        }
        prism.channels = plain
            .mesh
            .channels
            .iter()
            .map(|(number, map)| {
                let own = self.mesh.channels.iter().find(|(m, _)| m == number).map(|(_, c)| c);
                (*number, crate::MapChannel { coords: map.coords.clone(), faces: faces_of.iter().map(|&x| pick_face(own, Some(map), x)).collect() })
            })
            .collect();
        if !plain.mesh.materials.is_empty() {
            prism.materials = faces_of.iter().map(|&(from_self, f, _)| if from_self { self.mesh.material(f) } else { plain.mesh.material(f) }).collect();
        }
        if !plain.mesh.smoothing.is_empty() {
            prism.smoothing = faces_of.iter().map(|&(from_self, f, _)| if from_self { self.mesh.smoothing[f] } else { plain.mesh.smoothing[f] }).collect();
        }
        let operation = if inward { crate::boolean::Operation::Subtract } else { crate::boolean::Operation::Union };
        // A Boolean that fails, or comes back open or empty (a prism crossing itself, from polygons
        // facing too far apart), is not used: the plain extrude stands.
        let Ok((mesh, sources)) = crate::boolean::boolean(&self.mesh, &prism, operation) else {
            *self = plain;
            return Ok(cap);
        };
        if mesh.polygons.is_empty() || !crate::boolean::is_closed(&mesh) {
            *self = plain;
            return Ok(cap);
        }
        let selected: Vec<u32> =
            sources.iter().enumerate().filter(|(_, s)| matches!(s, crate::boolean::Source::B(i) if caps.contains(i))).map(|(f, _)| f as u32).collect();
        self.mesh = mesh;
        self.edges = walk_edges(&self.mesh.polygons);
        Ok(Selection { level: Level::Face, items: selected })
    }

    /// Copies polygon `f`'s attributes other than its corners (material id, smoothing groups, no
    /// diagonals) to a new polygon at the end, with the given corners (positions in polygon `f`).
    fn push_part(&mut self, f: usize, corners: &[usize]) {
        let mesh = &mut self.mesh;
        let polygon: Vec<u32> = corners.iter().map(|&k| mesh.polygons[f][k]).collect();
        mesh.polygons.push(polygon);
        for map in mesh.maps_mut() {
            let face: Vec<u32> = corners.iter().map(|&k| map.faces.get(f).and_then(|u| u.get(k)).copied().unwrap_or(0)).collect();
            map.faces.push(face);
        }
        if !mesh.materials.is_empty() {
            let id = mesh.material(f);
            mesh.materials.push(id);
        }
        if !mesh.smoothing.is_empty() {
            let group = mesh.smoothing.get(f).copied().unwrap_or(0);
            mesh.smoothing.push(group);
        }
        if !mesh.diagonals.is_empty() {
            mesh.diagonals.push(Vec::new());
        }
    }

    /// Keeps only the given corners of polygon `f`, in the given order; its triangulation is redone.
    fn keep_corners(&mut self, f: usize, corners: &[usize]) {
        let mesh = &mut self.mesh;
        let polygon: Vec<u32> = corners.iter().map(|&k| mesh.polygons[f][k]).collect();
        for map in mesh.maps_mut() {
            if let Some(face) = map.faces.get_mut(f) {
                let old = face.clone();
                *face = corners.iter().map(|&k| old.get(k).copied().unwrap_or(0)).collect();
            }
        }
        mesh.polygons[f] = polygon;
        if let Some(d) = mesh.diagonals.get_mut(f) {
            d.clear();
        }
    }

    /// Clone edge (shift-dragging border edges): each chosen edge with a polygon on one side only
    /// gets a copy, joined to it by a new quad. Probed on a 4 by 4 Plane under Edit Poly:
    ///
    /// - the copied vertices are appended in the order of the vertices they copy;
    /// - one quad per edge, in the order of the edges: where the polygon beside it runs `x` to `y`,
    ///   the quad is `y, x, x', y'`, so it faces the same way;
    /// - the new edges follow: first one from each copied vertex to its copy, in vertex order
    ///   (from the copy when no quad has the original second), then each quad's `x'` to `y'`.
    ///
    /// The new polygons take the material id of the polygon beside them and no smoothing group, and
    /// UVs copied from its corners, each map vertex once. The copies are left selected.
    /// Clone at polygon level: copies of the chosen polygons, appended, on vertices of their own appended in the
    /// order the copies meet them, with their materials, smoothing and maps; their edges walked after the rest.
    /// The copies are left selected (ep-ops-2027's CloneFace).
    pub fn clone_faces(&mut self, chosen: &[bool]) -> Selection {
        let picked: Vec<usize> = (0..self.mesh.polygons.len()).filter(|&f| chosen.get(f).copied().unwrap_or(false)).collect();
        let first_face = self.mesh.polygons.len();
        let mut new_of: HashMap<u32, u32> = HashMap::new();
        let mut made: Vec<Vec<u32>> = Vec::with_capacity(picked.len());
        for &f in &picked {
            let polygon: Vec<u32> = self.mesh.polygons[f]
                .iter()
                .map(|&v| {
                    *new_of.entry(v).or_insert_with(|| {
                        self.mesh.positions.push(self.mesh.positions[v as usize]);
                        self.mesh.positions.len() as u32 - 1
                    })
                })
                .collect();
            made.push(polygon);
        }
        let had_materials = !self.mesh.materials.is_empty();
        for (&f, polygon) in picked.iter().zip(&made) {
            if had_materials {
                let id = self.mesh.material(f);
                self.mesh.materials.push(id);
            }
            if !self.mesh.smoothing.is_empty() {
                let groups = self.mesh.smoothing.get(f).copied().unwrap_or(0);
                self.mesh.smoothing.push(groups);
            }
            if !self.mesh.diagonals.is_empty() {
                let d = self.mesh.diagonals.get(f).cloned().unwrap_or_default();
                self.mesh.diagonals.push(d);
            }
            self.mesh.polygons.push(polygon.clone());
        }
        for map in self.mesh.maps_mut() {
            if map.faces.len() != first_face {
                continue;
            }
            let mut new_of: HashMap<u32, u32> = HashMap::new();
            for &f in &picked {
                let face: Vec<u32> = map.faces[f]
                    .iter()
                    .map(|&m| {
                        *new_of.entry(m).or_insert_with(|| {
                            map.coords.push(map.coords[m as usize]);
                            map.coords.len() as u32 - 1
                        })
                    })
                    .collect();
                map.faces.push(face);
            }
        }
        for [a, b] in walk_edges(&made) {
            self.edges.push([a, b]);
        }
        Selection { level: Level::Face, items: (first_face..self.mesh.polygons.len()).map(|f| f as u32).collect() }
    }

    /// Clone at vertex level: a loose copy of each chosen vertex, appended and left selected (ep-ops-2027's
    /// CloneVertex).
    pub fn clone_vertices(&mut self, chosen: &[bool]) -> Selection {
        let first = self.mesh.positions.len();
        for v in 0..first {
            if chosen.get(v).copied().unwrap_or(false) {
                self.mesh.positions.push(self.mesh.positions[v]);
            }
        }
        Selection { level: Level::Vertex, items: (first..self.mesh.positions.len()).map(|v| v as u32).collect() }
    }

    pub fn clone_edges(&mut self, chosen: &[bool]) -> Selection {
        // Each edge's uses: (polygon, from, to, corner of `from`).
        type Use = (usize, u32, u32, usize);
        let mut uses: HashMap<(u32, u32), Vec<Use>> = HashMap::new();
        for (f, p) in self.mesh.polygons.iter().enumerate() {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                uses.entry(key(a, b)).or_default().push((f, a, b, k));
            }
        }
        let open: Vec<Use> = self
            .edges
            .iter()
            .zip(chosen)
            .filter(|(_, on)| **on)
            .filter_map(|(&[a, b], _)| match uses.get(&key(a, b)).map(Vec::as_slice) {
                Some([one]) => Some(*one),
                _ => None,
            })
            .collect();
        if open.is_empty() {
            return Selection { level: Level::Edge, items: Vec::new() };
        }
        let mesh = &mut self.mesh;
        let mut originals: Vec<u32> = open.iter().flat_map(|&(_, x, y, _)| [x, y]).collect();
        originals.sort_unstable();
        originals.dedup();
        let copy: HashMap<u32, u32> = originals
            .iter()
            .map(|&v| {
                let p = mesh.positions[v as usize];
                mesh.positions.push(p);
                (v, mesh.positions.len() as u32 - 1)
            })
            .collect();
        let mut quads = Vec::with_capacity(open.len());
        // A map vertex is copied once, however many quads use it (edit-poly: cloned-plane).
        let mut map_copies: Vec<HashMap<u32, u32>> = vec![HashMap::new(); mesh.maps().count()];
        for &(f, x, y, k) in &open {
            let quad = vec![y, x, copy[&x], copy[&y]];
            for (map, copied) in mesh.maps_mut().zip(map_copies.iter_mut()) {
                let face = map.faces.get(f).cloned().unwrap_or_default();
                let (ux, uy) = (face.get(k).copied().unwrap_or(0), face.get((k + 1) % face.len().max(1)).copied().unwrap_or(0));
                let mut copy_of = |m: u32| {
                    *copied.entry(m).or_insert_with(|| {
                        map.coords.push(map.coords.get(m as usize).copied().unwrap_or_default());
                        map.coords.len() as u32 - 1
                    })
                };
                let (cx, cy) = (copy_of(ux), copy_of(uy));
                map.faces.push(vec![uy, ux, cx, cy]);
            }
            if !mesh.materials.is_empty() {
                let id = mesh.material(f);
                mesh.materials.push(id);
            }
            if !mesh.smoothing.is_empty() {
                mesh.smoothing.push(0);
            }
            if !mesh.diagonals.is_empty() {
                mesh.diagonals.push(Vec::new());
            }
            quads.push(quad.clone());
            mesh.polygons.push(quad);
        }
        for &v in &originals {
            let second = quads.iter().any(|q| q[1] == v);
            self.edges.push(if second { [v, copy[&v]] } else { [copy[&v], v] });
        }
        let first_copy = self.edges.len();
        for q in &quads {
            self.edges.push([q[2], q[3]]);
        }
        Selection { level: Level::Edge, items: (first_copy as u32..self.edges.len() as u32).collect() }
    }

    /// The chosen polygons in clusters of neighbours (sharing an edge), each sorted, ordered by
    /// their first polygon. With `alone`, every polygon is its own cluster.
    fn clusters(&self, faces: &[bool], alone: bool) -> Vec<Vec<usize>> {
        let chosen: Vec<usize> = (0..self.mesh.polygons.len()).filter(|&f| faces.get(f).copied().unwrap_or(false)).collect();
        if alone {
            return chosen.into_iter().map(|f| vec![f]).collect();
        }
        let mut parent: HashMap<usize, usize> = chosen.iter().map(|&f| (f, f)).collect();
        fn root(parent: &mut HashMap<usize, usize>, mut f: usize) -> usize {
            while parent[&f] != f {
                let up = parent[&parent[&f]];
                parent.insert(f, up);
                f = up;
            }
            f
        }
        for (_, beside) in self.edge_faces() {
            let inside: Vec<usize> = beside.into_iter().filter(|f| parent.contains_key(f)).collect();
            for pair in inside.windows(2) {
                let (x, y) = (root(&mut parent, pair[0]), root(&mut parent, pair[1]));
                parent.insert(x.max(y), x.min(y));
            }
        }
        let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
        for &f in &chosen {
            let r = root(&mut parent, f);
            groups.entry(r).or_default().push(f);
        }
        let mut out: Vec<Vec<usize>> = groups.into_values().collect();
        out.sort_by_key(|c| c[0]);
        out
    }

    /// One polygon's corners as a loop of steps, from its first corner.
    fn corner_walk(&self, f: usize) -> Vec<Step> {
        let index = self.edge_index();
        let p = &self.mesh.polygons[f];
        (0..p.len())
            .map(|k| {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                Step { a, b, face: f, edge: index.get(&key(a, b)).copied().unwrap_or(usize::MAX) }
            })
            .collect()
    }

    /// The border of a cluster as loops of steps, each loop starting at its lowest-numbered edge
    /// and running the way the cluster's polygons run; loops in the order of their first edges.
    fn border(&self, cluster: &[usize]) -> Vec<Vec<Step>> {
        let inside: HashSet<usize> = cluster.iter().copied().collect();
        let edge_faces = self.edge_faces();
        let index = self.edge_index();
        let mut steps: Vec<Step> = Vec::new();
        for &f in cluster {
            let p = &self.mesh.polygons[f];
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                let beside = edge_faces.get(&key(a, b)).map_or(0, |fs| fs.iter().filter(|g| inside.contains(g)).count());
                if beside == 1 {
                    steps.push(Step { a, b, face: f, edge: index.get(&key(a, b)).copied().unwrap_or(usize::MAX) });
                }
            }
        }
        let mut from: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, s) in steps.iter().enumerate() {
            from.entry(s.a).or_default().push(i);
        }
        let mut used = vec![false; steps.len()];
        let mut loops = Vec::new();
        while let Some(start) = (0..steps.len()).filter(|&i| !used[i]).min_by_key(|&i| steps[i].edge) {
            let mut walk = Vec::new();
            let mut at = start;
            loop {
                used[at] = true;
                walk.push(steps[at]);
                let next = from.get(&steps[at].b).and_then(|list| list.iter().copied().find(|&i| !used[i]));
                match next {
                    Some(n) => at = n,
                    None => break,
                }
            }
            loops.push(walk);
        }
        loops
    }

    /// Extrude at polygon level: each cluster lifted `height` and joined to the mesh by a quad per
    /// border edge. Max's numbering (poly-ops: extrude-sheet, extrude-two, extrude-group):
    ///
    /// - each border vertex gets a copy, in the order of a walk round the border that starts at
    ///   its lowest-numbered edge and runs the way the cluster's polygons do; the cluster's
    ///   polygons take the copies, and vertices inside the cluster stay (and move);
    /// - one quad per step `a → b` of the walk, `a, b, b', a'`, with the material id of the
    ///   cluster's polygon there and no smoothing group;
    /// - the edges inside the cluster keep their numbers with the copies for vertices, the border
    ///   edges stay with the quads (running the quad's way), and new edges follow: the copied loop
    ///   `a' → b'` step by step, then `a → a'` for each vertex of the walk;
    /// - each map vertex of a cluster polygon at a border vertex gets a copy, vertex by vertex in
    ///   the walk's order and polygon by polygon; the quads take the original's and the copy's;
    /// - clusters one after another, in the order of their first polygons. The polygons stay
    ///   selected.
    pub fn extrude_faces(&mut self, faces: &[bool], spread: Spread, height: f32) -> Selection {
        self.bevel_faces(faces, spread, height, 0.0)
    }

    /// Bevel: Extrude, and the lifted border moved `outline` outward across the polygons (inward
    /// when negative), as Inset moves it.
    pub fn bevel_faces(&mut self, faces: &[bool], spread: Spread, height: f32, outline: f32) -> Selection {
        let clusters = self.clusters(faces, spread == Spread::ByPolygon);
        for cluster in clusters {
            let lift = self.lift(&cluster, spread, height);
            let (loops, copies) = self.open(&cluster, spread == Spread::ByPolygon);
            let inset = self.inset_offsets(&loops, -outline);
            self.apply_moves(&copies, &lift, &inset);
        }
        Selection::of(Level::Face, faces)
    }

    /// Inset: each cluster (or polygon, `by_polygon`) gets a border of quads `amount` wide inside
    /// it, numbered as Extrude numbers its sides; the border's new vertices sit `amount` in from
    /// every border edge, across the polygons. Its UVs are copies of the corners', not moved.
    pub fn inset_faces(&mut self, faces: &[bool], by_polygon: bool, amount: f32) -> Selection {
        for cluster in self.clusters(faces, by_polygon) {
            let (loops, copies) = self.open(&cluster, by_polygon);
            let inset = self.inset_offsets(&loops, amount);
            self.apply_moves(&copies, &HashMap::new(), &inset);
        }
        Selection::of(Level::Face, faces)
    }

    /// Outline: each cluster's border vertices moved `amount` outward across its polygons (inward
    /// when negative); nothing is added.
    pub fn outline_faces(&mut self, faces: &[bool], amount: f32) -> Selection {
        for cluster in self.clusters(faces, false) {
            let loops = self.border(&cluster);
            let offsets = self.inset_offsets(&loops, -amount);
            for (v, d) in offsets {
                let p = &mut self.mesh.positions[v as usize];
                *p = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
            }
        }
        Selection::of(Level::Face, faces)
    }

    /// How far each vertex of a cluster moves to lift it `height`, by the vertex's number before
    /// the cluster is opened.
    fn lift(&self, cluster: &[usize], spread: Spread, height: f32) -> HashMap<u32, [f32; 3]> {
        let positions = &self.mesh.positions;
        let mut out = HashMap::new();
        if height == 0.0 {
            return out;
        }
        match spread {
            Spread::Group | Spread::ByPolygon => {
                let mut n = [0.0f32; 3];
                for &f in cluster {
                    let m = newell(positions, &self.mesh.polygons[f]);
                    n = [n[0] + m[0], n[1] + m[1], n[2] + m[2]];
                }
                let d = unit(n).map(|x| x * height);
                for &f in cluster {
                    for &v in &self.mesh.polygons[f] {
                        out.insert(v, d);
                    }
                }
            }
            Spread::LocalNormal => {
                let mut normals: HashMap<u32, Vec<[f32; 3]>> = HashMap::new();
                for &f in cluster {
                    let n = unit(newell(positions, &self.mesh.polygons[f]));
                    for &v in &self.mesh.polygons[f] {
                        normals.entry(v).or_default().push(n);
                    }
                }
                for (v, ns) in normals {
                    out.insert(v, reach(&ns, height));
                }
            }
        }
        out
    }

    /// How far each vertex of the loops moves to sit `amount` in from both border edges beside
    /// it, across the cluster's polygons, by the vertex's number in the loops.
    fn inset_offsets(&self, loops: &[Vec<Step>], amount: f32) -> HashMap<u32, [f32; 3]> {
        let positions = &self.mesh.positions;
        let mut out = HashMap::new();
        if amount == 0.0 {
            return out;
        }
        let inward = |s: &Step| {
            let n = newell(positions, &self.mesh.polygons[s.face]);
            unit(cross(n, sub(positions[s.b as usize], positions[s.a as usize])))
        };
        for walk in loops {
            let n = walk.len();
            for i in 0..n {
                let (into, from) = (&walk[(i + n - 1) % n], &walk[i]);
                out.insert(from.a, reach(&[inward(into), inward(from)], amount));
            }
        }
        out
    }

    /// Opens a cluster for Extrude, Bevel and Inset: copies its border vertices and their map
    /// vertices, gives the copies to the cluster's polygons and inner edges, and joins the border
    /// to them with a quad per step. Returns the border's loops (in the numbers from before) and
    /// each border vertex's copy.
    ///
    /// By Polygon (`alone`, one polygon) is numbered its own way (poly-ops: extrude-by-polygon):
    /// the walk starts at the polygon's first corner, and its new edges are the vertical ones
    /// first, then the copied loop.
    fn open(&mut self, cluster: &[usize], alone: bool) -> (Vec<Vec<Step>>, HashMap<u32, u32>) {
        let loops = if alone { vec![self.corner_walk(cluster[0])] } else { self.border(cluster) };
        let inside: HashSet<usize> = cluster.iter().copied().collect();
        let edge_faces = self.edge_faces();
        let mesh = &mut self.mesh;
        let mut copies: HashMap<u32, u32> = HashMap::new();
        let mut order: Vec<u32> = Vec::new();
        for s in loops.iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(e) = copies.entry(s.a) {
                mesh.positions.push(mesh.positions[s.a as usize]);
                e.insert(mesh.positions.len() as u32 - 1);
                order.push(s.a);
            }
        }
        let polygons: HashMap<usize, Vec<u32>> = cluster.iter().map(|&f| (f, mesh.polygons[f].clone())).collect();
        let at = |f: usize, v: u32| polygons[&f].iter().position(|&x| x == v);
        for map in mesh.maps_mut() {
            let mut copy: HashMap<u32, u32> = HashMap::new();
            for &v in &order {
                for &f in cluster {
                    let Some(m) = at(f, v).and_then(|k| map.faces.get(f).and_then(|face| face.get(k)).copied()) else { continue };
                    if let std::collections::hash_map::Entry::Vacant(slot) = copy.entry(m) {
                        map.coords.push(map.coords.get(m as usize).copied().unwrap_or_default());
                        slot.insert(map.coords.len() as u32 - 1);
                    }
                }
            }
            let corner = |faces: &[Vec<u32>], f: usize, v: u32| at(f, v).and_then(|k| faces.get(f).and_then(|face| face.get(k)).copied()).unwrap_or(0);
            let quads: Vec<Vec<u32>> = loops
                .iter()
                .flatten()
                .map(|s| {
                    let (ma, mb) = (corner(&map.faces, s.face, s.a), corner(&map.faces, s.face, s.b));
                    vec![ma, mb, copy.get(&mb).copied().unwrap_or(mb), copy.get(&ma).copied().unwrap_or(ma)]
                })
                .collect();
            for &f in cluster {
                let Some(face) = map.faces.get_mut(f) else { continue };
                for (k, m) in face.iter_mut().enumerate() {
                    if polygons[&f].get(k).is_some_and(|v| copies.contains_key(v)) {
                        *m = copy.get(m).copied().unwrap_or(*m);
                    }
                }
            }
            map.faces.extend(quads);
        }
        for &f in cluster {
            for v in &mut mesh.polygons[f] {
                *v = copies.get(v).copied().unwrap_or(*v);
            }
        }
        // Inner edges take the copies; border edges run the way their quads do.
        let steps: HashMap<(u32, u32), Step> = loops.iter().flatten().map(|&s| (key(s.a, s.b), s)).collect();
        for e in &mut self.edges {
            let beside = edge_faces.get(&key(e[0], e[1])).map_or(0, |fs| fs.iter().filter(|f| inside.contains(f)).count());
            if beside >= 2 {
                *e = e.map(|v| copies.get(&v).copied().unwrap_or(v));
            } else if let Some(s) = steps.get(&key(e[0], e[1])) {
                *e = [s.a, s.b];
            }
        }
        for s in loops.iter().flatten() {
            let mesh = &mut self.mesh;
            mesh.polygons.push(vec![s.a, s.b, copies[&s.b], copies[&s.a]]);
            if !mesh.materials.is_empty() {
                let id = mesh.material(s.face);
                mesh.materials.push(id);
            }
            if !mesh.smoothing.is_empty() {
                mesh.smoothing.push(0);
            }
            if !mesh.diagonals.is_empty() {
                mesh.diagonals.push(Vec::new());
            }
        }
        for walk in &loops {
            let ring = walk.iter().map(|s| [copies[&s.a], copies[&s.b]]);
            let verticals = walk.iter().map(|s| [s.a, copies[&s.a]]);
            if alone {
                self.edges.extend(verticals.chain(ring));
            } else {
                self.edges.extend(ring.chain(verticals));
            }
        }
        (loops, copies)
    }

    /// Moves an opened cluster's vertices: `lift` by number before opening (a border vertex's
    /// lift goes to its copy) and `inset` by the border's numbers before, applied to the copies.
    fn apply_moves(&mut self, copies: &HashMap<u32, u32>, lift: &HashMap<u32, [f32; 3]>, inset: &HashMap<u32, [f32; 3]>) {
        let positions = &mut self.mesh.positions;
        let mut add = |v: u32, d: [f32; 3]| {
            let p = &mut positions[v as usize];
            *p = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
        };
        for (&old, &d) in lift {
            add(copies.get(&old).copied().unwrap_or(old), d);
        }
        for (&old, &d) in inset {
            if let Some(&v) = copies.get(&old) {
                add(v, d);
            }
        }
    }
}

/// Removes map vertices no map face uses, renumbering the rest in order, as Max does when it
/// deletes (poly-ops: delete-corner, 54 map vertices become 51).
fn drop_unused_map_vertices(mesh: &mut Mesh) {
    for map in mesh.maps_mut() {
        let mut used = vec![false; map.coords.len()];
        for &i in map.faces.iter().flatten() {
            if let Some(u) = used.get_mut(i as usize) {
                *u = true;
            }
        }
        let mut renumber = vec![u32::MAX; map.coords.len()];
        let mut coords = Vec::with_capacity(map.coords.len());
        for (i, c) in map.coords.iter().enumerate() {
            if used[i] {
                renumber[i] = coords.len() as u32;
                coords.push(*c);
            }
        }
        for i in map.faces.iter_mut().flatten() {
            *i = renumber.get(*i as usize).copied().unwrap_or(0);
        }
        map.coords = coords;
    }
}

/// Whether any of `new_faces` meets another polygon of `poly` other than at their shared corners
/// and sides: crossing it, lying on it, or touching it. Two polygons sharing a side meet when
/// they lie in one plane on the same side of it (a wall on the face beside it); sharing only a
/// corner, they are taken not to.
fn touches(poly: &Poly, new_faces: &[usize]) -> bool {
    let mesh = &poly.mesh;
    let is_new: HashSet<usize> = new_faces.iter().copied().collect();
    let size = {
        let (lo, hi) = mesh.bounds();
        (0..3).map(|c| (hi[c] - lo[c]).powi(2)).sum::<f32>().sqrt().max(1e-6)
    };
    let eps = size * 1e-5;
    let boxes: Vec<([f32; 3], [f32; 3])> = mesh
        .polygons
        .iter()
        .map(|p| {
            p.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), &v| {
                let q = mesh.positions[v as usize];
                ([0, 1, 2].map(|c| lo[c].min(q[c] - eps)), [0, 1, 2].map(|c| hi[c].max(q[c] + eps)))
            })
        })
        .collect();
    let normal = |f: usize| unit(newell(&mesh.positions, &mesh.polygons[f]));
    let centre = |f: usize| {
        let p = &mesh.polygons[f];
        let s = p.iter().fold([0.0f32; 3], |s, &v| {
            let q = mesh.positions[v as usize];
            [s[0] + q[0], s[1] + q[1], s[2] + q[2]]
        });
        s.map(|c| c / p.len() as f32)
    };
    let triangles = |f: usize| -> Vec<[[f32; 3]; 3]> {
        let p = &mesh.polygons[f];
        mesh.polygon_triangles(f).into_iter().map(|t| t.map(|k| mesh.positions[p[k as usize] as usize])).collect()
    };
    for &f in new_faces {
        let pf = &mesh.polygons[f];
        let nf = normal(f);
        if nf == [0.0; 3] {
            continue;
        }
        for g in 0..mesh.polygons.len() {
            if is_new.contains(&g) {
                continue;
            }
            let (a, b) = (boxes[f], boxes[g]);
            if (0..3).any(|c| a.0[c] > b.1[c] || b.0[c] > a.1[c]) {
                continue;
            }
            let pg = &mesh.polygons[g];
            let shared: Vec<u32> = pf.iter().copied().filter(|v| pg.contains(v)).collect();
            if shared.len() >= 2 {
                // One plane, both on the same side of the side they share.
                let ng = normal(g);
                if (0..3).map(|c| nf[c] * ng[c]).sum::<f32>().abs() < 1.0 - 1e-4 {
                    continue;
                }
                let (p, q) = (mesh.positions[shared[0] as usize], mesh.positions[shared[1] as usize]);
                let along = sub3(q, p);
                let across = cross3(nf, along);
                let side = |c: [f32; 3]| dot3(sub3(c, p), across);
                if side(centre(f)) * side(centre(g)) > 0.0 {
                    return true;
                }
                continue;
            }
            if !shared.is_empty() {
                continue;
            }
            for s in triangles(f) {
                for t in triangles(g) {
                    if triangles_meet(&s, &t, eps) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Whether two triangles meet (cross, touch, or overlap in one plane), by separating axes: the
/// two normals, the nine edge-by-edge directions, and for triangles in one plane each edge's
/// normal in it. Closer than `eps` counts as meeting.
fn triangles_meet(s: &[[f32; 3]; 3], t: &[[f32; 3]; 3], eps: f32) -> bool {
    let edges = |x: &[[f32; 3]; 3]| [sub3(x[1], x[0]), sub3(x[2], x[1]), sub3(x[0], x[2])];
    let (es, et) = (edges(s), edges(t));
    let (ns, nt) = (cross3(es[0], es[1]), cross3(et[0], et[1]));
    let mut axes: Vec<[f32; 3]> = vec![ns, nt];
    for a in es {
        for b in et {
            axes.push(cross3(a, b));
        }
    }
    for e in es {
        axes.push(cross3(ns, e));
    }
    for e in et {
        axes.push(cross3(nt, e));
    }
    for axis in axes {
        let length = dot3(axis, axis).sqrt();
        if length < 1e-12 {
            continue;
        }
        let axis = axis.map(|c| c / length);
        let span = |x: &[[f32; 3]; 3]| x.iter().map(|&p| dot3(p, axis)).fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(d), hi.max(d)));
        let ((s0, s1), (t0, t1)) = (span(s), span(t));
        if s0 > t1 + eps || t0 > s1 + eps {
            return false;
        }
    }
    true
}

/// Each polygon's element: polygons sharing an edge are in the same one, numbered by their
/// lowest polygon.
pub fn elements(polygons: &[Vec<u32>]) -> Vec<usize> {
    fn root(parent: &mut [usize], mut f: usize) -> usize {
        while parent[f] != f {
            parent[f] = parent[parent[f]];
            f = parent[f];
        }
        f
    }
    let mut parent: Vec<usize> = (0..polygons.len()).collect();
    let mut first: HashMap<(u32, u32), usize> = HashMap::new();
    for (f, p) in polygons.iter().enumerate() {
        for k in 0..p.len() {
            let other = *first.entry(key(p[k], p[(k + 1) % p.len()])).or_insert(f);
            let (x, y) = (root(&mut parent, f), root(&mut parent, other));
            parent[x.max(y)] = x.min(y);
        }
    }
    (0..polygons.len()).map(|f| root(&mut parent, f)).collect()
}

#[cfg(feature = "json")]
mod json {
    use serde_json::Value;

    use std::collections::HashSet;

    use super::{Poly, Spread, elements};

    /// What an edit left: the level it worked at (as the request named it), what is selected
    /// there, and whether the operation is checked against 3ds Max's own result.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Edited {
        pub level: String,
        pub selection: Vec<u32>,
        pub checked: bool,
        /// What Detach took away, as a mesh of its own.
        pub detached: Option<Poly>,
    }

    /// The operations [`Poly::edit`] takes, each with the levels it works at and whether Max's
    /// result is matched exactly there (`poly-ops` and `edit-poly`, vertex, polygon and edge order).
    pub const OPERATIONS: &[(&str, &[&str], bool)] = &[
        ("delete", &["vertex", "edge", "border", "polygon", "element"], true),
        ("flip", &["polygon", "element"], true),
        ("cap", &["border", "edge"], true),
        ("extrude", &["vertex", "edge", "border", "polygon"], true),
        ("bevel", &["polygon"], true),
        ("inset", &["polygon"], true),
        ("outline", &["polygon"], true),
        ("remove", &["vertex", "edge", "border"], true),
        ("connect", &["vertex", "edge", "border"], true),
        ("clone", &["edge", "border"], true),
        ("setMaterial", &["polygon", "element"], true),
        ("setSmoothing", &["polygon", "element"], true),
        ("autoSmooth", &["polygon", "element"], true),
        ("move", &["vertex"], true),
        ("chamfer", &["edge", "border"], true),
        ("weld", &["vertex"], true),
        ("smartExtrude", &["polygon", "element"], false),
        ("cut", &["vertex", "edge", "border", "polygon", "element"], true),
        ("attach", &["vertex", "edge", "border", "polygon", "element"], true),
        ("detach", &["vertex", "edge", "border", "polygon", "element"], true),
        ("meshSmooth", &["vertex", "edge", "border", "polygon", "element"], true),
        ("hinge", &["polygon"], true),
        ("bridge", &["edge", "border", "polygon"], true),
        ("slice", &["vertex", "edge", "border", "polygon", "element"], true),
        ("makePlanar", &["vertex", "edge", "border", "polygon", "element"], true),
        ("tessellate", &["polygon", "element"], true),
        ("insertVertex", &["edge", "border", "polygon"], true),
        ("targetWeld", &["vertex"], true),
        ("collapse", &["vertex", "edge", "border", "polygon", "element"], true),
    ];

    /// Standard base64 (with or without padding), for a mesh handed over inside JSON.
    fn base64(text: &str) -> Result<Vec<u8>, String> {
        let value = |c: u8| -> Option<u32> {
            Some(match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            } as u32)
        };
        let digits: Vec<u32> = text
            .bytes()
            .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
            .map(|c| value(c).ok_or("attach: the mesh is not base64"))
            .collect::<Result<_, _>>()?;
        let mut out = Vec::with_capacity(digits.len() * 3 / 4);
        for chunk in digits.chunks(4) {
            let n = chunk.iter().enumerate().fold(0u32, |acc, (i, &d)| acc | d << (18 - 6 * i));
            let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
            out.extend_from_slice(&bytes[..chunk.len().saturating_sub(1)]);
        }
        Ok(out)
    }

    /// A segment count from a request: at least 1, at most 1,000 (beyond any modelling use, and
    /// far below what would exhaust memory).
    fn segments_of(value: f32) -> usize {
        if value.is_finite() { value.clamp(1.0, 1000.0) as usize } else { 1 }
    }

    impl Poly {
        /// Runs one operation given as JSON: `{ "op": "extrude", "level": "polygon",
        /// "selection": [4, 5], "type": "group", "height": 5 }`. The selection is indices at the
        /// level (vertices, edges in [`Poly::edges`]' numbering, or polygons); border and element
        /// select edges and polygons. Settings left out take Edit Poly's defaults.
        pub fn edit(&mut self, request: &Value) -> Result<Edited, String> {
            self.mesh.normals.clear();
            let op = request.get("op").and_then(Value::as_str).ok_or("no op")?;
            let level = request.get("level").and_then(Value::as_str).unwrap_or("polygon");
            let number = |key: &str, default: f32| request.get(key).and_then(Value::as_f64).map_or(default, |v| v as f32);
            let text = |key: &str| request.get(key).and_then(Value::as_str);
            let picked: Vec<usize> =
                request.get("selection").and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_u64).map(|i| i as usize).collect());
            let flags = |len: usize| {
                let mut out = vec![false; len];
                for &i in &picked {
                    if let Some(f) = out.get_mut(i) {
                        *f = true;
                    }
                }
                out
            };
            let (vertices, edges, faces) = (self.mesh.positions.len(), self.edges.len(), self.mesh.polygons.len());
            // An element-level selection reaches every polygon of the elements it touches.
            let element_faces = || {
                let chosen = flags(faces);
                let of = elements(&self.mesh.polygons);
                let picked: std::collections::HashSet<usize> = (0..faces).filter(|&f| chosen[f]).map(|f| of[f]).collect();
                of.iter().map(|e| picked.contains(e)).collect::<Vec<bool>>()
            };
            let spread = |default: Spread| match text("type") {
                Some("group") => Spread::Group,
                Some("local") => Spread::LocalNormal,
                Some("polygon") => Spread::ByPolygon,
                _ => default,
            };
            let supported = OPERATIONS.iter().find(|(name, _, _)| *name == op).ok_or_else(|| format!("{op} is not an Editable Poly operation here yet"))?;
            if !supported.1.contains(&level) {
                return Err(format!("{op} at {level} level is not done yet (done: {})", supported.1.join(", ")));
            }
            // Operations that walk round vertices need the polygons there to run consistently: none
            // flipped against a neighbour, no edge with more than two polygons. Max's recordings
            // cover neither, so such a selection is refused rather than guessed at.
            const WALKING: &[&str] = &[
                "extrude",
                "bevel",
                "inset",
                "outline",
                "chamfer",
                "remove",
                "connect",
                "cap",
                "bridge",
                "hinge",
                "tessellate",
                "meshSmooth",
                "slice",
                "cut",
                "insertVertex",
                "smartExtrude",
                "clone",
                "collapse",
                "weld",
                "targetWeld",
            ];
            if WALKING.contains(&op) {
                let mut involved: std::collections::HashSet<u32> = std::collections::HashSet::new();
                match level {
                    "vertex" => involved.extend(picked.iter().map(|&v| v as u32)),
                    "edge" | "border" => involved.extend(picked.iter().filter_map(|&e| self.edges.get(e)).flatten().copied()),
                    _ => {
                        let which = if level == "element" { element_faces() } else { flags(faces) };
                        involved.extend((0..faces).filter(|&f| which[f]).flat_map(|f| self.mesh.polygons[f].iter().copied()));
                    }
                }
                if let Some(target) = request.get("target").and_then(Value::as_u64) {
                    involved.insert(target as u32);
                }
                if let Some(points) = request.get("points").and_then(Value::as_array) {
                    for f in points.iter().filter_map(|p| p.get("polygon").and_then(Value::as_u64)) {
                        involved.extend(self.mesh.polygons.get(f as usize).into_iter().flatten().copied());
                    }
                }
                if op == "slice" && !matches!(level, "polygon" | "element") {
                    involved.extend(0..vertices as u32);
                }
                if self.orientation_trouble(&involved) {
                    return Err(format!("{op}: the polygons here are flipped against their neighbours or share an edge three ways; not done yet"));
                }
            }
            let mut detached = None;
            let selection = match (op, level) {
                ("delete", "vertex") => self.delete_vertices(&flags(vertices)),
                ("delete", "edge" | "border") => self.delete_edges(&flags(edges)),
                ("delete", "polygon") => self.delete_faces(&flags(faces), request.get("isolated").and_then(Value::as_bool).unwrap_or(true)),
                ("delete", _) => {
                    let which = element_faces();
                    self.delete_faces(&which, true)
                }
                ("flip", "polygon") => self.flip_faces(&flags(faces)),
                ("flip", _) => self.flip_elements(&flags(faces)),
                ("cap", _) => self.cap(&flags(edges)),
                ("extrude", "vertex") => self.extrude_vertices(&flags(vertices), number("height", 10.0), number("width", 3.0)),
                ("extrude", "edge" | "border") => self.extrude_edges(&flags(edges), number("height", 10.0), number("width", 3.0)),
                ("extrude", _) => self.extrude_faces(&flags(faces), spread(Spread::Group), number("height", 10.0)),
                ("bevel", _) => self.bevel_faces(&flags(faces), spread(Spread::Group), number("height", 0.0), number("outline", 0.0)),
                ("inset", _) => self.inset_faces(&flags(faces), text("type") == Some("polygon"), number("amount", 1.0)),
                ("outline", _) => self.outline_faces(&flags(faces), number("amount", 0.0)),
                ("remove", "vertex") => self.remove_vertices(&flags(vertices))?,
                ("remove", _) => self.remove_edges_with(&flags(edges), request.get("clean").and_then(Value::as_bool).unwrap_or(false))?,
                ("insertVertex", "polygon") => {
                    let f = *picked.first().ok_or("insertVertex: no polygon")?;
                    let point: Vec<f32> =
                        request.get("point").and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_f64).map(|v| v as f32).collect());
                    let weights: Vec<f32> = match request.get("weights").and_then(Value::as_array) {
                        Some(a) => a.iter().filter_map(Value::as_f64).map(|v| v as f32).collect(),
                        None => self.weights_at(f, &point).ok_or("insertVertex: a polygon needs `point` or `weights`")?,
                    };
                    self.insert_vertex_in_face(f, &weights)?
                }
                ("insertVertex", _) => {
                    let e = *picked.first().ok_or("insertVertex: no edge")?;
                    self.insert_vertex_in_edge(e, number("t", 0.5).clamp(0.0, 1.0))?
                }
                ("makePlanar", _) => {
                    let mut used: Vec<u32> = match level {
                        "vertex" => picked.iter().filter(|&&v| v < vertices).map(|&v| v as u32).collect(),
                        "edge" | "border" => picked.iter().filter_map(|&e| self.edges.get(e)).flatten().copied().collect(),
                        _ => {
                            let which = if level == "element" { element_faces() } else { flags(faces) };
                            (0..faces).filter(|&f| which[f]).flat_map(|f| self.mesh.polygons[f].clone()).collect()
                        }
                    };
                    used.sort_unstable();
                    used.dedup();
                    let axis = match text("axis") {
                        Some("x") => Some([1.0, 0.0, 0.0]),
                        Some("y") => Some([0.0, 1.0, 0.0]),
                        Some("z") => Some([0.0, 0.0, 1.0]),
                        _ => None,
                    };
                    let moved = self.make_planar(&used, axis);
                    // Max keeps what was selected, at its level (make-planar-corner keeps the polygons).
                    match level {
                        "vertex" => moved,
                        "edge" | "border" => super::Selection { level: super::Level::Edge, items: picked.iter().map(|&i| i as u32).collect() },
                        _ => super::Selection { level: super::Level::Face, items: picked.iter().map(|&i| i as u32).collect() },
                    }
                }
                ("tessellate", _) => {
                    if number("tension", 0.0) != 0.0 {
                        return Err("tessellate: tension is not done yet".into());
                    }
                    let which = if level == "element" { element_faces() } else { flags(faces) };
                    self.tessellate(&which, text("by") == Some("face"))
                }
                ("slice", _) => {
                    let plane = request.get("plane").ok_or("slice: no plane")?;
                    let triple = |name: &str| -> Result<[f32; 3], String> {
                        let v: Vec<f32> =
                            plane.get(name).and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_f64).map(|v| v as f32).collect());
                        <[f32; 3]>::try_from(v).map_err(|_| format!("slice: plane.{name} must be [x, y, z]"))
                    };
                    let (point, normal) = (triple("point")?, triple("normal")?);
                    let split = request.get("split").and_then(Value::as_bool).unwrap_or(false);
                    let which = match level {
                        "polygon" => Some(flags(faces)),
                        "element" => Some(element_faces()),
                        _ => None,
                    };
                    self.slice(which.as_deref(), point, normal, split)
                }
                ("bridge", _) => {
                    if number("taper", 0.0) != 0.0 || number("twist", 0.0) != 0.0 {
                        return Err("bridge: taper and twist are not done yet".into());
                    }
                    let segments = segments_of(number("segments", 1.0));
                    let threshold = number("threshold", 45.0).to_radians();
                    match (level, &picked[..]) {
                        ("polygon", &[p, q]) => self.bridge_polygons(p, q, segments, threshold)?,
                        ("polygon", _) => return Err("bridge: pick two polygons".into()),
                        ("edge", &[e, f]) => self.bridge_edges(e, f, segments)?,
                        ("edge", _) => return Err("bridge: pick two edges".into()),
                        _ => self.bridge_borders(&flags(edges), segments, threshold)?,
                    }
                }
                ("hinge", _) => {
                    let [f] = picked[..] else { return Err("hinge: pick one polygon (more are not done yet)".into()) };
                    let hinge = request.get("hinge").and_then(Value::as_u64).ok_or("hinge: no hinge edge")? as usize;
                    self.hinge(f, hinge, number("angle", 0.0).to_radians(), segments_of(number("segments", 1.0)))?
                }
                ("meshSmooth", _) => {
                    if number("smoothness", 1.0) != 1.0 || request.get("separateBySmoothing").and_then(Value::as_bool).unwrap_or(false) {
                        return Err("meshSmooth: only smoothness 1, not separated by smoothing groups, is done yet".into());
                    }
                    let mut used = vec![false; vertices];
                    let mut mark = |v: u32| {
                        if let Some(u) = used.get_mut(v as usize) {
                            *u = true;
                        }
                    };
                    match level {
                        "vertex" => picked.iter().for_each(|&v| mark(v as u32)),
                        "edge" | "border" => picked.iter().filter_map(|&e| self.edges.get(e)).flatten().for_each(|&v| mark(v)),
                        _ => {
                            let which = if level == "element" { element_faces() } else { flags(faces) };
                            (0..faces).filter(|&f| which[f]).flat_map(|f| self.mesh.polygons[f].clone()).for_each(&mut mark);
                        }
                    }
                    self.mesh_smooth(&used)
                }
                ("detach", _) => {
                    // At vertex and edge level, the polygons using every chosen vertex or edge's
                    // vertices go.
                    let which: Vec<bool> = match level {
                        "polygon" => flags(faces),
                        "element" => element_faces(),
                        _ => {
                            let chosen: HashSet<u32> = if level == "vertex" {
                                picked.iter().map(|&v| v as u32).collect()
                            } else {
                                picked.iter().filter_map(|&e| self.edges.get(e)).flatten().copied().collect()
                            };
                            self.mesh.polygons.iter().map(|p| p.iter().all(|v| chosen.contains(v))).collect()
                        }
                    };
                    let clone = request.get("asClone").and_then(Value::as_bool).unwrap_or(false);
                    let (selection, part) = self.detach(&which, clone, request.get("isolated").and_then(Value::as_bool).unwrap_or(true));
                    detached = Some(part);
                    selection
                }
                ("cut", _) => {
                    let points: Vec<(usize, [f32; 3])> = request
                        .get("points")
                        .and_then(Value::as_array)
                        .ok_or("cut: no points")?
                        .iter()
                        .map(|p| {
                            let f = p.get("polygon").and_then(Value::as_u64).ok_or("cut: a point without its polygon")? as usize;
                            let xyz: Vec<f32> =
                                p.get("point").and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_f64).map(|v| v as f32).collect());
                            Ok((f, <[f32; 3]>::try_from(xyz).map_err(|_| "cut: point must be [x, y, z]".to_string())?))
                        })
                        .collect::<Result<_, String>>()?;
                    self.cut_points(&points)?
                }
                ("attach", _) => {
                    let text = request.get("mesh").and_then(Value::as_str).ok_or("attach: no mesh (its bytes as base64)")?;
                    let other = Poly::from_bytes(&base64(text)?)?;
                    self.attach(&other)
                }
                ("smartExtrude", _) => {
                    let which = if level == "element" { element_faces() } else { flags(faces) };
                    self.smart_extrude(&which, number("height", 0.0))?
                }
                ("weld", _) => self.weld_vertices(&flags(vertices), number("threshold", 0.1)),
                ("targetWeld", _) => {
                    let target = request.get("target").and_then(Value::as_u64).ok_or("targetWeld: no target")? as u32;
                    let from = *picked.first().ok_or("targetWeld: nothing selected")? as u32;
                    self.target_weld(from, target)?
                }
                ("collapse", "vertex") => self.collapse(super::Level::Vertex, &flags(vertices)),
                ("collapse", "edge" | "border") => self.collapse(super::Level::Edge, &flags(edges)),
                ("collapse", "polygon") => self.collapse(super::Level::Face, &flags(faces)),
                ("collapse", _) => self.collapse(super::Level::Face, &element_faces()),
                ("connect", "vertex") => self.connect_vertices(&flags(vertices))?,
                ("connect", _) => self.connect_edges(&flags(edges), segments_of(number("segments", 1.0)), number("pinch", 0.0), number("slide", 0.0)),
                ("clone", _) => self.clone_edges(&flags(edges)),
                ("chamfer", _) => {
                    let open = request.get("open").and_then(Value::as_bool).unwrap_or(false);
                    self.chamfer_any(&flags(edges), number("amount", 1.0), number("segments", 1.0).max(1.0) as usize, text("type") == Some("quad"), open)?.0
                }
                ("move", _) => {
                    // One offset (dx, dy, dz) per listed vertex, in the order listed.
                    let flat: Vec<f32> =
                        request.get("offsets").and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_f64).map(|v| v as f32).collect());
                    let mut offsets = vec![[0.0; 3]; vertices];
                    for (&v, d) in picked.iter().zip(flat.as_chunks::<3>().0) {
                        if let Some(o) = offsets.get_mut(v) {
                            *o = [o[0] + d[0], o[1] + d[1], o[2] + d[2]];
                        }
                    }
                    self.offset(&offsets);
                    super::Selection { level: super::Level::Vertex, items: picked.iter().map(|&v| v as u32).collect() }
                }
                ("setSmoothing", "polygon") => self.set_smoothing(&flags(faces), number("set", 0.0) as u32, number("clear", 0.0) as u32),
                ("setSmoothing", _) => {
                    let which = element_faces();
                    self.set_smoothing(&which, number("set", 0.0) as u32, number("clear", 0.0) as u32)
                }
                ("autoSmooth", "polygon") => self.auto_smooth(&flags(faces), number("threshold", 45.0).to_radians()),
                ("autoSmooth", _) => {
                    let which = element_faces();
                    self.auto_smooth(&which, number("threshold", 45.0).to_radians())
                }
                ("setMaterial", "polygon") => self.set_material(&flags(faces), number("id", 0.0) as u16),
                ("setMaterial", _) => {
                    let which = element_faces();
                    self.set_material(&which, number("id", 0.0) as u16)
                }
                _ => unreachable!("checked against OPERATIONS"),
            };
            self.repair_edges();
            // The level the selection is in: the request's when it is of that kind (border and
            // element stay), else the selection's own (Cut, at any level, leaves edges selected).
            let level = match (selection.level, level) {
                (super::Level::Vertex, "vertex") | (super::Level::Edge, "edge" | "border") | (super::Level::Face, "polygon" | "element") => level,
                (super::Level::Vertex, _) => "vertex",
                (super::Level::Edge, _) => "edge",
                (super::Level::Face, _) => "polygon",
            };
            Ok(Edited { level: level.to_string(), selection: selection.items, checked: supported.2, detached })
        }

        /// An Edit Poly modifier's operations replayed in order, as Max replays its own on what is
        /// below it: `[{ op, level, selection, settings }]`, each selection indices on the mesh
        /// as the operations before it left it. Settings may also sit beside `op`, as [`Poly::edit`]
        /// takes them. Stops at the first operation it cannot do, naming it.
        pub fn replay(&mut self, ops: &Value) -> Result<(), String> {
            let ops = ops.as_array().ok_or("ops: expected an array")?;
            for (k, step) in ops.iter().enumerate() {
                let mut request = step.as_object().cloned().ok_or_else(|| format!("operation {k}: expected an object"))?;
                if let Some(Value::Object(settings)) = request.remove("settings") {
                    request.extend(settings);
                }
                self.edit(&Value::Object(request)).map_err(|e| format!("operation {k}: {e}"))?;
            }
            Ok(())
        }
    }
}

#[cfg(feature = "json")]
pub use json::{Edited, OPERATIONS};
