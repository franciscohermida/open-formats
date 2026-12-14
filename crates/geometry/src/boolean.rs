//! Booleans between polygon meshes, on Manifold (`open-formats-manifold`, a copy of manifold-rust) since 2026-12-13,
//! replacing the planar B-rep kernel polystrata-3d: each polygon goes in as its
//! triangles, tagged with it, and the result's triangles come back joined into polygons by the polygon each lies in
//! (`manifold_boolean`, `join_by_source`). Each result polygon takes its material id, smoothing groups (dealt again as
//! Max deals them) and map coordinates from the input polygon it lies in (the map by blending that polygon's map
//! corners), and [`Source`] says which one that was. The result's numbering is the kernel's, not 3ds Max's.

use std::collections::HashMap;

use crate::{MapChannel, Mesh};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Union,
    Subtract,
    Intersect,
}

/// Where a result polygon came from: a polygon of the first mesh, of the second, or neither
/// (a sliver the kernel made, given no attributes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    A(usize),
    B(usize),
    None,
}

/// Whether every edge of `mesh` has exactly two polygons, running it opposite ways: a closed
/// surface, which a Boolean needs to know inside from outside.
pub fn is_closed(mesh: &Mesh) -> bool {
    let mut runs: HashMap<(u32, u32), i32> = HashMap::new();
    for p in &mesh.polygons {
        for k in 0..p.len() {
            *runs.entry((p[k], p[(k + 1) % p.len()])).or_default() += 1;
        }
    }
    runs.iter().all(|(&(a, b), &n)| n == 1 && runs.get(&(b, a)) == Some(&1))
}

/// `a` combined with `b`. Both must be closed (see [`is_closed`]). On Manifold ([`manifold_boolean`]); when it fails,
/// the error says what is wrong with an input too: an operand folded by its own Chamfer made a union "no bigger" (a
/// TV's union).
pub fn boolean(a: &Mesh, b: &Mesh, operation: Operation) -> Result<(Mesh, Vec<Source>), String> {
    if !is_closed(a) || !is_closed(b) {
        return Err("a Boolean needs closed meshes".into());
    }
    manifold_boolean(a, b, operation).map_err(|problem| {
        let inputs = [("the first", a), ("the second", b)].iter().filter_map(|(name, m)| faulty(m).map(|f| format!(" {name} mesh {f};"))).collect::<String>();
        format!("{problem}{inputs}")
    })
}

/// `a` combined with `b` on Manifold (crates/manifold, manifold-rust): each polygon goes in as its triangles, each
/// triangle carrying the polygon it came from, and the result's triangles come back joined into polygons by that, each
/// keeping its source exactly (where polystrata's are found again by position). Manifold's Auto engine: its fast exact
/// one where both operands are provably clean, else its exact-arithmetic one, which takes operands made of overlapping
/// pieces (an array, parts joined unrun): the fast one alone made two overlapping boxes count twice.
fn manifold_boolean(a: &Mesh, b: &Mesh, operation: Operation) -> Result<(Mesh, Vec<Source>), String> {
    use manifold_rust::manifold::Manifold;
    use manifold_rust::types::{BooleanEngine, Error, MeshGL};
    let (lo, hi) = a
        .positions
        .iter()
        .chain(&b.positions)
        .fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| ([0, 1, 2].map(|c| lo[c].min(p[c])), [0, 1, 2].map(|c| hi[c].max(p[c]))));
    let size = (0..3).map(|c| (hi[c] - lo[c]).max(0.0).powi(2)).sum::<f32>().sqrt().max(1e-6);
    // Points within a millionth of the model's size are one point, as polystrata's snap had it: at manifold's own floor
    // (an f32 step) a 24-sided cylinder's corner on a box's face, off it by f32 rounding, left a sliver facet and two
    // points at one place, and a Smart Bevel above bevelled less than Max.
    let tolerance = size * 1e-6;
    // Each input under an id of its own, so the result's runs say which one a triangle came from (an imported mesh's
    // `original_id` is -1; the ids are reserved, as manifold-rust's `from_mesh_gl` says).
    let to_gl = |m: &Mesh, id: u32| {
        let mut gl =
            MeshGL { num_prop: 3, vert_properties: m.positions.iter().flat_map(|p| *p).collect(), run_original_id: vec![id], tolerance, ..MeshGL::default() };
        for f in 0..m.polygons.len() {
            let p = &m.polygons[f];
            for t in m.polygon_triangles(f) {
                gl.tri_verts.extend(t.map(|k| p[k as usize]));
                gl.face_id.push(f as u32);
            }
        }
        gl
    };
    let id_a = Manifold::reserve_ids(2);
    let id_b = id_a + 1;
    let (ma, mb) = (Manifold::from_mesh_gl_robust(&to_gl(a, id_a)), Manifold::from_mesh_gl_robust(&to_gl(b, id_b)));
    for (name, m) in [("first", &ma), ("second", &mb)] {
        if m.status() != Error::NoError {
            return Err(format!("the kernel could not take the {name} mesh: {:?}", m.status()));
        }
    }
    let result = match operation {
        Operation::Union => ma.union_with_engine(&mb, BooleanEngine::Auto),
        Operation::Subtract => ma.difference_with_engine(&mb, BooleanEngine::Auto),
        Operation::Intersect => ma.intersection_with_engine(&mb, BooleanEngine::Auto),
    };
    if result.status() != Error::NoError {
        return Err(format!("the Boolean failed in the kernel: {:?}", result.status()));
    }
    let gl = result.get_mesh_gl(-1);
    let mut triangle_sources = vec![Source::None; gl.num_tri()];
    for (r, run) in gl.run_index.windows(2).enumerate() {
        let id = gl.run_original_id.get(r).copied();
        for t in (run[0] / 3)..(run[1] / 3) {
            let f = gl.face_id.get(t as usize).map(|&f| f as usize);
            triangle_sources[t as usize] = match (id, f) {
                (Some(i), Some(f)) if i == id_a && f < a.polygons.len() => Source::A(f),
                (Some(i), Some(f)) if i == id_b && f < b.polygons.len() => Source::B(f),
                _ => Source::None,
            };
        }
    }
    let positions: Vec<[f32; 3]> = gl.vert_properties.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
    let triangles: Vec<Vec<u32>> = gl.tri_verts.chunks(3).map(<[u32]>::to_vec).collect();
    let (mut mesh, sources) = join_by_source(positions, triangles, &triangle_sources);
    let sources = dissolve_slivers(&mut mesh, sources, a, b);
    let (finder_a, finder_b) = (Finder::new(a), Finder::new(b));
    attribute(&mut mesh, &sources, a, b, &finder_a, &finder_b);
    Ok((mesh, sources))
}

