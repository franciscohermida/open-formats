//! Smart Bevel (Max 2027): chosen edges rounded to a Width measured from the edge, with limits that keep the bevel
//! from crossing itself. Built on the Chamfer's strips and corners, with what Max's Smart Bevel does differently,
//! measured in Max 2027 (2026-12-13):
//!
//! - Width is the distance from the sharp edge to the flat cut, so along each face the cut lands Width / sin(θ/2) from
//!   the edge, θ the angle inside the solid (W 10 on a box: 14.142; W 5 beside a 60° edge: 10; beside 120°: 5.774).
//!   One segment, or depth 0, is the Chamfer's flat cut at that amount, Tri's corners (a box: 24 points, 26 polygons,
//!   the same volume).
//! - The profile is a blend by depth from straight (0) to a circular arc (0.5) to the square corner path (1), point
//!   by point (`chamfer::smart_across`); measured at depths −0.25 to 1, to the fourth decimal.
//!
//! Its own, after six models whose Chamfer folded at a union's seams (2026-12-13):
//!
//! - Coplanar pieces meeting over an unchosen edge (a Boolean's slivers) are joined first, the longest edges first,
//!   so the bevel's offsets cross whole faces rather than stopping at each sliver.
//! - Where the result folds or opens, the chosen edges near the fault are given half their width and it is built
//!   again, up to eight times (Max's Safe Width Limit and binary search do this its own way); what still faults is said.
//!
//! Not Max's yet: its corner patches (Max's three-segment corner is seven polygons; here the Chamfer's), Arc Cleanup,
//! its own limits by box, boundary, convexity and hard islands, the walk across curved neighbours, UVs.

use std::collections::{HashMap, HashSet};

