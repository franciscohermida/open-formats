//! Simplify: fewer triangles for the same shape, every vertex kept one of the input's. Ours: Max's ProOptimizer is its
//! own decimation and not matched. Quadric edge collapses (Garland and Heckbert), each moving one position onto a
//! neighbour's, so nothing is blended: a vertex that survives keeps its attributes exactly (skin indices, colour), and the
//! result is a new index list over the input's own vertices.
//!
//! Vertices at one position with different attributes are the wedges of one corner (a UV seam, a hard normal, a colour
//! edge). A position with one wedge collapses along any edge; one on an open border only along the border; one on a seam
//! (two wedges, two seam edges) only along the seam, both wedges together, so the seam keeps its line. Anything else is
//! locked. The error of a collapse is the distance its position moves from the planes of the faces it has absorbed (and
//! from the border's and seam's lines), relative to the mesh's size, plus how far each wedge's new attributes are from
//! the attribute fields of the faces it has absorbed (each face's attribute taken as varying linearly across it, so a
//! smooth gradient costs nothing); the caller weights the attributes by scaling them.
//!
//! A vertex shared by faces of two groups (materials) is two wedges, so a group's edge is a seam and keeps its line. A
//! position whose faces are not one fan (two pieces touching at a point) is locked.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

#[derive(Debug, Clone, Copy)]
pub struct SimplifyOptions {
    /// Stop at this many triangles or fewer.
    pub target_triangles: usize,
    /// Stop before a collapse would cost more than this, relative to the mesh's largest extent (0.01 is 1%).
    pub target_error: f32,
    /// Keep open borders where they are (pieces that meet other pieces there).
    pub lock_border: bool,
    /// Where each vertex's normal is among its attributes (the first of three columns, at any scale): a collapse is
    /// refused that would turn a face more than 75 degrees from a corner's own normal, or further than it was, since
    /// the vertices keep their normals.
    pub normal_column: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Simplified {
    /// The triangles left, over the input's own vertices.
    pub indices: Vec<[u32; 3]>,
    /// Which input triangle each one was, in the input's order.
    pub kept: Vec<u32>,
    /// The largest error a collapse made, relative to the mesh's largest extent.
    pub error: f32,
}

#[derive(Debug, Clone, Copy, Default)]
struct Quadric {
    a: [f64; 10],
    weight: f64,
}

impl Quadric {
    fn plane(n: [f64; 3], d: f64, weight: f64) -> Self {
        let [a, b, c] = n;
        let w = weight;
        Self { a: [a * a * w, a * b * w, a * c * w, a * d * w, b * b * w, b * c * w, b * d * w, c * c * w, c * d * w, d * d * w], weight }
    }
    fn add(&mut self, other: &Self) {
        for (a, b) in self.a.iter_mut().zip(other.a) {
            *a += b;
        }
        self.weight += other.weight;
    }
    /// The weighted mean squared distance of `p` from the planes.
    fn error(&self, p: [f64; 3]) -> f64 {
        let [x, y, z] = p;
        let q = &self.a;
        let e = q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9];
        if self.weight > 0.0 { (e / self.weight).max(0.0) } else { 0.0 }
    }
}

/// A face's attribute field as a quadric over (x, y, z, a, 1): how far a value `a` at a point is from the field there,
/// squared and weighted by area. Stored less the weight times a squared, which every face adds (a column a face does not
/// carry is zero across it, and costs a value there its square).
type Field = [f64; 15];

fn field_index(i: usize, j: usize) -> usize {
    let (i, j) = (i.min(j), i.max(j));
    i * 5 - i * (i + 1) / 2 + j
}