/// How far, as a share of the result's diagonal, a point the Boolean made may move to take a sliver out
/// ([`dissolve_slivers`]): 59 µm on a mirror lamp cover (0.24 m), whose slivers were 1 to 40 µm wide. Its
/// Boolean's result dissolved at that share (every point free to move, its operands not to hand) took a Chamfer above
/// closed without the bevel's own pass; a ten-thousandth, 24 µm, left 3 open edges.
const SLIVER_SHARE: f32 = 2.5e-4;

/// The hairline slivers taken out of a Boolean's result, as Blender's Degenerate Dissolve does ([`crate::degenerate`]):
/// a part unioned flush onto a face leaves sliver triangles 1 to 40 µm wide, and a bevel over them keeps them, folds,
/// or leaves the surface open. Only the points the kernel made move, at most
/// [`SLIVER_SHARE`] of the result's size: a point at an operand's own corner stays, so an operand's small features
/// are kept. Returns the sources of the polygons left.
fn dissolve_slivers(mesh: &mut Mesh, sources: Vec<Source>, a: &Mesh, b: &Mesh) -> Vec<Source> {
    let corners: std::collections::HashSet<[u32; 3]> = a.positions.iter().chain(&b.positions).map(|p| p.map(f32::to_bits)).collect();
    let fixed: Vec<bool> = mesh.positions.iter().map(|p| corners.contains(&p.map(f32::to_bits))).collect();
    let (lo, hi) = mesh.bounds();
    let size = (0..3).map(|c| (hi[c] - lo[c]).max(0.0).powi(2)).sum::<f32>().sqrt();
    crate::degenerate::dissolve(mesh, &fixed, size * SLIVER_SHARE).polygons.into_iter().map(|f| sources[f]).collect()
}

/// Triangles back into polygons: the edges between two triangles from the same input polygon dissolved, the longest
/// first, so where a hole stops a ring from closing the short edges are the ones left. Each polygon keeps its source,
/// and the triangles it was joined from as its own triangulation (`Mesh::diagonals`), so it is drawn as the kernel cut
/// it rather than clipped again.
fn join_by_source(positions: Vec<[f32; 3]>, triangles: Vec<Vec<u32>>, sources: &[Source]) -> (Mesh, Vec<Source>) {
    let mut mesh = Mesh::new(positions, triangles);
    // The source rides through the dissolve in the smoothing groups, which a joined polygon takes from its first part.
    let code = |s: Source| match s {
        Source::A(f) => 2 * f as u32 + 1,
        Source::B(f) => 2 * f as u32 + 2,
        Source::None => 0,
    };
    mesh.smoothing = sources.iter().map(|&s| code(s)).collect();
    let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, p) in mesh.polygons.iter().enumerate() {
        for k in 0..3 {
            let (u, v) = (p[k], p[(k + 1) % 3]);
            faces.entry((u.min(v), u.max(v))).or_default().push(f);
        }
    }
    let length = |&(u, v): &(u32, u32)| (0..3).map(|c| (mesh.positions[u as usize][c] - mesh.positions[v as usize][c]).powi(2)).sum::<f32>();
    let mut inner: Vec<(u32, u32)> =
        faces.iter().filter(|(_, fs)| matches!(fs.as_slice(), &[f, g] if sources[f] == sources[g] && sources[f] != Source::None)).map(|(&e, _)| e).collect();
    inner.sort_by(|x, y| length(y).total_cmp(&length(x)).then(x.cmp(y)));
    mesh.dissolve_edges_in_order(&inner);
    let back = |c: u32| match c {
        0 => Source::None,
        c if c % 2 == 1 => Source::A(((c - 1) / 2) as usize),
        c => Source::B(((c - 2) / 2) as usize),
    };
    let joined: Vec<Source> = mesh.smoothing.iter().map(|&c| back(c)).collect();
    mesh.smoothing = Vec::new();
    // Each polygon's triangulation: the dissolved edges between two of its corners, when they are exactly its n − 3.
    let left: std::collections::HashSet<(u32, u32)> =
        mesh.polygons.iter().flat_map(|p| (0..p.len()).map(move |k| (p[k].min(p[(k + 1) % p.len()]), p[k].max(p[(k + 1) % p.len()])))).collect();
    let mut by_corner: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for &(u, v) in inner.iter().filter(|e| !left.contains(e)) {
        by_corner.entry(u).or_default().push((u, v));
    }
    let diagonals: Vec<Vec<[u32; 2]>> = mesh
        .polygons
        .iter()
        .map(|p| {
            if p.len() <= 3 {
                return Vec::new();
            }
            let at: HashMap<u32, u32> = p.iter().enumerate().map(|(k, &v)| (v, k as u32)).collect();
            let found: Vec<[u32; 2]> =
                p.iter().flat_map(|v| by_corner.get(v).into_iter().flatten()).filter_map(|&(u, v)| Some([*at.get(&u)?, *at.get(&v)?])).collect();
            if found.len() == p.len() - 3 { found } else { Vec::new() }
        })
        .collect();
    // In the inputs' order: the first mesh's polygons as it numbers them, then the second's. Smoothing groups are dealt
    // in polygon order ([`regroup`]), and in the kernel's order Max's box less a ball took other bits than Max's.
    let rank = |s: Source| match s {
        Source::A(f) => (0, f),
        Source::B(f) => (1, f),
        Source::None => (2, 0),
    };
    let mut order: Vec<usize> = (0..mesh.polygons.len()).collect();
    order.sort_by_key(|&f| rank(joined[f]));
    mesh.polygons = order.iter().map(|&f| std::mem::take(&mut mesh.polygons[f])).collect();
    let joined: Vec<Source> = order.iter().map(|&f| joined[f]).collect();
    let mut diagonals = diagonals;
    if diagonals.iter().any(|d| !d.is_empty()) {
        mesh.diagonals = order.iter().map(|&f| std::mem::take(&mut diagonals[f])).collect();
    }
    (mesh, joined)
}