use super::chamfer::{self, Chamfer};
use super::params::{self, ModifierSpec, SelectionUse};
use crate::Mesh;

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "smartbevel",
    label: "Smart Bevel",
    parameters: &[
        params::number("width", "Width", 0.1).length().at_least(0.0).hint("From the sharp edge to the flat cut"),
        params::integer("segments", "Segments", 1.0, 1.0, 100.0),
        params::number("depth", "Depth", 0.5).range(-0.5, 1.0).hint("0 flat, 0.5 round, 1 square; below 0 concave"),
        params::boolean("enableMinAngle", "Min Angle", false),
        params::number("minAngle", "Min Angle Value", 20.0).degrees(),
        params::boolean("enableMaxAngle", "Max Angle", false),
        params::number("maxAngle", "Max Angle Value", 30.0).degrees(),
        params::boolean("useMaterialOutput", "Material ID", false).hint("The faces the bevel makes take Material ID"),
        params::integer("materialID", "Material ID Value", 1.0, 1.0, 65535.0).hint("As Max shows it, from 1"),
        params::boolean("useUnsmoothedEdges", "Use Unsmoothed Edges", true)
            .hint("Only edges between faces that share no smoothing group: a cut cylinder's rim, not its facets"),
        params::boolean("useSafeWidthLimit", "Safe Width Limit", true).hint("Narrow the bevel where it would fold or cross"),
        params::number("smoothingThreshold", "Smoothing Threshold", 30.0).degrees(),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: None,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SmartBevel {
    pub width: f32,
    pub segments: usize,
    pub depth: f32,
    /// Only edges turned at least this much (radians).
    pub min_angle: Option<f32>,
    /// Only edges turned at most this much (radians).
    pub max_angle: Option<f32>,
    pub material: Option<u16>,
    pub limit: bool,
    pub smoothing: f32,
    /// Max's Use Unsmoothed Edges: only edges between polygons sharing no smoothing group (on by default, as Max's).
    pub unsmoothed: bool,
}

impl SmartBevel {
    /// Runs on `mesh`; `chosen` is the selection passed up, as vertex pairs (`None`: every edge, by the angles).
    pub fn run(&self, mesh: &mut Mesh, chosen: Option<&HashSet<(u32, u32)>>) -> Option<&'static str> {
        if self.width <= 0.0 {
            return None;
        }
        let picker = Chamfer {
            edges: None,
            amount: self.width,
            segments: self.segments,
            mitering: 1,
            depth: self.depth,
            open: false,
            limit: (self.min_angle.is_some() || self.max_angle.is_some()).then_some((self.min_angle, self.max_angle)),
            limit_effect: false,
            smooth: Some(self.smoothing),
            poly_curve: false,
            material: self.material,
            unbuilt: None,
            amounts: None,
            smart: true,
            kept: None,
        };
        let mut selected = picker.picked(mesh, chosen);
        // Max's default, Use Unsmoothed Edges: an edge between two polygons that share a smoothing group is a curved
        // surface's facet line, not a corner (a box less a cylinder: Max rounds the rim and the box's edges, never the
        // edges between the cylinder's facets; every edge was beveled, and the corner broke: 2026-12-13).
        // A selection passed up is taken as it is.
        if self.unsmoothed && chosen.is_none() && !mesh.smoothing.is_empty() {
            let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
            for (f, p) in mesh.polygons.iter().enumerate() {
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    faces.entry((a.min(b), a.max(b))).or_default().push(f);
                }
            }
            let group = |f: usize| mesh.smoothing.get(f).copied().unwrap_or(0);
            selected.retain(|e| !matches!(faces.get(e).map(Vec::as_slice), Some(&[f, g]) if group(f) & group(g) != 0));
        }
        if selected.is_empty() {
            return None;
        }
        let mut input = mesh.clone();
        join_flat(&mut input, &selected);
        // And the points left on a straight run that only two edges meet (where a box's segment line met a cut, its flat
        // pieces joined): gone, the chosen edges either side one (`selected` is renumbered with the mesh). The bevel is then
        // the same whatever the segment counts (2026-12-13: a box less a corner cylinder at 1 to 15 length
        // segments gave 15 different bevels, six of them folded or open).
        crate::boolean::dissolve_straight(&mut input, &mut selected);
        // The slivers along the chosen edges (a Boolean's, 1 to 40 µm wide) taken out: a bevel over them kept them, folded
        // or opened (2026-12-13).
        crate::degenerate::dissolve_along(&mut input, &mut selected, self.width * crate::degenerate::BEVEL_SHARE);
        // Each chosen edge's amount: Width over the cosine of half its turn (the angle between its faces' normals).
        let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (f, p) in input.polygons.iter().enumerate() {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                faces.entry((a.min(b), a.max(b))).or_default().push(f);
            }
        }
        let mut amounts: HashMap<(u32, u32), f32> = HashMap::new();
        for &e in &selected {
            let turn = match faces.get(&e).map(Vec::as_slice) {
                Some(&[f, g]) => {
                    let (m, n) = (chamfer::normal(&input, f), chamfer::normal(&input, g));
                    (m[0] * n[0] + m[1] * n[1] + m[2] * n[2]).clamp(-1.0, 1.0).acos()
                }
                _ => std::f32::consts::FRAC_PI_2,
            };
            // A knife edge (turned nearly back on itself) is capped at ten times the width.
            amounts.insert(e, self.width / (turn * 0.5).cos().max(0.1));
        }
        // Clamped before building (Blender's Clamp Overlap, per face): each polygon's largest share of its chosen edges'
        // amounts at which its inset outline stays simple, each edge then at the smaller share of its two faces. The
        // TV's front face, a band 5.3 mm high between two 12 mm chamfers, crossed; halving near the fold after building
        // wandered.
        //
        // A concave face whose inset would cross is first split into convex pieces by edges the bevel never takes and
        // never dissolves, as Max's Editable Poly holds a Boolean's cut face in simple pieces (2026-12-13: a
        // face cut like Swiss cheese, convex and concave in one big polygon, which Max solves by adding edges).
        // Each corner's inset point stays the whole face's, but the room is found
        // piece by piece, so a narrow neck narrows the edges beside it rather than every edge of the face. Split, the
        // monitor's chin and the mouse's button stopped folding and the TV kept more of its bevel; the Basin folded where
        // it had not, so what still folds split is built whole too, and the one with fewer faults kept.
        let (mut best, mut note, mut faults, _) = Self::shaped(&input, &selected, &picker, amounts.clone(), true, self.limit, true);
        if self.limit && !faults.is_empty() {
            let (out, n, found, _) = Self::shaped(&input, &selected, &picker, amounts.clone(), false, self.limit, true);
            if found.len() < faults.len() {
                (best, note, faults) = (out, n, found);
            }
        }
        // The faces narrower than the bevel between a chosen edge and the smooth surface beyond them taken into it, as Max
        // does (2026-12-13: a box less an 18-sided cylinder at its corner left a facet 0.39 wide beside a bevel
        // reaching 0.48; ours folded there, or narrowed with Safe Width on; Max's ran on across the next facet either way, as
        // ours now does: 108 polygons, Max's count, volume within 0.03 %). Kept when it faults no more than the bevel as it
        // was: taken everywhere, the Basin's flat bands 4 mm wide moved the walls sharing their corners and folded.
        let (mut merged, mut chosen, mut widths) = (input.clone(), selected.clone(), amounts.clone());
        collapse_narrow(&mut merged, &mut chosen, &mut widths);
        if merged.polygons.len() < input.polygons.len() {
            let splits: &[bool] = if faults.is_empty() { &[true] } else { &[true, false] };
            for &split in splits {
                let (out, n, found, _) = Self::shaped(&merged, &chosen, &picker, widths.clone(), split, self.limit, true);
                if found.len() <= faults.len() {
                    (best, note, faults) = (out, n, found);
                    break;
                }
            }
        }
        // Worked out with the flat pieces joined; the input's segment lines and its points on straight runs put back, as
        // Max keeps them (2026-12-13: a Bend above bends a segmented box at its lines).
        let reach = amounts.values().copied().fold(self.width, f32::max);
        let original = std::mem::replace(mesh, best);
        super::imprint::restore_lines(mesh, &original, reach);
        if !faults.is_empty() && !self.limit {
            Some("the bevel folds or opens: Safe Width Limit narrows it where it would")
        } else if !faults.is_empty() {
            Some("some of the bevel still folds or opens where it was narrowed eight times: a smaller width, or fewer edges there")
        } else {
            note.filter(|n| !n.starts_with("the amount is more than"))
        }
    }

    /// The bevel (`picker`'s, a Chamfer's settings) of `input` at `amounts`; with `limit` (Safe Width, or the Chamfer's
    /// Limit Effect), its faces split into convex pieces where their inset would cross (`split`), or each narrowed whole,
    /// then narrowed where it still folds or opens. With `normals`, Smart Bevel's given normals. The result, its note,
    /// where it faults, and the amounts it was built at.
    #[allow(clippy::type_complexity)]
    pub(super) fn shaped(
        input: &Mesh,
        selected: &HashSet<(u32, u32)>,
        picker: &Chamfer,
        mut amounts: HashMap<(u32, u32), f32>,
        split: bool,
        limit: bool,
        normals: bool,
    ) -> (Mesh, Option<&'static str>, Vec<[f32; 3]>, HashMap<(u32, u32), f32>) {
        let mut input = input.clone();
        let mut kept: HashSet<(u32, u32)> = HashSet::new();
        if limit {
            let mut share: HashMap<(u32, u32), f32> = HashMap::new();
            let mut splits: Vec<(usize, Vec<Vec<usize>>)> = Vec::new();
            for f in 0..input.polygons.len() {
                let n = input.polygons[f].len();
                let whole: Vec<usize> = (0..n).collect();
                // Judged by the pieces when split: a neck whose walls line up only touches itself in the whole face's
                // inset, but the edge splitting it turns round.
                let pieces = if split { convex_pieces(&input, f, &amounts) } else { vec![whole] };
                let rooms: Vec<(f32, Vec<usize>)> = pieces.iter().map(|piece| room_share(&input, f, piece, &amounts, split)).collect();
                if rooms.iter().all(|(s, _)| *s >= 1.0) {
                    continue;
                }
                let p = &input.polygons[f];
                for (s, sides) in rooms {
                    for side in sides {
                        let (a, b) = (p[side], p[(side + 1) % n]);
                        let e = (a.min(b), a.max(b));
                        if amounts.contains_key(&e) {
                            let x = share.entry(e).or_insert(1.0);
                            *x = x.min(s);
                        }
                    }
                }
                if pieces.len() > 1 {
                    for (i, piece) in pieces.iter().enumerate() {
                        for other in &pieces[i + 1..] {
                            for k in 0..piece.len() {
                                let (a, b) = (piece[k], piece[(k + 1) % piece.len()]);
                                if (0..other.len()).any(|j| other[j] == b && other[(j + 1) % other.len()] == a) {
                                    kept.insert((p[a].min(p[b]), p[a].max(p[b])));
                                }
                            }
                        }
                    }
                    splits.push((f, pieces));
                }
            }
            for (e, s) in share {
                if let Some(a) = amounts.get_mut(&e) {
                    *a *= s;
                }
            }
            split_polygons(&mut input, splits);
        }
        let kept = (!kept.is_empty()).then_some(kept);
        let build = |amounts: &HashMap<(u32, u32), f32>| -> (Mesh, Option<&'static str>) {
            let bevel =
                Chamfer { edges: Some(selected.iter().map(|&(a, b)| [a, b]).collect()), amounts: Some(amounts.clone()), kept: kept.clone(), ..picker.clone() };
            let mut out = input.clone();
            let (note, originals, strips) = bevel.run_counted(&mut out, None);
            if normals {
                out.normals = bevel_normals(&out, originals, strips);
            }
            (out, note)
        };
        let original = amounts.clone();
        let (mut best, mut note) = build(&amounts);
        let mut faults = faults_of(&best);
        let mut built = amounts.clone();
        if limit {
            let mut last_faults = faults.clone();
            for _ in 0..8 {
                if last_faults.is_empty() {
                    break;
                }
                let mut narrowed = amounts.clone();
                // The chosen edges near a fault, within two of their first amounts (measured by the amount as it is, an
                // edge narrowed dropped out before the crossing was gone: the TV's band). Narrowing a folded face's every
                // edge together, or gradually by distance, did worse on the Basin and the lid.
                let mut round: HashSet<(u32, u32)> = HashSet::new();
                {
                    for (&(a, b), &amount) in &narrowed {
                        let (p, q) = (input.positions[a as usize], input.positions[b as usize]);
                        let reach = original.get(&(a, b)).copied().unwrap_or(amount) * 2.0;
                        if last_faults.iter().any(|&f| distance_to_segment(f, p, q) <= reach) {
                            round.insert((a, b));
                        }
                    }
                }
                if round.is_empty() {
                    break;
                }
                for e in &round {
                    if let Some(a) = narrowed.get_mut(e) {
                        *a *= 0.5;
                    }
                }
                let (out, n) = build(&narrowed);
                let found = faults_of(&out);
                if found.len() < faults.len() {
                    best = out;
                    note = n;
                    faults = found.clone();
                    built = narrowed.clone();
                }
                last_faults = found;
                amounts = narrowed;
            }
        }
        (best, note, faults, built)
    }
}