fn field_error(field: &Field, x: [f64; 3], a: f64) -> f64 {
    let u = [x[0], x[1], x[2], a, 1.0];
    let mut e = 0.0;
    for i in 0..5 {
        for j in 0..5 {
            e += field[field_index(i, j)] * u[i] * u[j];
        }
    }
    e
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Entry {
    cost: f64,
    from: u32,
    to: u32,
    /// The moving position's version when costed: the cost depends only on it (its faces, fields and edges) and on
    /// where the other end is, which never moves.
    version: u32,
}
impl Eq for Entry {}
impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        // The cheapest first from a max-heap.
        other.cost.total_cmp(&self.cost)
    }
}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The faces around a position, once for each other corner: `[neighbour position, face, wedge here, neighbour's
/// wedge]`, sorted by neighbour, so each edge's faces sit together.
struct Around {
    uses: Vec<[u32; 4]>,
}

impl Around {
    fn edges(&self) -> impl Iterator<Item = (u32, &[[u32; 4]])> {
        self.uses.chunk_by(|a, b| a[0] == b[0]).map(|c| (c[0][0], c))
    }
    fn edge(&self, q: u32) -> Option<&[[u32; 4]]> {
        let start = self.uses.partition_point(|u| u[0] < q);
        let end = self.uses.partition_point(|u| u[0] <= q);
        (end > start).then(|| &self.uses[start..end])
    }
}

/// Whether the faces around a position are one fan, joined edge to edge.
fn one_fan(around: &Around) -> bool {
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    let mut faces: Vec<u32> = around.uses.iter().map(|u| u[1]).collect();
    faces.sort_unstable();
    faces.dedup();
    if faces.is_empty() {
        return true;
    }
    let mut root: Vec<usize> = (0..faces.len()).collect();
    for (_, uses) in around.edges() {
        let first = faces.binary_search(&uses[0][1]).unwrap_or(0);
        for u in &uses[1..] {
            let other = faces.binary_search(&u[1]).unwrap_or(0);
            let (a, b) = (find(&mut root, first), find(&mut root, other));
            root[a] = b;
        }
    }
    let top = find(&mut root, 0);
    (1..faces.len()).all(|i| find(&mut root, i) == top)
}

/// An edge's two faces holding different wedges at either end: an attribute seam.
fn is_seam(uses: &[[u32; 4]]) -> bool {
    uses.len() == 2 && (uses[0][2] != uses[1][2] || uses[0][3] != uses[1][3])
}

/// A move's cost, and each moving wedge with the one it becomes (the first `.2` of them).
type Move = (f64, [(u32, u32); 2], usize);

/// How a position may move: along any edge, along its open border, or along its seam.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Free,
    Border,
    Seam,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

struct State<'a> {
    points: Vec<[f64; 3]>,
    /// Per wedge: its position's number, and the input vertex it is (wedge ids are not the input's: one vertex used
    /// by faces of two groups is two wedges).
    position: Vec<u32>,
    vertex: Vec<u32>,
    attributes: &'a [f32],
    stride: usize,
    triangles: Vec<[u32; 3]>,
    alive: Vec<bool>,
    /// Per wedge: the triangles that use it (dead ones too, passed over).
    used_by: Vec<Vec<u32>>,
    /// Per position: its wedges.
    wedges: Vec<Vec<u32>>,
    quadrics: Vec<Quadric>,
    /// Per vertex: the attribute fields of the faces it has absorbed, by column (columns no face carries left out), and
    /// those faces' area.
    fields: Vec<Vec<(u32, Field)>>,
    field_weight: Vec<f64>,
    versions: Vec<u32>,
    /// Per position: where it was refused to go since its version last changed.
    refused: Vec<Vec<u32>>,
    lock_border: bool,
    normal_column: Option<usize>,
}