/// Each result polygon's material id, smoothing groups (dealt again: [`regroup`]) and map corners, from the input
/// polygon it lies in (`sources`); `finder_a` and `finder_b` are `a`'s and `b`'s, for blending a polygon's map corners.
fn attribute(mesh: &mut Mesh, sources: &[Source], a: &Mesh, b: &Mesh, finder_a: &Finder, finder_b: &Finder) {
    let from = |s: &Source| -> Option<(&Mesh, usize)> {
        match *s {
            Source::A(f) => Some((a, f)),
            Source::B(f) => Some((b, f)),
            Source::None => None,
        }
    };
    let finder_of = |m: &Mesh| if std::ptr::eq(m, a) { finder_a } else { finder_b };
    if !a.materials.is_empty() || !b.materials.is_empty() {
        mesh.materials = sources.iter().map(|s| from(s).map_or(0, |(m, f)| m.material(f))).collect();
    }
    if !a.smoothing.is_empty() || !b.smoothing.is_empty() {
        mesh.smoothing = sources.iter().map(|s| from(s).map_or(0, |(m, f)| m.smoothing.get(f).copied().unwrap_or(0))).collect();
        regroup(mesh, sources);
    }
    // Map channels: channel 1, then every numbered channel either side has.
    let blend = |m: &Mesh, channel: Option<&MapChannel>, f: usize, q: [f32; 3]| -> [f32; 2] {
        let Some(map) = channel.filter(|c| c.faces.len() == m.polygons.len()) else { return [0.0, 0.0] };
        let p = &m.polygons[f];
        let face = &map.faces[f];
        let (k, w) = finder_of(m).weights(f, q);
        let mut out = [0.0f32; 2];
        for i in 0..3 {
            let uv = map.coords[face[k[i]] as usize];
            out[0] += uv[0] * w[i];
            out[1] += uv[1] * w[i];
        }
        let _ = p;
        out
    };
    let build = |pick: &dyn Fn(&Mesh) -> Option<&MapChannel>, mesh: &Mesh| -> MapChannel {
        let mut coords: Vec<[f32; 2]> = Vec::new();
        let mut index: HashMap<(u32, [u32; 2]), u32> = HashMap::new();
        let faces = mesh
            .polygons
            .iter()
            .zip(sources)
            .map(|(p, s)| {
                p.iter()
                    .map(|&v| {
                        let uv = from(s).map_or([0.0, 0.0], |(m, f)| blend(m, pick(m), f, mesh.positions[v as usize]));
                        *index.entry((v, uv.map(f32::to_bits))).or_insert_with(|| {
                            coords.push(uv);
                            coords.len() as u32 - 1
                        })
                    })
                    .collect()
            })
            .collect();
        MapChannel { coords, faces }
    };
    if a.uvs.is_some() || b.uvs.is_some() {
        let uvs = build(&|m: &Mesh| m.uvs.as_ref(), mesh);
        mesh.uvs = Some(uvs);
    }
    let mut numbers: Vec<u16> = a.channels.iter().chain(&b.channels).map(|(n, _)| *n).collect();
    numbers.sort_unstable();
    numbers.dedup();
    let channels: Vec<(u16, MapChannel)> =
        numbers.into_iter().map(|n| (n, build(&|m: &Mesh| m.channels.iter().find(|(c, _)| *c == n).map(|(_, c)| c), mesh))).collect();
    mesh.channels = channels;
    // Given normals (Smart Bevel's) carried onto the polygons kept, blended at each corner from the source polygon's as its
    // map is; the faces the cut makes have none and shade by their smoothing groups. Max 2027's Boolean keeps a bevel's
    // rounding too (3dsmaxbatch, 2026-12-13: corners 12.5° off their faces before a cut, 10.6° after; a TV, its
    // rear housing's 4-segment bevel shaded as facets once its vents were cut).
    let has_normals = |m: &Mesh| m.normals.len() == m.polygons.len() && m.normals.iter().any(|n| !n.is_empty());
    if has_normals(a) || has_normals(b) {
        let given = |m: &Mesh, f: usize, q: [f32; 3]| -> Option<[f32; 3]> {
            let normals = m.normals.get(f).filter(|n| n.len() == m.polygons[f].len() && m.normals.len() == m.polygons.len())?;
            let (k, w) = finder_of(m).weights(f, q);
            let mut s = [0.0f32; 3];
            for i in 0..3 {
                let n = normals[k[i]];
                s = [s[0] + n[0] * w[i], s[1] + n[1] * w[i], s[2] + n[2] * w[i]];
            }
            let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
            (l > 0.0).then(|| s.map(|c| c / l))
        };
        mesh.normals = mesh
            .polygons
            .iter()
            .zip(sources)
            .map(|(p, s)| match from(s) {
                Some((m, f)) => p.iter().map(|&v| given(m, f, mesh.positions[v as usize])).collect::<Option<Vec<_>>>().unwrap_or_default(),
                None => Vec::new(),
            })
            .collect();
    }
}