/// Coplanar polygons meeting over an edge not chosen (a Boolean's slivers, a cap cut into pieces), joined into one
/// where the joined ring passes no point twice, the longest edges first so the edges left are short.
pub(super) fn join_flat(mesh: &mut Mesh, selected: &HashSet<(u32, u32)>) {
    let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, p) in mesh.polygons.iter().enumerate() {
        for k in 0..p.len() {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            faces.entry((a.min(b), a.max(b))).or_default().push(f);
        }
    }
    let length = |(a, b): (u32, u32)| {
        let (p, q) = (mesh.positions[a as usize], mesh.positions[b as usize]);
        (0..3).map(|c| (p[c] - q[c]).powi(2)).sum::<f32>()
    };
    let mut flat: Vec<(u32, u32)> = faces
        .iter()
        .filter(|(e, fs)| {
            !selected.contains(e)
                && matches!(fs.as_slice(), &[f, g] if {
                    // In f64, within 1e-8 (0.008°): flat but for rounding, as a box's segment strips are. In f32 the test was
                    // `> 1 - 1e-8`, which is `> 1`, so only pairs whose dot rounded above 1 were joined and the strips stayed
                    // apart (2026-12-13); at 1e-6 (0.08°) or 1e-7 a smoothed lid's facets joined into bent polygons and folded;
                    // at 1e-9 the mirror's slivers stayed and an edge met three polygons.
                    let unit = |f: usize| {
                        let n = crate::kernel::newell(&mesh.positions, &mesh.polygons[f]).map(f64::from);
                        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                        if l > 0.0 { n.map(|c| c / l) } else { n }
                    };
                    let (m, n) = (unit(f), unit(g));
                    m[0] * n[0] + m[1] * n[1] + m[2] * n[2] > 1.0 - 1e-8
                })
        })
        .map(|(&e, _)| e)
        .collect();
    flat.sort_by(|&x, &y| length(y).total_cmp(&length(x)).then(x.cmp(&y)));
    // Each region of faces joined over flat edges, rebuilt from its outline when that is one simple loop: a flat face
    // split both ways (a box's length and width segments) is a grid, and joined an edge at a time it stalled at the
    // grid's crossings (removing the last edge to one would pass the ring through it twice), so the bevel differed with
    // the counts (2026-12-13). A region round a hole, or otherwise not one loop, is joined an edge at a time as before.
    let flat_set: HashSet<(u32, u32)> = flat.iter().copied().collect();
    let mut parent: Vec<usize> = (0..mesh.polygons.len()).collect();
    fn root(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for e in &flat {
        if let &[f, g] = faces[e].as_slice() {
            let (a, b) = (root(&mut parent, f), root(&mut parent, g));
            parent[a] = b;
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for f in 0..mesh.polygons.len() {
        let r = root(&mut parent, f);
        groups.entry(r).or_default().push(f);
    }
    // Each region rebuilt: its faces, and its outline as corners (face, place).
    type Region = (Vec<usize>, Vec<(usize, usize)>);
    let mut rebuilt: Vec<Region> = Vec::new();
    let mut left_over: Vec<(u32, u32)> = Vec::new();
    let mut keys: Vec<usize> = groups.keys().copied().collect();
    keys.sort_unstable();
    for r in keys {
        let group = &groups[&r];
        if group.len() < 2 {
            continue;
        }
        // The outline: the group's edges that are not flat edges inside it, each from its corner (face, place).
        let mut next: HashMap<u32, (u32, usize, usize)> = HashMap::new();
        let mut simple = true;
        for &f in group {
            let p = &mesh.polygons[f];
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                if flat_set.contains(&(a.min(b), a.max(b))) {
                    continue;
                }
                if next.insert(a, (b, f, k)).is_some() {
                    simple = false;
                }
            }
        }
        let mut ring: Vec<(usize, usize)> = Vec::new();
        if simple && !next.is_empty() {
            let start = *next.keys().min().unwrap();
            let mut at = start;
            loop {
                let Some(&(b, f, k)) = next.get(&at) else {
                    simple = false;
                    break;
                };
                ring.push((f, k));
                at = b;
                if at == start || ring.len() > next.len() {
                    break;
                }
            }
            simple = simple && at == start && ring.len() == next.len() && ring.len() >= 3;
        }
        if simple {
            rebuilt.push((group.clone(), ring));
        } else {
            for &f in group {
                let p = &mesh.polygons[f];
                for k in 0..p.len() {
                    let e = (p[k].min(p[(k + 1) % p.len()]), p[k].max(p[(k + 1) % p.len()]));
                    if flat_set.contains(&e) && !left_over.contains(&e) {
                        left_over.push(e);
                    }
                }
            }
        }
    }
    if !rebuilt.is_empty() {
        let mut gone = vec![false; mesh.polygons.len()];
        let mut new_polygons = mesh.polygons.clone();
        let mut map_faces: Vec<Option<Vec<Vec<u32>>>> = mesh.maps().map(|m| (m.faces.len() == mesh.polygons.len()).then(|| m.faces.clone())).collect();
        for (group, ring) in &rebuilt {
            let keep = *group.iter().min().unwrap();
            new_polygons[keep] = ring.iter().map(|&(f, k)| mesh.polygons[f][k]).collect();
            for (i, map) in mesh.maps().enumerate() {
                if let Some(faces) = map_faces[i].as_mut() {
                    faces[keep] = ring.iter().map(|&(f, k)| map.faces[f][k]).collect();
                }
            }
            if keep < mesh.diagonals.len() {
                mesh.diagonals[keep] = Vec::new();
            }
            for &f in group {
                if f != keep {
                    gone[f] = true;
                }
            }
        }
        fn kept<T>(v: &mut Vec<T>, gone: &[bool]) {
            let mut i = 0;
            v.retain(|_| {
                i += 1;
                !gone[i - 1]
            });
        }
        let n = mesh.polygons.len();
        mesh.polygons = new_polygons;
        kept(&mut mesh.polygons, &gone);
        if mesh.materials.len() == n {
            kept(&mut mesh.materials, &gone);
        }
        if mesh.smoothing.len() == n {
            kept(&mut mesh.smoothing, &gone);
        }
        if mesh.diagonals.len() == n {
            kept(&mut mesh.diagonals, &gone);
        }
        if mesh.normals.len() == n {
            kept(&mut mesh.normals, &gone);
        }
        for (map, faces) in mesh.maps_mut().zip(map_faces) {
            if let Some(mut faces) = faces {
                kept(&mut faces, &gone);
                map.faces = faces;
            }
        }
    }
    mesh.dissolve_edges_in_order(&left_over);
}

/// Where a result folds or opens: the middles of polygons drawn with a triangle turned against them, and of edges used
/// once.
fn faults_of(m: &Mesh) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    // Edges counted between points as placed, not as numbered: two corners a merge left at one place (Smart Bevel's
    // narrow faces taken in) made an edge three polygons share that the numbers hid (the lid, 2026-12-13).
    let (lo, hi) = m.bounds();
    let quantum = ((0..3).map(|c| (hi[c] - lo[c]).powi(2)).sum::<f32>().sqrt() * 1e-6).max(f32::MIN_POSITIVE);
    let mut place: HashMap<[i64; 3], u32> = HashMap::new();
    let at: Vec<u32> = m.positions.iter().enumerate().map(|(i, p)| *place.entry(p.map(|c| (c / quantum).round() as i64)).or_insert(i as u32)).collect();
    // By the triangles each polygon is drawn with, so a polygon passing one place twice shows too.
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for (f, p) in m.polygons.iter().enumerate() {
        for t in m.polygon_triangles(f) {
            for k in 0..3 {
                let (a, b) = (at[p[t[k] as usize] as usize], at[p[t[(k + 1) % 3] as usize] as usize]);
                if a != b {
                    *count.entry((a.min(b), a.max(b))).or_default() += 1;
                }
            }
        }
        // At the folded triangle itself, its corners and middle: a big polygon's middle is far from the edges that cross
        // (the TV's front face, 0.36 m across, folded where a chamfered edge passes a 4 mm step).
        for t in m.polygon_triangles(f).into_iter().filter(|&t| m.turned_back(f, t)) {
            let q = t.map(|k| m.positions[p[k as usize] as usize]);
            out.extend(q);
            out.push([0, 1, 2].map(|k| (q[0][k] + q[1][k] + q[2][k]) / 3.0));
        }
    }
    for (&(a, b), &n) in &count {
        if n != 2 {
            let (p, q) = (m.positions[a as usize], m.positions[b as usize]);
            out.push([0, 1, 2].map(|k| (p[k] + q[k]) * 0.5));
        }
    }
    out
}