impl State<'_> {
    fn row(&self, v: u32) -> &[f32] {
        let at = self.vertex[v as usize] as usize * self.stride;
        self.attributes.get(at..at + self.stride).unwrap_or(&[])
    }
    fn live(&self, v: u32) -> impl Iterator<Item = u32> + '_ {
        self.used_by[v as usize].iter().copied().filter(|&t| self.alive[t as usize])
    }
    /// The faces around position `p`.
    fn around(&self, p: u32) -> Around {
        let mut uses = Vec::with_capacity(16);
        for &w in &self.wedges[p as usize] {
            for t in self.live(w) {
                for &v in &self.triangles[t as usize] {
                    let q = self.position[v as usize];
                    if q != p {
                        uses.push([q, t, w, v]);
                    }
                }
            }
        }
        uses.sort_unstable();
        Around { uses }
    }
    /// How `p` may move, or None when it is locked (a corner of borders and seams, more than two wedges, an edge with
    /// more than two faces).
    fn kind(&self, p: u32, around: &Around) -> Option<Kind> {
        if !one_fan(around) {
            return None;
        }
        let (mut borders, mut seams) = (0, 0);
        for (_, uses) in around.edges() {
            match uses.len() {
                1 => borders += 1,
                2 => seams += usize::from(is_seam(uses)),
                _ => return None,
            }
        }
        match (self.wedges[p as usize].len(), borders, seams) {
            (1, 0, _) => Some(Kind::Free),
            (1, 2, _) if !self.lock_border => Some(Kind::Border),
            (2, 0, 2) => Some(Kind::Seam),
            _ => None,
        }
    }
    /// Vertex `v`'s own normal, made unit, when the attributes hold one.
    fn normal_of(&self, v: u32) -> Option<[f64; 3]> {
        let k = self.normal_column?;
        let row = self.row(v);
        let n = [f64::from(row[k]), f64::from(row[k + 1]), f64::from(row[k + 2])];
        let size = length(n);
        (size > 0.0).then(|| n.map(|x| x / size))
    }
    /// How far `v`'s faces already turn from its normal: the least cosine.
    fn worst_facing(&self, v: u32) -> f64 {
        let Some(normal) = self.normal_of(v) else { return 1.0 };
        let mut worst = 1.0f64;
        for t in self.live(v) {
            let c = self.triangles[t as usize].map(|u| self.points[self.position[u as usize] as usize]);
            let face = cross(sub(c[1], c[0]), sub(c[2], c[0]));
            let size = length(face);
            if size > 0.0 {
                worst = worst.min(dot(face, normal) / size);
            }
        }
        worst
    }
    /// How far wedge `w`'s faces' attribute fields are, at `at`, from `partner`'s values: mean squared, by area.
    fn attribute_error(&self, w: u32, partner: u32, at: [f64; 3]) -> f64 {
        let weight = self.field_weight[w as usize];
        if weight <= 0.0 || self.stride == 0 {
            return 0.0;
        }
        let row = self.row(partner);
        let base: f64 = row.iter().map(|&a| weight * f64::from(a).powi(2)).sum();
        let fields: f64 = self.fields[w as usize].iter().map(|(k, f)| field_error(f, at, f64::from(row[*k as usize]))).sum();
        ((base + fields) / weight).max(0.0)
    }
    /// Moving position `p` onto `q`: its cost and each wedge's replacement, or None when not allowed.
    fn candidate(&self, p: u32, q: u32, around: &Around, kind: Kind) -> Option<Move> {
        let uses = around.edge(q)?;
        match kind {
            Kind::Free => {}
            Kind::Border if uses.len() != 1 => return None,
            Kind::Seam if !is_seam(uses) => return None,
            _ => {}
        }
        let at = self.points[q as usize];
        let mut cost = self.quadrics[p as usize].error(at);
        let mut moves = [(0, 0); 2];
        let mut count = 0;
        for &w in &self.wedges[p as usize] {
            let mut partner = None;
            for u in uses.iter().filter(|u| u[2] == w) {
                match partner {
                    None => partner = Some(u[3]),
                    Some(o) if o != u[3] => return None,
                    _ => {}
                }
            }
            let partner = partner?;
            cost += self.attribute_error(w, partner, at);
            *moves.get_mut(count)? = (w, partner);
            count += 1;
        }
        Some((cost, moves, count))
    }
    /// Whether moving `p` onto `q` keeps the surface a surface and turns no face over.
    fn keeps_shape(&self, p: u32, q: u32, around_p: &Around, moves: &[(u32, u32)]) -> bool {
        // The neighbours `p` and `q` share must be just the far corners of the faces on the edge between them.
        let around_q = self.around(q);
        let mut across: Vec<u32> = around_p
            .edge(q)
            .unwrap_or(&[])
            .iter()
            .flat_map(|u| self.triangles[u[1] as usize])
            .map(|v| self.position[v as usize])
            .filter(|&r| r != p && r != q)
            .collect();
        across.sort_unstable();
        across.dedup();
        let shared: Vec<u32> = around_p.edges().map(|(r, _)| r).filter(|&r| r != q && around_q.edge(r).is_some()).collect();
        if shared != across {
            return false;
        }
        let to = self.points[q as usize];
        for &w in &self.wedges[p as usize] {
            for t in self.live(w) {
                let corners = self.triangles[t as usize];
                if corners.iter().any(|&v| self.position[v as usize] == q) {
                    continue;
                }
                let at = |v: u32| self.points[self.position[v as usize] as usize];
                let old = corners.map(at);
                let new = corners.map(|v| if self.position[v as usize] == p { to } else { at(v) });
                let before = cross(sub(old[1], old[0]), sub(old[2], old[0]));
                let after = cross(sub(new[1], new[0]), sub(new[2], new[0]));
                let (lb, la) = (length(before), length(after));
                if la <= 1e-20 || dot(before, after) < 0.2 * lb * la {
                    return false;
                }
                if self.normal_column.is_some() {
                    let facing = after.map(|x| x / la);
                    for v in corners.map(|v| moves.iter().find(|m| m.0 == v).map_or(v, |m| m.1)) {
                        if let Some(normal) = self.normal_of(v)
                            && dot(facing, normal) < FACING.min(self.worst_facing(v)) - 1e-9
                        {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }
}

/// The cosine of the most a face may turn from a corner's own normal (75 degrees).
const FACING: f64 = 0.258_819;

/// A face's field for one attribute column: the linear function across the face through its corners' values, as a
/// quadric weighted by `area`, less `area` times a squared.
fn face_field(at: [[f64; 3]; 3], values: [f64; 3], area: f64) -> Field {
    let (e1, e2) = (sub(at[1], at[0]), sub(at[2], at[0]));
    let (d1, d2) = (values[1] - values[0], values[2] - values[0]);
    let (a, b, c) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
    let det = a * c - b * b;
    let gradient = if det.abs() > 1e-30 {
        let (s, t) = ((d1 * c - d2 * b) / det, (d2 * a - d1 * b) / det);
        [0, 1, 2].map(|k| s * e1[k] + t * e2[k])
    } else {
        [0.0; 3]
    };
    let offset = values[0] - dot(gradient, at[0]);
    let v = [gradient[0], gradient[1], gradient[2], -1.0, offset];
    let mut field = [0.0; 15];
    for i in 0..5 {
        for j in i..5 {
            field[field_index(i, j)] = area * v[i] * v[j];
        }
    }
    field[field_index(3, 3)] -= area;
    field
}

/// Adds `more` into `into`, column by column (both sorted by column).
fn merge_fields(into: &mut Vec<(u32, Field)>, more: &[(u32, Field)]) {
    for (k, f) in more {
        match into.binary_search_by_key(k, |e| e.0) {
            Ok(i) => {
                for (a, b) in into[i].1.iter_mut().zip(f) {
                    *a += b;
                }
            }
            Err(i) => into.insert(i, (*k, *f)),
        }
    }
}

/// Simplifies a triangle mesh: `positions` per vertex, `attributes` `stride` numbers per vertex (scaled by how much
/// each matters; empty for none), `indices` the triangles, `groups` each triangle's group (material) or empty.
pub fn simplify(positions: &[[f32; 3]], attributes: &[f32], stride: usize, indices: &[[u32; 3]], groups: &[u32], options: &SimplifyOptions) -> Simplified {
    let n = positions.len();
    let stride = if attributes.len() >= n * stride { stride } else { 0 };
    let mut low = [f64::MAX; 3];
    let mut high = [f64::MIN; 3];
    for p in positions {
        for k in 0..3 {
            low[k] = low[k].min(f64::from(p[k]));
            high[k] = high[k].max(f64::from(p[k]));
        }
    }
    let scale = (0..3).map(|k| high[k] - low[k]).fold(0.0, f64::max);
    let scale = if scale > 0.0 { scale } else { 1.0 };
    // Positions by their exact value; vertices that are the same in every way are one wedge.
    let mut position_of = vec![0u32; n];
    let mut points: Vec<[f64; 3]> = Vec::new();
    let mut by_point: HashMap<[u32; 3], u32> = HashMap::new();
    let mut canonical = vec![0u32; n];
    let mut by_wedge: HashMap<(u32, Vec<u32>), u32> = HashMap::new();
    for (v, p) in positions.iter().enumerate() {
        let key = p.map(|x| (x + 0.0).to_bits());
        let next = points.len() as u32;
        let id = *by_point.entry(key).or_insert(next);
        if id == next {
            points.push([0, 1, 2].map(|k| (f64::from(p[k]) - low[k]) / scale));
        }
        position_of[v] = id;
        let row = attributes.get(v * stride..(v + 1) * stride).unwrap_or(&[]);
        canonical[v] = *by_wedge.entry((id, row.iter().map(|x| (x + 0.0).to_bits()).collect())).or_insert(v as u32);
    }
    let mut triangles = Vec::new();
    let mut origin = Vec::new();
    let mut by_group: HashMap<(u32, u32), u32> = HashMap::new();
    let (mut vertex, mut position): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    for (t, corners) in indices.iter().enumerate() {
        if corners.iter().any(|&v| v as usize >= n) {
            continue;
        }
        let [a, b, d] = corners.map(|v| position_of[v as usize]);
        if a == b || b == d || a == d {
            continue;
        }
        let group = groups.get(t).copied().unwrap_or(0);
        let c = corners.map(|v| {
            let v = canonical[v as usize];
            *by_group.entry((v, group)).or_insert_with(|| {
                vertex.push(v);
                position.push(position_of[v as usize]);
                vertex.len() as u32 - 1
            })
        });
        triangles.push(c);
        origin.push(t as u32);
    }
    let wedges = vertex.len();
    let mut state = State {
        position,
        vertex,
        attributes,
        stride,
        alive: vec![true; triangles.len()],
        used_by: vec![Vec::new(); wedges],
        wedges: vec![Vec::new(); points.len()],
        quadrics: vec![Quadric::default(); points.len()],
        fields: vec![Vec::new(); wedges],
        field_weight: vec![0.0; wedges],
        versions: vec![0; points.len()],
        refused: vec![Vec::new(); points.len()],
        lock_border: options.lock_border,
        normal_column: options.normal_column.filter(|&k| k + 3 <= stride),
        points,
        triangles,
    };
    for (t, corners) in state.triangles.iter().enumerate() {
        for &v in corners {
            state.used_by[v as usize].push(t as u32);
            let p = state.position[v as usize] as usize;
            if !state.wedges[p].contains(&v) {
                state.wedges[p].push(v);
            }
        }
    }
    let mut fields: Vec<Vec<(u32, Field)>> = vec![Vec::new(); wedges];
    let mut field_weight = vec![0.0; wedges];
    // Each face's plane, by its area; and each border or seam edge, a plane through it upright on the face, so moving
    // along it costs nothing and moving off it costs as much as leaving a face.
    let mut edge_uses: Vec<((u32, u32), [u32; 2])> = Vec::with_capacity(state.triangles.len() * 3);
    for corners in &state.triangles {
        for k in 0..3 {
            let (a, b) = (corners[k], corners[(k + 1) % 3]);
            let (pa, pb) = (state.position[a as usize], state.position[b as usize]);
            let wedges = if pa < pb { [a, b] } else { [b, a] };
            edge_uses.push(((pa.min(pb), pa.max(pb)), wedges));
        }
    }
    edge_uses.sort_unstable();
    for corners in &state.triangles {
        let ps = corners.map(|v| state.position[v as usize]);
        let at = ps.map(|p| state.points[p as usize]);
        let normal = cross(sub(at[1], at[0]), sub(at[2], at[0]));
        let twice = length(normal);
        if twice <= 0.0 {
            continue;
        }
        let unit = normal.map(|x| x / twice);
        let face = Quadric::plane(unit, -dot(unit, at[0]), twice / 2.0);
        for p in ps {
            state.quadrics[p as usize].add(&face);
        }
        if state.stride > 0 {
            let area = twice / 2.0;
            let mut faces: Vec<(u32, Field)> = Vec::new();
            for k in 0..state.stride {
                let values = corners.map(|v| f64::from(state.row(v)[k]));
                if values.iter().all(|&a| a == 0.0) {
                    continue;
                }
                faces.push((k as u32, face_field(at, values, area)));
            }
            for &v in corners {
                merge_fields(&mut fields[v as usize], &faces);
                field_weight[v as usize] += area;
            }
        }
        for k in 0..3 {
            let (a, b) = (ps[k], ps[(k + 1) % 3]);
            let key = (a.min(b), a.max(b));
            let start = edge_uses.partition_point(|e| e.0 < key);
            let uses = &edge_uses[start..edge_uses.partition_point(|e| e.0 <= key)];
            let open = uses.len() == 1 || (uses.len() == 2 && uses[0].1 != uses[1].1);
            if !open {
                continue;
            }
            let along = sub(at[(k + 1) % 3], at[k]);
            let upright = cross(along, unit);
            let size = length(upright);
            if size <= 0.0 {
                continue;
            }
            let upright = upright.map(|x| x / size);
            let edge = Quadric::plane(upright, -dot(upright, at[k]), dot(along, along) * 2.0);
            state.quadrics[a as usize].add(&edge);
            state.quadrics[b as usize].add(&edge);
        }
    }
    state.fields = fields;
    state.field_weight = field_weight;
    let mut heap = BinaryHeap::new();
    // One entry a position: its cheapest move not refused.
    let push = |state: &State, heap: &mut BinaryHeap<Entry>, p: u32| {
        let around = state.around(p);
        let Some(kind) = state.kind(p, &around) else { return };
        let refused = &state.refused[p as usize];
        let best = around
            .edges()
            .filter(|(q, _)| !refused.contains(q))
            .filter_map(|(q, _)| state.candidate(p, q, &around, kind).map(|(cost, ..)| (cost, q)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((cost, q)) = best {
            heap.push(Entry { cost, from: p, to: q, version: state.versions[p as usize] });
        }
    };
    for p in 0..state.points.len() as u32 {
        push(&state, &mut heap, p);
    }
    let limit = f64::from(options.target_error).powi(2);
    let mut count = state.triangles.len();
    let mut worst = 0.0f64;
    while count > options.target_triangles {
        let Some(entry) = heap.pop() else { break };
        if entry.cost > limit {
            break;
        }
        let (p, q) = (entry.from, entry.to);
        if entry.version != state.versions[p as usize] {
            continue;
        }
        let around = state.around(p);
        let Some(kind) = state.kind(p, &around) else { continue };
        let Some((cost, moves, moving)) = state.candidate(p, q, &around, kind) else { continue };
        if !state.keeps_shape(p, q, &around, &moves[..moving]) {
            state.refused[p as usize].push(q);
            push(&state, &mut heap, p);
            continue;
        }
        worst = worst.max(cost);
        for &(w, partner) in &moves[..moving] {
            let ts: Vec<u32> = state.live(w).collect();
            for t in ts {
                let corners = &mut state.triangles[t as usize];
                if corners.iter().any(|&v| state.position[v as usize] == q) {
                    state.alive[t as usize] = false;
                    count -= 1;
                    continue;
                }
                for v in corners.iter_mut() {
                    if *v == w {
                        *v = partner;
                    }
                }
                state.used_by[partner as usize].push(t);
            }
            let fields = std::mem::take(&mut state.fields[w as usize]);
            merge_fields(&mut state.fields[partner as usize], &fields);
            state.field_weight[partner as usize] += state.field_weight[w as usize];
            state.used_by[w as usize].clear();
        }
        state.wedges[p as usize].clear();
        let from = state.quadrics[p as usize];
        state.quadrics[q as usize].add(&from);
        let around: Vec<u32> = std::iter::once(q).chain(state.around(q).edges().map(|(r, _)| r)).chain(std::iter::once(p)).collect();
        // Dead faces out of every list they were in, and wedges left with no face out of their position.
        for &a in &around {
            state.versions[a as usize] += 1;
            state.refused[a as usize].clear();
            let mut wedges = std::mem::take(&mut state.wedges[a as usize]);
            for &w in &wedges {
                let alive = &state.alive;
                state.used_by[w as usize].retain(|&t| alive[t as usize]);
                state.used_by[w as usize].dedup();
            }
            wedges.retain(|&w| !state.used_by[w as usize].is_empty());
            state.wedges[a as usize] = wedges;
        }
        // Only the positions whose faces changed (q and the ones around it) cost differently now.
        for a in around {
            push(&state, &mut heap, a);
        }
    }
    let mut out = Simplified { indices: Vec::new(), kept: Vec::new(), error: worst.sqrt() as f32 };
    for (t, corners) in state.triangles.iter().enumerate() {
        if state.alive[t] {
            out.indices.push(corners.map(|w| state.vertex[w as usize]));
            out.kept.push(origin[t]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cells: usize, seam_at: Option<usize>) -> (Vec<[f32; 3]>, Vec<f32>, Vec<[u32; 3]>) {
        // A flat square of cells; with a seam, the vertices of column `seam_at` are doubled, the right side's attribute 1.
        let side = cells + 1;
        let mut positions = Vec::new();
        let mut attributes = Vec::new();
        let mut id = vec![[0u32; 2]; side * side];
        for y in 0..side {
            for x in 0..side {
                let v = positions.len() as u32;
                positions.push([x as f32, y as f32, 0.0]);
                let right = seam_at.is_some_and(|s| x > s);
                attributes.push(if right { 1.0 } else { 0.0 });
                id[y * side + x] = [v, v];
                if seam_at == Some(x) {
                    positions.push([x as f32, y as f32, 0.0]);
                    attributes.push(1.0);
                    id[y * side + x] = [v, v + 1];
                }
            }
        }
        let mut indices = Vec::new();
        for y in 0..cells {
            for x in 0..cells {
                let side_of = |cx: usize, cy: usize| {
                    let [left, right] = id[cy * side + cx];
                    if seam_at.is_some_and(|s| x >= s) { right } else { left }
                };
                let (a, b, c, d) = (side_of(x, y), side_of(x + 1, y), side_of(x + 1, y + 1), side_of(x, y + 1));
                indices.push([a, b, c]);
                indices.push([a, c, d]);
            }
        }
        (positions, attributes, indices)
    }

    #[test]
    fn a_flat_grid_comes_down_to_its_corners() {
        let (positions, _, indices) = grid(8, None);
        let out =
            simplify(&positions, &[], 0, &indices, &[], &SimplifyOptions { target_triangles: 2, target_error: 0.01, lock_border: false, normal_column: None });
        assert_eq!(out.indices.len(), 2, "{out:?}");
        assert!(out.error < 1e-6);
        let corners: std::collections::BTreeSet<[i32; 2]> =
            out.indices.iter().flatten().map(|&v| [positions[v as usize][0] as i32, positions[v as usize][1] as i32]).collect();
        assert_eq!(corners.into_iter().collect::<Vec<_>>(), vec![[0, 0], [0, 8], [8, 0], [8, 8]]);
    }

    #[test]
    fn a_seam_keeps_its_line_and_each_side_its_values() {
        let (positions, attributes, indices) = grid(8, Some(4));
        let out = simplify(
            &positions,
            &attributes,
            1,
            &indices,
            &[],
            &SimplifyOptions { target_triangles: 0, target_error: 0.01, lock_border: false, normal_column: None },
        );
        assert!(out.indices.len() < indices.len() / 4, "{}", out.indices.len());
        for t in &out.indices {
            let values: Vec<f32> = t.iter().map(|&v| attributes[v as usize]).collect();
            assert!(values.iter().all(|&a| a == values[0]), "a triangle across the seam: {t:?}");
            let xs: Vec<f32> = t.iter().map(|&v| positions[v as usize][0]).collect();
            let left = values[0] == 0.0;
            assert!(xs.iter().all(|&x| if left { x <= 4.0 } else { x >= 4.0 }), "{t:?} {xs:?}");
        }
    }

    #[test]
    fn a_group_edge_keeps_its_line() {
        let (positions, _, indices) = grid(8, None);
        // Group 1 is the cells right of x = 4.
        let groups: Vec<u32> = indices.iter().map(|t| u32::from(t.iter().all(|&v| positions[v as usize][0] >= 4.0))).collect();
        let out = simplify(
            &positions,
            &[],
            0,
            &indices,
            &groups,
            &SimplifyOptions { target_triangles: 0, target_error: 0.01, lock_border: false, normal_column: None },
        );
        assert!(out.indices.len() < indices.len() / 4, "{}", out.indices.len());
        for (t, &from) in out.indices.iter().zip(&out.kept) {
            let right = groups[from as usize] == 1;
            assert!(t.iter().all(|&v| if right { positions[v as usize][0] >= 4.0 } else { positions[v as usize][0] <= 4.0 }), "{t:?}");
        }
    }

    #[test]
    fn two_pieces_touching_at_a_point_stay_apart() {
        // Two fans of four triangles around the origin, one above z = 0 and one below, sharing only the origin.
        let mut positions = vec![[0.0f32, 0.0, 0.0]];
        let mut indices = Vec::new();
        for z in [1.0f32, -1.0] {
            let ring: Vec<u32> = (0..4)
                .map(|k| {
                    let a = k as f32 * std::f32::consts::FRAC_PI_2;
                    positions.push([a.cos(), a.sin(), z]);
                    positions.len() as u32 - 1
                })
                .collect();
            for k in 0..4 {
                indices.push([0, ring[k], ring[(k + 1) % 4]]);
            }
        }
        let out =
            simplify(&positions, &[], 0, &indices, &[], &SimplifyOptions { target_triangles: 0, target_error: 1.0, lock_border: false, normal_column: None });
        for t in &out.indices {
            let zs: Vec<f32> = t.iter().map(|&v| positions[v as usize][2]).filter(|z| *z != 0.0).collect();
            assert!(zs.iter().all(|&z| z == zs[0]), "a triangle across both pieces: {t:?}");
        }
    }

    #[test]
    fn a_locked_border_stays() {
        let (positions, _, indices) = grid(6, None);
        let out =
            simplify(&positions, &[], 0, &indices, &[], &SimplifyOptions { target_triangles: 0, target_error: 0.01, lock_border: true, normal_column: None });
        let used: std::collections::BTreeSet<u32> = out.indices.iter().flatten().copied().collect();
        let border = positions.iter().enumerate().filter(|(_, p)| p[0] == 0.0 || p[1] == 0.0 || p[0] == 6.0 || p[1] == 6.0).count();
        assert_eq!(used.len(), border, "only the border's vertices are left");
    }
}