/// Smoothing groups dealt again, as 3ds Max's Boolean deals them (boolean-2027: BoolSubtract's box
/// comes back as groups 1, 1, 4, 4, 2, 2 and the ball's hollow as 1).
/// Polygons sharing an edge and a group, and coming from the same mesh, are one smooth patch; an
/// edge where the two meshes meet is always hard, even when their groups had a bit in common (the
/// box's front face and the cylinder's sides were both group 8, and a tunnel wall would otherwise
/// smooth into the face it passes through). Each patch then takes the lowest group no patch it
/// meets (across a hard edge or at a corner) holds, patches taken in polygon order. A polygon in no group stays in none.
fn regroup(mesh: &mut Mesh, sources: &[Source]) {
    let side = |f: usize| match sources.get(f) {
        Some(Source::A(_)) => 0u8,
        Some(Source::B(_)) => 1,
        _ => 2,
    };
    let count = mesh.polygons.len();
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, p) in mesh.polygons.iter().enumerate() {
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(f);
        }
    }
    let mut parent: Vec<usize> = (0..count).collect();
    fn root(parent: &mut [usize], mut f: usize) -> usize {
        while parent[f] != f {
            parent[f] = parent[parent[f]];
            f = parent[f];
        }
        f
    }
    let smooth = |f: usize, g: usize| side(f) == side(g) && side(f) != 2 && mesh.smoothing[f] & mesh.smoothing[g] != 0;
    let mut hard: Vec<(usize, usize)> = Vec::new();
    for faces in by_edge.values() {
        for (i, &f) in faces.iter().enumerate() {
            for &g in &faces[i + 1..] {
                if f == g {
                    continue;
                }
                if smooth(f, g) {
                    let (rf, rg) = (root(&mut parent, f), root(&mut parent, g));
                    parent[rf.max(rg)] = rf.min(rg);
                } else {
                    hard.push((f, g));
                }
            }
        }
    }
    let patch: Vec<usize> = (0..count).map(|f| root(&mut parent, f)).collect();
    // Polygons that share only a corner are smoothed together too when they share a group (as
    // `render_buffers` and Max average a corner's normals), so patches meeting at a corner are
    // neighbours as well as patches across a hard edge.
    let mut at_corner: HashMap<u32, Vec<usize>> = HashMap::new();
    for (f, p) in mesh.polygons.iter().enumerate() {
        for &v in p {
            let list = at_corner.entry(v).or_default();
            if !list.contains(&patch[f]) {
                list.push(patch[f]);
            }
        }
    }
    let mut beside: HashMap<usize, Vec<usize>> = HashMap::new();
    let pairs = hard
        .iter()
        .map(|&(f, g)| (patch[f], patch[g]))
        .chain(at_corner.values().flat_map(|list| list.iter().enumerate().flat_map(move |(i, &p)| list[i + 1..].iter().map(move |&q| (p, q)))));
    for (pf, pg) in pairs {
        if pf != pg {
            beside.entry(pf).or_default().push(pg);
            beside.entry(pg).or_default().push(pf);
        }
    }
    let mut group: HashMap<usize, u32> = HashMap::new();
    let mut out = vec![0u32; count];
    for f in 0..count {
        if mesh.smoothing[f] == 0 {
            continue;
        }
        let p = patch[f];
        let bit = match group.get(&p) {
            Some(&bit) => bit,
            None => {
                let taken = beside.get(&p).map_or(0, |list| list.iter().filter_map(|q| group.get(q)).fold(0, |acc, b| acc | b));
                let bit = (0..32).map(|k| 1u32 << k).find(|b| taken & b == 0).unwrap_or(1);
                group.insert(p, bit);
                bit
            }
        };
        out[f] = bit;
    }
    mesh.smoothing = out;
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The triangle of polygon `f` (corner indices) holding `q` best, with `q`'s weights in it.
fn barycentric(m: &Mesh, f: usize, triangles: &[[u32; 3]], q: [f32; 3]) -> ([usize; 3], [f32; 3]) {
    let p = &m.polygons[f];
    let at = |k: usize| m.positions[p[k] as usize];
    let mut best = ([0, 0, 0], [1.0, 0.0, 0.0], f32::MIN);
    for &t in triangles {
        let k = t.map(|i| i as usize);
        let (a, b, c) = (at(k[0]), at(k[1]), at(k[2]));
        let n = cross(sub(b, a), sub(c, a));
        let area = dot(n, n);
        if area <= 0.0 {
            continue;
        }
        let wa = dot(cross(sub(b, q), sub(c, q)), n) / area;
        let wb = dot(cross(sub(c, q), sub(a, q)), n) / area;
        let w = [wa, wb, 1.0 - wa - wb];
        let worst = w[0].min(w[1]).min(w[2]);
        if worst > best.2 {
            best = (k, w, worst);
        }
    }
    (best.0, best.1)
}