fn distance_to_segment(x: [f32; 3], p: [f32; 3], q: [f32; 3]) -> f32 {
    let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let l2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let t = if l2 > 0.0 { (((x[0] - p[0]) * d[0] + (x[1] - p[1]) * d[1] + (x[2] - p[2]) * d[2]) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let c = [p[0] + d[0] * t - x[0], p[1] + d[1] * t - x[1], p[2] + d[2] * t - x[2]];
    (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()
}

#[cfg(feature = "json")]
impl SmartBevel {
    pub fn from_json(s: &params::Settings) -> Self {
        SmartBevel {
            width: s.number("width"),
            segments: s.count("segments"),
            depth: s.number("depth"),
            min_angle: s.flag("enableMinAngle").then(|| s.angle("minAngle")),
            max_angle: s.flag("enableMaxAngle").then(|| s.angle("maxAngle")),
            material: s.flag("useMaterialOutput").then(|| (s.number("materialID").max(1.0) as u16) - 1),
            limit: s.flag("useSafeWidthLimit"),
            unsmoothed: s.flag("useUnsmoothedEdges"),
            smoothing: s.angle("smoothingThreshold"),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "smartbevel", "width": self.width, "segments": self.segments, "depth": self.depth,
            "enableMinAngle": self.min_angle.is_some(), "minAngle": self.min_angle.unwrap_or(20f32.to_radians()).to_degrees(),
            "enableMaxAngle": self.max_angle.is_some(), "maxAngle": self.max_angle.unwrap_or(30f32.to_radians()).to_degrees(),
            "useMaterialOutput": self.material.is_some(), "materialID": self.material.map_or(1, |m| m + 1),
            "useUnsmoothedEdges": self.unsmoothed, "useSafeWidthLimit": self.limit, "smoothingThreshold": self.smoothing.to_degrees(),
        })
    }
}

/// The largest share (to 1) of the chosen edges' `amounts` at which polygon `f`'s inset outline over `piece` (corner
/// positions in `f`, in order; every one for the whole polygon) stays simple: each corner moved in from its chosen
/// sides (along an unchosen side to meet a chosen one's offset), no side reversed and no two sides crossing, in the
/// polygon's plane. A little under the limit (0.9 of it), so the strips keep some room. With it, the sides of `f` (by
/// position) the share is for: with `local`, those at the ends of the piece's sides that reverse or cross (a piece
/// whose split edge at a neck reversed narrowed its far corners with it), else every side at the piece's corners.
fn room_share(mesh: &Mesh, f: usize, piece: &[usize], amounts: &HashMap<(u32, u32), f32>, local: bool) -> (f32, Vec<usize>) {
    let p = &mesh.polygons[f];
    let n = p.len();
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let chosen: Vec<Option<f32>> = (0..n).map(|k| amounts.get(&key(p[k], p[(k + 1) % n])).copied()).collect();
    if n < 3 || chosen.iter().all(Option::is_none) {
        return (1.0, Vec::new());
    }
    let normal = chamfer::normal(mesh, f);
    let at = |k: usize| mesh.positions[p[k % n] as usize];
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |a: [f32; 3]| {
        let l = dot(a, a).sqrt();
        if l > 0.0 { a.map(|c| c / l) } else { a }
    };
    // Two axes in the plane, for crossings in 2D.
    let u = unit(sub(at(1), at(0)));
    let v = cross(normal, u);
    let flat = |q: [f32; 3]| [dot(q, u), dot(q, v)];
    // Every corner moved, the sides in `scaled` at `s` of their amounts.
    let moved = |s: f32, scaled: &[bool]| -> Vec<[f32; 2]> {
        let width = |side: usize| chosen[side].unwrap_or(0.0) * if scaled[side] { s } else { 1.0 };
        (0..n)
            .map(|k| {
                let (wb, wa) = (width((k + n - 1) % n), width(k));
                let e1 = unit(sub(at(k + 1), at(k)));
                let m = cross(normal, e1);
                let mb = cross(normal, unit(sub(at(k), at(k + n - 1))));
                let along = dot(e1, mb);
                let x = if along.abs() > 1e-6 { (wb - wa * dot(m, mb)) / along } else { 0.0 };
                let c = at(k);
                flat([0, 1, 2].map(|i| c[i] + x * e1[i] + wa * m[i]))
            })
            .collect()
    };
    let original: Vec<[f32; 2]> = piece.iter().map(|&k| flat(at(k))).collect();
    let cross2 = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let m = piece.len();
    // The piece's sides that reverse, or cross a side not sharing a corner with them.
    let faults = |all: &[[f32; 2]]| -> Vec<usize> {
        let q: Vec<[f32; 2]> = piece.iter().map(|&k| all[k]).collect();
        let mut out = Vec::new();
        for k in 0..m {
            let (a, b) = (original[k], original[(k + 1) % m]);
            let (c, d) = (q[k], q[(k + 1) % m]);
            if (b[0] - a[0]) * (d[0] - c[0]) + (b[1] - a[1]) * (d[1] - c[1]) < 0.0 {
                out.push(k);
            }
        }
        for i in 0..m {
            for j in i + 2..m {
                if i == 0 && j == m - 1 {
                    continue;
                }
                let (a, b, c, d) = (q[i], q[(i + 1) % m], q[j], q[(j + 1) % m]);
                let (d1, d2, d3, d4) = (cross2(a, b, c), cross2(a, b, d), cross2(c, d, a), cross2(c, d, b));
                if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                    out.extend([i, j]);
                }
            }
        }
        out
    };
    let everywhere = vec![true; n];
    let first = faults(&moved(1.0, &everywhere));
    if first.is_empty() {
        return (1.0, Vec::new());
    }
    let at_corners = |corners: &mut dyn Iterator<Item = usize>| {
        let mut scaled = vec![false; n];
        for k in corners {
            scaled[(k + n - 1) % n] = true;
            scaled[k] = true;
        }
        scaled
    };
    let all_corners = at_corners(&mut piece.iter().copied());
    // A side of the polygon that reverses or crosses is narrowed itself; a split edge, by the sides at its two ends.
    let mut scaled = all_corners.clone();
    if local {
        scaled = vec![false; n];
        for &i in &first {
            let (k, l) = (piece[i], piece[(i + 1) % m]);
            if l == (k + 1) % n {
                scaled[k] = true;
            } else {
                for c in [k, l] {
                    scaled[(c + n - 1) % n] = true;
                    scaled[c] = true;
                }
            }
        }
    }
    if !faults(&moved(0.0, &scaled)).is_empty() {
        scaled = all_corners;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..12 {
        let mid = (lo + hi) * 0.5;
        if faults(&moved(mid, &scaled)).is_empty() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo * 0.9, (0..n).filter(|&k| scaled[k]).collect())
}

/// Polygon `f` as convex pieces (corner positions in `f`, each piece in the polygon's turn): its triangles joined
/// back over every diagonal whose joined piece stays convex, the longest diagonals first (Hertel and Mehlhorn's, at
/// most four times the fewest pieces). The whole polygon when it is convex already, passes a point twice, or its
/// triangles don't cover it in its own turn.
fn convex_pieces(mesh: &Mesh, f: usize, chosen: &HashMap<(u32, u32), f32>) -> Vec<Vec<usize>> {
    let p = &mesh.polygons[f];
    let n = p.len();
    let whole = vec![(0..n).collect::<Vec<usize>>()];
    if n < 4 || p.iter().collect::<HashSet<_>>().len() != n {
        return whole;
    }
    let normal = chamfer::normal(mesh, f);
    let at = |k: usize| mesh.positions[p[k] as usize];
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let size = (0..n)
        .map(|k| {
            let d = sub(at((k + 1) % n), at(k));
            dot(d, d).sqrt()
        })
        .fold(0.0f32, f32::max);
    // A corner turned against the polygon by more than a hair of its size squared is reflex.
    let turn = |a: usize, b: usize, c: usize| dot(cross(sub(at(b), at(a)), sub(at(c), at(b))), normal);
    let convex = |ring: &[usize]| {
        let m = ring.len();
        (0..m).all(|i| turn(ring[(i + m - 1) % m], ring[i], ring[(i + 1) % m]) >= -1e-6 * size * size)
    };
    if convex(&whole[0]) {
        return whole;
    }
    let mut pieces: Vec<Vec<usize>> = Vec::new();
    for t in mesh.polygon_triangles(f) {
        let t = t.map(|k| k as usize);
        if turn(t[0], t[1], t[2]) <= 0.0 {
            return whole;
        }
        pieces.push(t.to_vec());
    }
    if pieces.len() != n - 2 {
        return whole;
    }
    // The diagonals: sides of a piece that are not the polygon's own sides.
    let side = |a: usize, b: usize| (a + 1) % n == b || (b + 1) % n == a;
    let mut diagonals: Vec<(usize, usize)> =
        pieces.iter().flat_map(|t| (0..3).map(move |i| (t[i], t[(i + 1) % 3]))).filter(|&(a, b)| a < b && !side(a, b)).collect();
    let length = |(a, b): (usize, usize)| dot(sub(at(b), at(a)), sub(at(b), at(a)));
    diagonals.sort_by(|&x, &y| length(y).total_cmp(&length(x)).then(x.cmp(&y)));
    // A piece edge may only end at a corner whose two sides are chosen and turn, where the Chamfer gives every piece the
    // whole corner's point: at any other, each piece moved its corner its own way and the edge opened (the Basin, the
    // monitor's chin). Diagonals to such a corner go first, whatever the joined piece's shape.
    let is_chosen = |k: usize| {
        let (a, b) = (p[k], p[(k + 1) % n]);
        chosen.contains_key(&(a.min(b), a.max(b)))
    };
    let holds_edge = |k: usize| {
        let (u, w) = (sub(at((k + n - 1) % n), at(k)), sub(at((k + 1) % n), at(k)));
        let c = cross(u, w);
        is_chosen((k + n - 1) % n) && is_chosen(k) && dot(c, c) >= 0.15 * 0.15 * dot(u, u) * dot(w, w)
    };
    diagonals.sort_by_key(|&(a, b)| holds_edge(a) && holds_edge(b));
    for (a, b) in diagonals {
        // The piece running a → b and the one running b → a.
        let holds = |ring: &[usize], from: usize, to: usize| (0..ring.len()).any(|i| ring[i] == from && ring[(i + 1) % ring.len()] == to);
        let (Some(i), Some(j)) = (pieces.iter().position(|r| holds(r, a, b)), pieces.iter().position(|r| holds(r, b, a))) else {
            continue;
        };
        // From b round to a in the first, then a round to b in the second without its ends.
        let from = |ring: &[usize], start: usize| {
            let s = ring.iter().position(|&k| k == start).unwrap();
            (0..ring.len()).map(|i| ring[(s + i) % ring.len()]).collect::<Vec<usize>>()
        };
        let first = from(&pieces[i], b);
        let second = from(&pieces[j], a);
        let mut joined = first.clone();
        joined.extend_from_slice(&second[1..second.len() - 1]);
        if !(holds_edge(a) && holds_edge(b)) || convex(&joined) {
            pieces[i] = joined;
            pieces.swap_remove(j);
        }
    }
    pieces
}

/// Each listed polygon replaced by its pieces (corner positions in it): the first in its place, the rest after the
/// last polygon, each with the polygon's material, smoothing groups and map corners.
fn split_polygons(mesh: &mut Mesh, splits: Vec<(usize, Vec<Vec<usize>>)>) {
    for (f, pieces) in splits {
        let ring = mesh.polygons[f].clone();
        let mut maps: Vec<&mut crate::MapChannel> = mesh.uvs.iter_mut().chain(mesh.channels.iter_mut().map(|(_, m)| m)).collect();
        for map in &mut maps {
            if map.faces.len() <= f {
                continue;
            }
            let corners = map.faces[f].clone();
            for (i, piece) in pieces.iter().enumerate() {
                let face: Vec<u32> = piece.iter().map(|&k| corners[k]).collect();
                if i == 0 { map.faces[f] = face } else { map.faces.push(face) }
            }
        }
        for (i, piece) in pieces.iter().enumerate() {
            let polygon: Vec<u32> = piece.iter().map(|&k| ring[k]).collect();
            if i == 0 {
                mesh.polygons[f] = polygon;
                if f < mesh.diagonals.len() {
                    mesh.diagonals[f] = Vec::new();
                }
                continue;
            }
            mesh.polygons.push(polygon);
            if !mesh.materials.is_empty() {
                let m = mesh.materials[f];
                mesh.materials.push(m);
            }
            if !mesh.smoothing.is_empty() {
                let s = mesh.smoothing[f];
                mesh.smoothing.push(s);
            }
            if !mesh.diagonals.is_empty() {
                mesh.diagonals.push(Vec::new());
            }
        }
    }
}

/// Max's default shading of a bevel (`DoGenerateSpecifiedNormals`, `SmoothToAdjacent`, read from a live Max 2027): the
/// faces the bevel made (from `originals` on) shade round and blend into the faces beside them, which keep their own
/// shading. Each original polygon's corner averages the original polygons round its vertex that share a smoothing group
/// with it, as without given normals but leaving the bevel out (so a face beside a bevel stays flat); a bevel face's
/// corner on an original face takes that face's corner normal (the bevel meets it without a crease), and its corners
/// inside the bevel average the bevel faces round them, area-weighted (two segments: the middle row at half the turn,
/// the arc's own normal). The strips were all faceted before (2026-12-13).
fn bevel_normals(m: &Mesh, originals: usize, strips: usize) -> Vec<Vec<[f32; 3]>> {
    let n = m.polygons.len();
    if originals >= n {
        return Vec::new();
    }
    let area_normal = |p: &[u32]| {
        let o = m.positions[p[0] as usize].map(f64::from);
        let mut s = [0.0f64; 3];
        for k in 1..p.len().saturating_sub(1) {
            let (a, b) = (m.positions[p[k] as usize].map(f64::from), m.positions[p[k + 1] as usize].map(f64::from));
            let (u, w) = ([a[0] - o[0], a[1] - o[1], a[2] - o[2]], [b[0] - o[0], b[1] - o[1], b[2] - o[2]]);
            s = [s[0] + u[1] * w[2] - u[2] * w[1], s[1] + u[2] * w[0] - u[0] * w[2], s[2] + u[0] * w[1] - u[1] * w[0]];
        }
        s
    };
    let unit = |s: [f64; 3]| {
        let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
        if l > 0.0 { [(s[0] / l) as f32, (s[1] / l) as f32, (s[2] / l) as f32] } else { [0.0, 0.0, 1.0] }
    };
    let weighted: Vec<[f64; 3]> = m.polygons.iter().map(|p| area_normal(p)).collect();
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); m.positions.len()];
    let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, p) in m.polygons.iter().enumerate() {
        for k in 0..p.len() {
            around[p[k] as usize].push(f);
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            faces.entry((a.min(b), a.max(b))).or_default().push(f);
        }
    }
    let group = |f: usize| m.smoothing.get(f).copied().unwrap_or(0);
    let sum = |list: &mut dyn Iterator<Item = usize>| {
        let mut s = [0.0f64; 3];
        for g in list {
            s = [s[0] + weighted[g][0], s[1] + weighted[g][1], s[2] + weighted[g][2]];
        }
        s
    };
    // An original polygon's corner: the originals round the vertex sharing a group with it.
    let original_corner = |f: usize, v: u32| -> [f32; 3] {
        if group(f) == 0 {
            return unit(weighted[f]);
        }
        unit(sum(&mut around[v as usize].iter().copied().filter(|&g| g < originals && (g == f || group(f) & group(g) != 0))))
    };
    m.polygons
        .iter()
        .enumerate()
        .map(|(f, p)| {
            (0..p.len())
                .map(|k| {
                    let v = p[k];
                    // Every corner's normal within 60° of its polygon's own, else its own (flat there, not shaded wrong): a corner
                    // patch touching faces at a point, at right angles to it, took their average and shaded black (the TV's rear
                    // housing, 2026-12-13: 72 corners more than 60° off).
                    // A sliver (a strip narrowed to almost nothing) has no normal of its own worth the name: it keeps the smooth one.
                    let longest = (0..p.len())
                        .map(|i| {
                            let (a, b) = (m.positions[p[i] as usize], m.positions[p[(i + 1) % p.len()] as usize]);
                            f64::from((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2))
                        })
                        .fold(0.0f64, f64::max);
                    let w = weighted[f];
                    let sliver = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt() <= 1e-2 * longest;
                    let own = unit(weighted[f]);
                    let near = |n: [f32; 3]| n[0] * own[0] + n[1] * own[1] + n[2] * own[2] >= 0.5;
                    let kept = |n: [f32; 3]| if sliver || near(n) { n } else { own };
                    if f < originals {
                        return kept(original_corner(f, v));
                    }
                    // A strip's corner on the original polygon beside it: across its row (corners 0 and 1 share the first row,
                    // 2 and 3 the second); its ends lie on the polygons it runs into, which don't shade it.
                    let mut beside: Vec<usize> = Vec::new();
                    let across: Vec<u32> = if f < originals + strips && p.len() == 4 { vec![p[if k < 2 { 1 - k } else { 5 - k }]] } else { Vec::new() };
                    let strip = f < originals + strips && p.len() == 4;
                    for other in across {
                        for &g in faces.get(&(v.min(other), v.max(other))).into_iter().flatten() {
                            if g < originals && !beside.contains(&g) {
                                beside.push(g);
                            }
                        }
                    }
                    // A corner patch's corner on an original polygon takes its normal too, as the strips beside it do: the
                    // bevel faces' average there left a crease at each patch's corners.
                    if !strip {
                        beside.extend(around[v as usize].iter().copied().filter(|&g| g < originals));
                    }
                    // Only the faces that face its way (within 60°): the others meet it at an edge or point, not along its profile.
                    if !sliver {
                        beside.retain(|&g| near(original_corner(g, v)));
                    }
                    if beside.is_empty() {
                        let unit_of = |g: usize| unit(weighted[g]);
                        kept(unit(sum(&mut around[v as usize].iter().copied().filter(|&g| g >= originals && (sliver || near(unit_of(g)))))))
                    } else {
                        let mut s = [0.0f64; 3];
                        for &g in &beside {
                            let c = original_corner(g, v);
                            s = [s[0] + f64::from(c[0]), s[1] + f64::from(c[1]), s[2] + f64::from(c[2])];
                        }
                        kept(unit(s))
                    }
                })
                .collect()
        })
        .collect()
}