/// Where a point lies in an input polygon, for blending its map corners: each polygon's triangulation made the first time
/// it is asked for (a polygon a Boolean left with a hundred corners round its holes is asked for once per corner of every
/// result polygon in it, and ear clipping it each time cost more than the Boolean). Polystrata's results were also found
/// back in their input polygons by position here; Manifold names them.
struct Finder<'a> {
    mesh: &'a Mesh,
    triangles: Vec<std::sync::OnceLock<Vec<[u32; 3]>>>,
}

impl<'a> Finder<'a> {
    fn new(mesh: &'a Mesh) -> Self {
        Self { mesh, triangles: (0..mesh.polygons.len()).map(|_| std::sync::OnceLock::new()).collect() }
    }

    fn triangles(&self, f: usize) -> &[[u32; 3]] {
        self.triangles[f].get_or_init(|| self.mesh.polygon_triangles(f))
    }

    /// Where `q` lies in polygon `f`: a triangle of it, as corners, and the weights there.
    fn weights(&self, f: usize, q: [f32; 3]) -> ([usize; 3], [f32; 3]) {
        barycentric(self.mesh, f, self.triangles(f), q)
    }
}

/// What 3ds Max's Boolean modifier (2024 and later) does with one of its operands, each applied
/// in turn to what the ones before it left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperandOperation {
    Union,
    Subtract,
    Intersect,
    /// The operand's polygons added as they are, nothing cut.
    Attach,
    /// Max's Insert: the base less the operand, and the operand whole beside it, two pieces (boolean-ops, Max 2027 in
    /// 3dsmaxbatch: a 50 box less a ball r 20 on its side, 108512.2 and the ball's 32975.5, each closed).
    Insert,
    /// Max's Split: the base cut in two where the operand meets it, the base less the operand and the two's overlap, two
    /// pieces (108512.2 and 16487.8).
    Split,
    /// Max's Merge: all three, the base less the operand, the overlap, and the operand less the base, each a closed piece
    /// (108512.2, 16487.8, 16487.8): the union with the walls inside it kept.
    Merge,
}

impl OperandOperation {
    pub fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "union" => Ok(Self::Union),
            "subtract" => Ok(Self::Subtract),
            "intersect" => Ok(Self::Intersect),
            "attach" => Ok(Self::Attach),
            "insert" => Ok(Self::Insert),
            "split" => Ok(Self::Split),
            "merge" => Ok(Self::Merge),
            other => Err(format!("no Boolean operation \"{other}\"")),
        }
    }
}

/// `mesh` moved by `matrix`: a 4×4 matrix as three.js keeps `elements`, column by column. A
/// matrix that mirrors turns the polygons round, so the surface still faces out.
pub fn placed(mesh: &Mesh, matrix: &[f32]) -> Result<Mesh, String> {
    let [m0, m1, m2, _, m4, m5, m6, _, m8, m9, m10, _, m12, m13, m14, _]: [f32; 16] =
        matrix.try_into().map_err(|_| format!("an operand's matrix has 16 numbers, not {}", matrix.len()))?;
    let mut out = mesh.clone();
    for p in &mut out.positions {
        let [x, y, z] = *p;
        *p = [m0 * x + m4 * y + m8 * z + m12, m1 * x + m5 * y + m9 * z + m13, m2 * x + m6 * y + m10 * z + m14];
    }
    let determinant = m0 * (m5 * m10 - m9 * m6) - m4 * (m1 * m10 - m9 * m2) + m8 * (m1 * m6 - m5 * m2);
    if determinant < 0.0 {
        let all = vec![true; out.polygons.len()];
        crate::kernel::flip_polygons(&mut out, &all);
    }
    Ok(out)
}

/// `base` with one operand of a Boolean modifier applied, the operand already in `base`'s object
/// space ([`placed`]). Each polygon keeps its own material id, smoothing and mapping, the
/// operand's included (Max's Apply Operand Material). Two meshes whose boxes do not meet are not
/// handed to the kernel: a subtract leaves the base as it was, an intersect leaves nothing.
pub fn with_operand(base: &crate::poly::Poly, operand: &Mesh, operation: OperandOperation) -> Result<crate::poly::Poly, String> {
    Ok(operand_step(base, operand, operation)?.0)
}

/// [`with_operand`], and the result polygons' sources when the kernel made it (`None` when an operand was attached,
/// or passed by: the base, the operand or nothing as it was).
fn operand_step(base: &crate::poly::Poly, operand: &Mesh, operation: OperandOperation) -> Result<(crate::poly::Poly, Option<Vec<Source>>), String> {
    use crate::poly::Poly;
    // Insert, Split and Merge: pieces of the plain operations side by side, each closed, sharing no points.
    if matches!(operation, OperandOperation::Insert | OperandOperation::Split | OperandOperation::Merge) {
        let whole = |m: &Mesh| (Poly::new(m.clone()), Some((0..m.polygons.len()).map(Source::B).collect::<Vec<_>>()));
        let mut pieces = vec![operand_step(base, operand, OperandOperation::Subtract)?];
        match operation {
            OperandOperation::Insert => pieces.push(whole(operand)),
            _ => pieces.push(operand_step(base, operand, OperandOperation::Intersect)?),
        }
        if operation == OperandOperation::Merge {
            // The operand less the base: the operand comes first there, so its sources say A where they mean the operand.
            let (rest, sources) = operand_step(&Poly::new(operand.clone()), &base.mesh, OperandOperation::Subtract)?;
            let swapped = sources.map(|s| {
                s.into_iter()
                    .map(|s| match s {
                        Source::A(f) => Source::B(f),
                        Source::B(f) => Source::A(f),
                        Source::None => Source::None,
                    })
                    .collect()
            });
            pieces.push((rest, swapped));
        }
        let mut out = Poly::new(Mesh::new(Vec::new(), Vec::new()));
        let mut sources: Option<Vec<Source>> = Some(Vec::new());
        for (piece, from) in pieces {
            if piece.mesh.polygons.is_empty() {
                continue;
            }
            sources = match (sources, from) {
                (Some(mut all), Some(from)) if from.len() == piece.mesh.polygons.len() => {
                    all.extend(from);
                    Some(all)
                }
                _ => None,
            };
            if out.mesh.polygons.is_empty() {
                out = piece;
            } else {
                out.attach(&piece);
            }
        }
        return Ok((out, sources));
    }
    // Added as they are, the groups dealt again as a cut deals them (boolean-2027's BoolAttach).
    let attached = |base: &Poly| {
        let mut out = base.clone();
        out.attach(&Poly::new(operand.clone()));
        let count = base.mesh.polygons.len();
        if out.mesh.smoothing.len() == out.mesh.polygons.len() {
            let sources: Vec<Source> = (0..out.mesh.polygons.len()).map(|f| if f < count { Source::A(f) } else { Source::B(f - count) }).collect();
            regroup(&mut out.mesh, &sources);
        }
        out
    };
    let (a, b) = (&base.mesh, operand);
    let operation = match operation {
        OperandOperation::Attach => return Ok((attached(base), None)),
        OperandOperation::Insert | OperandOperation::Split | OperandOperation::Merge => unreachable!("handled above"),
        OperandOperation::Union => Operation::Union,
        OperandOperation::Subtract => Operation::Subtract,
        OperandOperation::Intersect => Operation::Intersect,
    };
    let nothing = || Poly::new(Mesh::new(Vec::new(), Vec::new()));
    if a.polygons.is_empty() || b.polygons.is_empty() {
        return Ok((
            match operation {
                Operation::Union if a.polygons.is_empty() => Poly::new(b.clone()),
                Operation::Union | Operation::Subtract => base.clone(),
                Operation::Intersect => nothing(),
            },
            None,
        ));
    }
    let ((alo, ahi), (blo, bhi)) = (a.bounds(), b.bounds());
    if (0..3).any(|c| ahi[c] < blo[c] || bhi[c] < alo[c]) {
        return Ok((
            match operation {
                Operation::Union => attached(base),
                Operation::Subtract => base.clone(),
                Operation::Intersect => nothing(),
            },
            None,
        ));
    }
    if !is_closed(b) {
        return Err("the operand is not a closed surface".into());
    }
    if !is_closed(a) {
        return Err("the mesh below is not a closed surface".into());
    }
    let (mesh, sources) = boolean(a, b, operation)?;
    Ok((Poly::new(mesh), Some(sources)))
}

/// A seam's piece, as two points: what a Boolean modifier passes from one operand to the next, since each result is
/// numbered anew and a later cut can split an edge.
pub type SeamSegment = [[f32; 3]; 2];

/// What [`with_operand_seam`] gives: the result, its seam as vertex pairs, and as segments for the next operand.
pub type SeamStep = (crate::poly::Poly, Vec<[u32; 2]>, Vec<SeamSegment>);

/// [`with_operand`] as a Boolean modifier runs its operands for an editor (Max's Boolean since 2024 passes its
/// intersection edges up, for a Chamfer above to take): the result, and its seam, the edges where the operands' surfaces
/// meet, as vertex pairs and as segments for the next operand. `seam` is the seam the operands before this one left
/// (none for the first: a selection from below the modifier is not part of it). With `clean`, the result is tidied the
/// way Blender's exact Boolean tidies before a Bevel: each input polygon's pieces joined back into as few polygons as
/// its holes allow (the longest cuts dissolved first, so the bridges kept are short), and points on a straight run that
/// only two edges meet dissolved, the seam's corners kept.
pub fn with_operand_seam(base: &crate::poly::Poly, operand: &Mesh, operation: OperandOperation, clean: bool, seam: &[SeamSegment]) -> Result<SeamStep, String> {
    let (poly, sources) = operand_step(base, operand, operation)?;
    let mut mesh = poly.mesh;
    let size = {
        let (lo, hi) = mesh.bounds();
        (0..3).map(|c| (hi[c] - lo[c]).max(0.0)).fold(0.0f32, f32::max).max(1e-6)
    };
    let tolerance = size * 1e-5;
    // The seam: the carried one found again, and where this operand's polygons meet the base's.
    let mut edges = seam_edges(&mesh, seam, tolerance);
    if let Some(sources) = &sources {
        let mut owner: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (f, p) in mesh.polygons.iter().enumerate() {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                owner.entry((a.min(b), a.max(b))).or_default().push(f);
            }
        }
        for (&e, fs) in &owner {
            if let [f, g] = fs[..]
                && matches!((sources[f], sources[g]), (Source::A(_), Source::B(_)) | (Source::B(_), Source::A(_)))
            {
                edges.insert(e);
            }
        }
        if clean {
            join_pieces(&mut mesh, sources, &edges);
        }
    }
    if clean {
        dissolve_straight(&mut mesh, &mut edges);
    }
    let segments: Vec<SeamSegment> = edges.iter().map(|&(a, b)| [mesh.positions[a as usize], mesh.positions[b as usize]]).collect();
    let mut pairs: Vec<[u32; 2]> = edges.into_iter().map(|(a, b)| [a, b]).collect();
    pairs.sort_unstable();
    Ok((crate::poly::Poly::new(mesh), pairs, segments))
}