/// Quads narrower than the bevel across them, taken into it: a quad with a chosen edge whose opposite edge is not chosen
/// and leads on to a polygon sharing a smoothing group with it (the same smooth surface: a cylinder's facets, the rows
/// of its height segments), both its other corners nearer the chosen edge than its amount, has those corners moved onto
/// the chosen edge's ends, so the quad goes and its neighbour runs on to the edge. Max walks the bevel on across such a
/// face; a row splitting a flat facet goes without changing the shape, a narrow facet shifts by its width, inside what
/// the bevel cuts away. The narrowest first, a corner moved once a pass, until none is left (at most eight passes).
fn collapse_narrow(mesh: &mut Mesh, selected: &mut HashSet<(u32, u32)>, amounts: &mut HashMap<(u32, u32), f32>) {
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let group = |m: &Mesh, f: usize| m.smoothing.get(f).copied().unwrap_or(0);
    for _ in 0..8 {
        let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (f, p) in mesh.polygons.iter().enumerate() {
            for k in 0..p.len() {
                faces.entry(key(p[k], p[(k + 1) % p.len()])).or_default().push(f);
            }
        }
        let at = |v: u32| mesh.positions[v as usize].map(f64::from);
        // How far `q` lies from the line through `a` and `b`.
        let off_line = |q: u32, a: u32, b: u32| {
            let (q, a, b) = (at(q), at(a), at(b));
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let w = [q[0] - a[0], q[1] - a[1], q[2] - a[2]];
            let c = [d[1] * w[2] - d[2] * w[1], d[2] * w[0] - d[0] * w[2], d[0] * w[1] - d[1] * w[0]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l > 0.0 { (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() / l } else { f64::MAX }
        };
        // (width, [far corner, its chosen-edge corner] twice)
        let mut found: Vec<(f64, [(u32, u32); 2])> = Vec::new();
        for (f, p) in mesh.polygons.iter().enumerate() {
            if p.len() != 4 || group(mesh, f) == 0 {
                continue;
            }
            for k in 0..4 {
                let (c0, c1, s1, s0) = (p[k], p[(k + 1) % 4], p[(k + 2) % 4], p[(k + 3) % 4]);
                let Some(&amount) = amounts.get(&key(c0, c1)) else { continue };
                if amounts.contains_key(&key(s1, s0)) {
                    continue;
                }
                let smooth_on = faces.get(&key(s1, s0)).is_some_and(|fs| fs.iter().any(|&g| g != f && group(mesh, g) & group(mesh, f) != 0));
                if !smooth_on {
                    continue;
                }
                let width = off_line(s0, c0, c1).max(off_line(s1, c0, c1));
                if width < f64::from(amount) {
                    found.push((width, [(s0, c0), (s1, c1)]));
                }
            }
        }
        if found.is_empty() {
            return;
        }
        // Every move at once, chained ones joined: a corner the narrow facet moves sideways and a row moves up goes where
        // both lead (taken one at a time, the second found a triangle left by the first and stopped). Each group goes to
        // its corner that is never moved itself, the chosen edge's end.
        let mut parent: HashMap<u32, u32> = HashMap::new();
        fn root(parent: &mut HashMap<u32, u32>, v: u32) -> u32 {
            let mut r = v;
            while let Some(&p) = parent.get(&r).filter(|&&p| p != r) {
                r = p;
            }
            parent.insert(v, r);
            r
        }
        let mut moved: HashSet<u32> = HashSet::new();
        for (_, pairs) in &found {
            for &(s, c) in pairs {
                moved.insert(s);
                let (a, b) = (root(&mut parent, s), root(&mut parent, c));
                if a != b {
                    parent.insert(a, b);
                }
            }
        }
        let mut members: HashMap<u32, Vec<u32>> = HashMap::new();
        let vertices: Vec<u32> = parent.keys().copied().collect();
        for v in vertices {
            let r = root(&mut parent, v);
            members.entry(r).or_default().push(v);
        }
        let mut onto: HashMap<u32, u32> = HashMap::new();
        for list in members.values() {
            let Some(&target) = list.iter().filter(|v| !moved.contains(v)).min().or_else(|| list.iter().min()) else { continue };
            for &v in list {
                if v != target {
                    onto.insert(v, target);
                }
            }
        }
        let to = |v: u32| onto.get(&v).copied().unwrap_or(v);
        // Each polygon's corners moved, repeats next to each other dropped with their map corners; a polygon left with
        // fewer than three goes, with its material, groups, maps and triangulation.
        let mut kept_polygons = Vec::new();
        let mut kept: Vec<(usize, Vec<usize>)> = Vec::new();
        for (f, p) in mesh.polygons.iter().enumerate() {
            let moved: Vec<u32> = p.iter().map(|&v| to(v)).collect();
            let corners: Vec<usize> = (0..moved.len()).filter(|&k| moved[k] != moved[(k + 1) % moved.len()]).collect();
            if corners.len() >= 3 {
                kept_polygons.push(corners.iter().map(|&k| moved[k]).collect::<Vec<u32>>());
                kept.push((f, corners));
            }
        }
        let changed = |f: usize, corners: &[usize]| corners.len() != mesh.polygons[f].len();
        let maps: Vec<Option<Vec<Vec<u32>>>> = mesh
            .maps()
            .map(|map| (map.faces.len() == mesh.polygons.len()).then(|| kept.iter().map(|(f, cs)| cs.iter().map(|&k| map.faces[*f][k]).collect()).collect()))
            .collect();
        let materials: Vec<u16> = if mesh.materials.is_empty() { Vec::new() } else { kept.iter().map(|(f, _)| mesh.material(*f)).collect() };
        let smoothing: Vec<u32> = if mesh.smoothing.is_empty() { Vec::new() } else { kept.iter().map(|(f, _)| group(mesh, *f)).collect() };
        let diagonals: Vec<Vec<[u32; 2]>> = if mesh.diagonals.is_empty() {
            Vec::new()
        } else {
            kept.iter().map(|(f, cs)| if changed(*f, cs) { Vec::new() } else { mesh.diagonals.get(*f).cloned().unwrap_or_default() }).collect()
        };
        for (map, faces) in mesh.maps_mut().zip(maps) {
            if let Some(faces) = faces {
                map.faces = faces;
            }
        }
        mesh.polygons = kept_polygons;
        mesh.materials = materials;
        mesh.smoothing = smoothing;
        mesh.diagonals = diagonals;
        absorb_flat(mesh);
        let remap = |e: (u32, u32)| key(to(e.0), to(e.1));
        *selected = selected.iter().map(|&e| remap(e)).filter(|e| e.0 != e.1).collect();
        *amounts = amounts.iter().map(|(&e, &a)| (remap(e), a)).filter(|(e, _)| e.0 != e.1).collect();
    }
}

/// Polygons left with no area by [`collapse_narrow`] (all their corners on one line: a band of five corners, one on its
/// edge where a box's segment line met a cylinder's cut, whose neighbours moved while it could not; a box less
/// a cylinder at three length segments, 2026-12-13, folded there), each taken into the polygon across its longest edge:
/// that polygon runs through its other corners instead, and it goes.
fn absorb_flat(mesh: &mut Mesh) {
    loop {
        let flat = mesh.polygons.iter().enumerate().find_map(|(f, p)| {
            if p.len() < 3 {
                return None;
            }
            let at = |k: usize| mesh.positions[p[k % p.len()] as usize];
            let length = |k: usize| {
                let (a, b) = (at(k), at(k + 1));
                ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
            };
            let longest = (0..p.len()).max_by(|&x, &y| length(x).total_cmp(&length(y)))?;
            let n = crate::kernel::newell(&mesh.positions, p);
            let twice_area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            (twice_area <= 1e-6 * length(longest).powi(2)).then_some((f, longest))
        });
        let Some((f, k)) = flat else { return };
        let p = mesh.polygons[f].clone();
        let (u, w) = (p[k], p[(k + 1) % p.len()]);
        // The polygon across u → w runs w → u; it is given the flat one's corners from w round to u.
        let across = mesh.polygons.iter().enumerate().position(|(g, q)| g != f && (0..q.len()).any(|i| q[i] == w && q[(i + 1) % q.len()] == u));
        let Some(g) = across else {
            // Nothing to take it: dropped, as a sliver of no area is.
            remove_polygon(mesh, f);
            continue;
        };
        let chain: Vec<usize> = (2..p.len()).map(|i| (k + i) % p.len()).collect();
        let q = &mesh.polygons[g];
        let i = (0..q.len()).find(|&i| q[i] == w && q[(i + 1) % q.len()] == u).unwrap();
        let mut polygon = q[..=i].to_vec();
        polygon.extend(chain.iter().map(|&c| p[c]));
        polygon.extend_from_slice(&q[i + 1..]);
        // Map corners likewise, from the flat polygon's own.
        let flat_len = mesh.polygons.len();
        for map in mesh.maps_mut() {
            if map.faces.len() == flat_len {
                let (mf, mg) = (map.faces[f].clone(), map.faces[g].clone());
                let mut face = mg[..=i].to_vec();
                face.extend(chain.iter().map(|&c| mf[c]));
                face.extend_from_slice(&mg[i + 1..]);
                map.faces[g] = face;
            }
        }
        mesh.polygons[g] = polygon;
        if g < mesh.diagonals.len() {
            mesh.diagonals[g] = Vec::new();
        }

        remove_polygon(mesh, f);
    }
}

/// Polygon `f` taken out with its material, groups, map faces and triangulation.
fn remove_polygon(mesh: &mut Mesh, f: usize) {
    let n = mesh.polygons.len();
    mesh.polygons.remove(f);
    if mesh.materials.len() == n {
        mesh.materials.remove(f);
    }
    if mesh.smoothing.len() == n {
        mesh.smoothing.remove(f);
    }
    if mesh.diagonals.len() == n {
        mesh.diagonals.remove(f);
    }
    if mesh.normals.len() == n {
        mesh.normals.remove(f);
    }
    for map in mesh.maps_mut() {
        if map.faces.len() == n {
            map.faces.remove(f);
        }
    }
}