/// The edges of `mesh` lying along `seam`'s segments: both ends within `tolerance` of one segment.
fn seam_edges(mesh: &Mesh, seam: &[SeamSegment], tolerance: f32) -> std::collections::HashSet<(u32, u32)> {
    let mut found = std::collections::HashSet::new();
    if seam.is_empty() {
        return found;
    }
    let near = |p: [f32; 3], [a, b]: &SeamSegment| {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        let t = if l2 > 0.0 { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1] + (p[2] - a[2]) * d[2]) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let q = [a[0] + d[0] * t - p[0], a[1] + d[1] * t - p[1], a[2] + d[2] * t - p[2]];
        q[0] * q[0] + q[1] * q[1] + q[2] * q[2] <= tolerance * tolerance
    };
    for p in &mesh.polygons {
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            let (pa, pb) = (mesh.positions[a as usize], mesh.positions[b as usize]);
            if seam.iter().any(|s| near(pa, s) && near(pb, s)) {
                found.insert((a.min(b), a.max(b)));
            }
        }
    }
    found
}

/// Each input polygon's pieces joined again: an edge between two pieces of one source polygon that lie in one plane is
/// dissolved, the longest first, so the edges left (where joining would close a ring round a hole) are the short ones.
fn join_pieces(mesh: &mut Mesh, sources: &[Source], seam: &std::collections::HashSet<(u32, u32)>) {
    let mut owner: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, p) in mesh.polygons.iter().enumerate() {
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            owner.entry((a.min(b), a.max(b))).or_default().push(f);
        }
    }
    let normal = |f: usize| {
        let n = crate::poly::polygon_normal(&mesh.positions, &mesh.polygons[f]);
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 0.0 { n.map(|c| c / l) } else { n }
    };
    let length = |(a, b): (u32, u32)| {
        let (p, q) = (mesh.positions[a as usize], mesh.positions[b as usize]);
        (0..3).map(|c| (p[c] - q[c]).powi(2)).sum::<f32>()
    };
    let mut inside: Vec<(u32, u32)> = owner
        .iter()
        .filter(|(e, fs)| {
            if seam.contains(e) {
                return false;
            }
            let [f, g] = fs[..] else { return false };
            let same = match (sources.get(f), sources.get(g)) {
                (Some(Source::A(x)), Some(Source::A(y))) | (Some(Source::B(x)), Some(Source::B(y))) => x == y,
                _ => false,
            };
            let (m, n) = (normal(f), normal(g));
            same && m[0] * n[0] + m[1] * n[1] + m[2] * n[2] > 1.0 - 1e-6
        })
        .map(|(&e, _)| e)
        .collect();
    inside.sort_by(|&x, &y| length(y).total_cmp(&length(x)).then(x.cmp(&y)));
    mesh.dissolve_edges_in_order(&inside);
}

/// Points that only two edges meet, on a straight run (within a ten-thousandth of a radian), taken out of the
/// polygons through them: the pieces a cut left along a straight edge. A point where a seam edge meets one that is
/// not stays, as the seam's own corner. Two seam edges joined are one seam edge.
pub(crate) fn dissolve_straight(mesh: &mut Mesh, seam: &mut std::collections::HashSet<(u32, u32)>) {
    let mut neighbours: Vec<std::collections::BTreeSet<u32>> = vec![Default::default(); mesh.positions.len()];
    for p in &mesh.polygons {
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            neighbours[a as usize].insert(b);
            neighbours[b as usize].insert(a);
        }
    }
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    // The polygons through each point, and how many corners each has left.
    let mut through: Vec<Vec<usize>> = vec![Vec::new(); mesh.positions.len()];
    for (f, p) in mesh.polygons.iter().enumerate() {
        for &v in p {
            through[v as usize].push(f);
        }
    }
    let mut left: Vec<usize> = mesh.polygons.iter().map(Vec::len).collect();
    let mut gone = vec![false; mesh.positions.len()];
    for v in 0..mesh.positions.len() {
        let list: Vec<u32> = neighbours[v].iter().copied().collect();
        let [a, b] = list[..] else { continue };
        if gone[a as usize] || gone[b as usize] {
            continue;
        }
        let v32 = v as u32;
        let (sa, sb) = (seam.contains(&key(a, v32)), seam.contains(&key(v32, b)));
        if sa != sb {
            continue;
        }
        let (p, q, r) = (mesh.positions[a as usize], mesh.positions[v], mesh.positions[b as usize]);
        let (u, w) = ([q[0] - p[0], q[1] - p[1], q[2] - p[2]], [r[0] - q[0], r[1] - q[1], r[2] - q[2]]);
        let (lu, lw) = ((u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt(), (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt());
        if lu == 0.0 || lw == 0.0 {
            continue;
        }
        let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let sine = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() / (lu * lw);
        if sine > 1e-4 || u[0] * w[0] + u[1] * w[1] + u[2] * w[2] < 0.0 {
            continue;
        }
        // Every polygon through it keeps three corners after.
        if through[v].iter().any(|&f| left[f] <= 3) {
            continue;
        }
        for &f in &through[v] {
            left[f] -= 1;
        }
        gone[v] = true;
        if sa {
            seam.remove(&key(a, v32));
            seam.remove(&key(v32, b));
            seam.insert(key(a, b));
        }
        neighbours[a as usize].remove(&v32);
        neighbours[a as usize].insert(b);
        neighbours[b as usize].remove(&v32);
        neighbours[b as usize].insert(a);
    }
    if !gone.iter().any(|&g| g) {
        return;
    }
    let kept: Vec<Vec<usize>> = mesh.polygons.iter().map(|p| (0..p.len()).filter(|&k| !gone[p[k] as usize]).collect()).collect();
    for map in mesh.maps_mut() {
        for (face, ks) in map.faces.iter_mut().zip(&kept) {
            *face = ks.iter().map(|&k| face.get(k).copied().unwrap_or(0)).collect();
        }
    }
    for (f, ks) in kept.iter().enumerate() {
        if ks.len() != mesh.polygons[f].len() {
            if let Some(d) = mesh.diagonals.get_mut(f) {
                d.clear();
            }
            mesh.polygons[f] = ks.iter().map(|&k| mesh.polygons[f][k]).collect();
        }
    }
    // The points taken out go, the rest numbered down, the seam with them.
    let mut number = vec![u32::MAX; mesh.positions.len()];
    let mut positions = Vec::with_capacity(mesh.positions.len());
    for (v, p) in mesh.positions.iter().enumerate() {
        if !gone[v] {
            number[v] = positions.len() as u32;
            positions.push(*p);
        }
    }
    mesh.positions = positions;
    for p in &mut mesh.polygons {
        for v in p.iter_mut() {
            *v = number[*v as usize];
        }
    }
    *seam = seam.iter().map(|&(a, b)| key(number[a as usize], number[b as usize])).collect();
}

/// What is wrong with a mesh going into a Boolean, when something is: pieces turned inside out (a negative volume),
/// and polygons drawn with triangles folded against them (a Chamfer's folds, an earlier failed cut).
fn faulty(m: &Mesh) -> Option<String> {
    let mut parent: Vec<usize> = (0..m.positions.len()).collect();
    fn root(parent: &mut [usize], mut v: usize) -> usize {
        while parent[v] != v {
            parent[v] = parent[parent[v]];
            v = parent[v];
        }
        v
    }
    for p in &m.polygons {
        for w in p.windows(2) {
            let (x, y) = (root(&mut parent, w[0] as usize), root(&mut parent, w[1] as usize));
            parent[x] = y;
        }
    }
    let mut volumes: HashMap<usize, f64> = HashMap::new();
    let mut folded = 0;
    for (f, p) in m.polygons.iter().enumerate() {
        let r = root(&mut parent, p[0] as usize);
        let q = |i: u32| m.positions[i as usize].map(f64::from);
        let v: f64 = (1..p.len() - 1)
            .map(|k| {
                let (a, b, c) = (q(p[0]), q(p[k]), q(p[k + 1]));
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
            })
            .sum();
        *volumes.entry(r).or_default() += v;
        folded += m.polygon_triangles(f).into_iter().filter(|&t| m.turned_back(f, t)).count();
    }
    let inside_out = volumes.values().filter(|&&v| v < 0.0).count();
    let mut said = Vec::new();
    if inside_out > 0 {
        said.push(format!("has {inside_out} of its {} pieces inside out (a negative volume)", volumes.len()));
    }
    if folded > 0 {
        said.push(format!("has {folded} triangles folded against their polygons (a fold made before the Boolean, as a Chamfer whose amount crosses makes)"));
    }
    (!said.is_empty()).then(|| said.join(" and "))
}

#[cfg(test)]
mod fault_tests {
    use super::*;

    fn block(l: f32, at: [f32; 3]) -> Mesh {
        let mut b = crate::primitives::Primitive::from_json(&serde_json::json!({ "type": "box", "length": l, "width": l, "height": l })).unwrap().build();
        for p in &mut b.positions {
            *p = [p[0] + at[0], p[1] + at[1], p[2] + at[2]];
        }
        b
    }

    /// A subtraction by an arrayed cutter, two pieces in one mesh, takes both pieces out (polystrata, the kernel before
    /// Manifold, gave back the cutter's own shape or the base untouched for such cutters: a TV and mouse,
    /// 2026-12-13).
    #[test]
    fn an_arrayed_cutter_takes_out_every_piece() {
        let a = block(10.0, [0.0, 0.0, 0.0]);
        let mut b = block(4.0, [3.0, 3.0, 8.0]);
        let second = block(4.0, [-3.0, -3.0, 8.0]);
        let offset = b.positions.len() as u32;
        b.positions.extend(second.positions);
        b.polygons.extend(second.polygons.into_iter().map(|p| p.into_iter().map(|v| v + offset).collect::<Vec<_>>()));
        let (out, _) = boolean(&a, &b, Operation::Subtract).unwrap();
        let volume: f64 = out
            .triangles()
            .chunks(3)
            .map(|t| {
                let q = |i: u32| out.positions[i as usize].map(f64::from);
                let (p, r, s) = (q(t[0]), q(t[1]), q(t[2]));
                (p[0] * (r[1] * s[2] - r[2] * s[1]) - p[1] * (r[0] * s[2] - r[2] * s[0]) + p[2] * (r[0] * s[1] - r[1] * s[0])) / 6.0
            })
            .sum();
        assert!(is_closed(&out) && (volume - 936.0).abs() < 1e-3, "volume {volume}");
    }

    /// A Boolean's refusal names an input turned inside out (a TV, 2026-12-12: an operand folded by its own
    /// Chamfer failed a union, and the refusal pointed at a plane).
    #[test]
    fn faulty_inputs_are_named() {
        let good = block(10.0, [0.0, 0.0, 0.0]);
        assert_eq!(faulty(&good), None);
        let mut turned = good.clone();
        for p in &mut turned.polygons {
            p.reverse();
        }
        assert!(faulty(&turned).is_some_and(|f| f.contains("1 of its 1 pieces inside out")), "{:?}", faulty(&turned));
    }
}
