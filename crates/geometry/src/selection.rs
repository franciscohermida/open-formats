//! A sub-object selection passed up a modifier stack, as 3ds Max passes one: an Editable Poly,
//! an Edit Poly or a Poly Select picks vertices, edges or polygons, and the modifiers above act
//! on what is picked (deformers by a weight per vertex, soft selection's falloff included; face
//! modifiers on the picked polygons).

use std::collections::{HashMap, HashSet};

use crate::poly::Poly;

/// The level a selection was left at. Border picks edges and takes whole borders; Element picks
/// polygons and takes whole elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubLevel {
    Vertex,
    Edge,
    Border,
    Polygon,
    Element,
}

impl SubLevel {
    pub fn name(self) -> &'static str {
        match self {
            SubLevel::Vertex => "vertex",
            SubLevel::Edge => "edge",
            SubLevel::Border => "border",
            SubLevel::Polygon => "polygon",
            SubLevel::Element => "element",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "vertex" => SubLevel::Vertex,
            "edge" => SubLevel::Edge,
            "border" => SubLevel::Border,
            "polygon" => SubLevel::Polygon,
            "element" => SubLevel::Element,
            _ => return None,
        })
    }
}

/// Soft Selection's settings: vertices within `falloff` of a picked one are affected by Max's
/// AffectRegion curve; with `edge_distance`, only those within that many edges, the distance
/// measured along them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Soft {
    pub falloff: f32,
    pub pinch: f32,
    pub bubble: f32,
    pub edge_distance: Option<usize>,
}

/// A selection as a source keeps it (an Editable Poly, an Edit Poly, a Poly Select): the level it
/// was left at, what is picked there, and soft selection's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectionSpec {
    pub level: SubLevel,
    pub picked: Vec<u32>,
    pub soft: Option<Soft>,
}

impl SelectionSpec {
    /// The selection it makes on `poly`.
    pub fn on(&self, poly: &Poly) -> SubSelection {
        SubSelection::new(poly, self.level, &self.picked, self.soft)
    }
}

/// A selection as it passes up the stack.
#[derive(Debug, Clone, PartialEq)]
pub struct SubSelection {
    pub level: SubLevel,
    /// What is picked at the level (border: the whole borders' edges; element: the whole elements'
    /// polygons).
    pub indices: Vec<u32>,
    /// Per vertex: 1 where picked, soft selection's falloff around, 0 elsewhere.
    pub weights: Vec<f32>,
    /// Per polygon: whether face modifiers act on it (at polygon and element level the picked
    /// ones, at the others every polygon, as at object level).
    pub faces: Vec<bool>,
}

/// Max's AffectRegionFunction: the weight `dist` from a picked vertex, 1 at 0 down to 0 at
/// `falloff`; `pinch` sharpens the top, `bubble` swells the middle.
pub fn affect_region(dist: f32, falloff: f32, pinch: f32, bubble: f32) -> f32 {
    if falloff <= 0.0 || dist >= falloff {
        return 0.0;
    }
    let u = (falloff - dist) / falloff;
    let u2 = u * u;
    let s = 1.0 - u;
    (3.0 * u * bubble * s + 3.0 * u2 * (1.0 - pinch)) * s + u * u2
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

impl SubSelection {
    /// The selection `picked` makes at `level` on `poly` (indices past the end are ignored).
    pub fn new(poly: &Poly, level: SubLevel, picked: &[u32], soft: Option<Soft>) -> Self {
        let mesh = &poly.mesh;
        let (vertices, faces) = (mesh.positions.len(), mesh.polygons.len());
        let mut indices: Vec<u32> = match level {
            SubLevel::Vertex => picked.iter().copied().filter(|&v| (v as usize) < vertices).collect(),
            SubLevel::Edge => picked.iter().copied().filter(|&e| (e as usize) < poly.edges.len()).collect(),
            SubLevel::Polygon => picked.iter().copied().filter(|&f| (f as usize) < faces).collect(),
            SubLevel::Border => border_edges(poly, picked),
            SubLevel::Element => {
                let of = crate::poly::elements(&mesh.polygons);
                let chosen: HashSet<usize> = picked.iter().filter(|&&f| (f as usize) < faces).map(|&f| of[f as usize]).collect();
                (0..faces as u32).filter(|&f| chosen.contains(&of[f as usize])).collect()
            }
        };
        indices.sort_unstable();
        indices.dedup();
        let mut weights = vec![0.0f32; vertices];
        let mut on = |v: u32| {
            if let Some(w) = weights.get_mut(v as usize) {
                *w = 1.0;
            }
        };
        match level {
            SubLevel::Vertex => indices.iter().for_each(|&v| on(v)),
            SubLevel::Edge | SubLevel::Border => indices.iter().flat_map(|&e| poly.edges[e as usize]).for_each(&mut on),
            SubLevel::Polygon | SubLevel::Element => indices.iter().flat_map(|&f| mesh.polygons[f as usize].iter().copied()).for_each(&mut on),
        }
        if let Some(soft) = soft {
            soften(poly, &mut weights, soft);
        }
        let faces_on = match level {
            SubLevel::Polygon | SubLevel::Element => {
                let mut out = vec![false; faces];
                for &f in &indices {
                    out[f as usize] = true;
                }
                out
            }
            _ => vec![true; faces],
        };
        SubSelection { level, indices, weights, faces: faces_on }
    }

    /// The box of the vertices the selection reaches (any weight above 0, soft selection's
    /// included), or `None` when it reaches none: what Max fits a modifier's gizmo to when the
    /// modifier is added over the selection (selection-2027).
    pub fn bounds(&self, positions: &[[f32; 3]]) -> Option<([f32; 3], [f32; 3])> {
        let mut out: Option<([f32; 3], [f32; 3])> = None;
        for (p, &w) in positions.iter().zip(&self.weights) {
            if w <= 0.0 {
                continue;
            }
            let (lo, hi) = out.get_or_insert((*p, *p));
            for c in 0..3 {
                lo[c] = lo[c].min(p[c]);
                hi[c] = hi[c].max(p[c]);
            }
        }
        out
    }
}

/// The edges of every border (open loop) holding a picked edge.
fn border_edges(poly: &Poly, picked: &[u32]) -> Vec<u32> {
    let mut runs: HashMap<(u32, u32), usize> = HashMap::new();
    for p in &poly.mesh.polygons {
        for k in 0..p.len() {
            *runs.entry(key(p[k], p[(k + 1) % p.len()])).or_default() += 1;
        }
    }
    let open: Vec<usize> = (0..poly.edges.len()).filter(|&e| runs.get(&key(poly.edges[e][0], poly.edges[e][1])) == Some(&1)).collect();
    let mut by_vertex: HashMap<u32, Vec<usize>> = HashMap::new();
    for &e in &open {
        for v in poly.edges[e] {
            by_vertex.entry(v).or_default().push(e);
        }
    }
    let open_set: HashSet<usize> = open.iter().copied().collect();
    let mut taken: HashSet<usize> = HashSet::new();
    let mut stack: Vec<usize> = picked.iter().map(|&e| e as usize).filter(|e| open_set.contains(e)).collect();
    while let Some(e) = stack.pop() {
        if !taken.insert(e) {
            continue;
        }
        for v in poly.edges[e] {
            stack.extend(by_vertex.get(&v).into_iter().flatten().copied().filter(|n| !taken.contains(n)));
        }
    }
    taken.into_iter().map(|e| e as u32).collect()
}

/// Soft selection: each vertex not picked takes AffectRegion of its distance to the nearest
/// picked one (straight, or along edges within `edge_distance` steps).
fn soften(poly: &Poly, weights: &mut [f32], soft: Soft) {
    let positions = &poly.mesh.positions;
    let picked: Vec<usize> = (0..weights.len()).filter(|&v| weights[v] >= 1.0).collect();
    if picked.is_empty() || soft.falloff <= 0.0 {
        return;
    }
    let distance = |a: usize, b: usize| (0..3).map(|c| (positions[a][c] - positions[b][c]).powi(2)).sum::<f32>().sqrt();
    match soft.edge_distance {
        None => {
            for (v, w) in weights.iter_mut().enumerate() {
                if *w >= 1.0 {
                    continue;
                }
                let d = picked.iter().map(|&p| distance(v, p)).fold(f32::MAX, f32::min);
                *w = affect_region(d, soft.falloff, soft.pinch, soft.bubble);
            }
        }
        Some(steps) => {
            // Shortest paths along edges from the picked vertices, at most `steps` edges long.
            let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
            for &[a, b] in &poly.edges {
                next.entry(a as usize).or_default().push(b as usize);
                next.entry(b as usize).or_default().push(a as usize);
            }
            let mut best: HashMap<usize, (f32, usize)> = picked.iter().map(|&p| (p, (0.0, 0))).collect();
            let mut frontier: Vec<usize> = picked.clone();
            for step in 1..=steps {
                let mut reached: Vec<usize> = Vec::new();
                for &v in &frontier {
                    let here = best[&v].0;
                    for &n in next.get(&v).into_iter().flatten() {
                        let d = here + distance(v, n);
                        if best.get(&n).is_none_or(|&(old, _)| d < old) {
                            best.insert(n, (d, step));
                            reached.push(n);
                        }
                    }
                }
                frontier = reached;
            }
            for (v, (d, _)) in best {
                if weights[v] < 1.0 {
                    weights[v] = affect_region(d, soft.falloff, soft.pinch, soft.bubble);
                }
            }
        }
    }
}

#[cfg(feature = "json")]
mod json {
    use serde_json::Value;

    use serde_json::json;

    use super::{SelectionSpec, Soft, SubLevel, SubSelection};
    use crate::poly::Poly;

    impl SelectionSpec {
        /// As `packages/three-modifiers` takes it: `{ level, vertex | edge | polygon, soft? }`.
        pub fn to_json(&self) -> Value {
            let list = match self.level {
                SubLevel::Vertex => "vertex",
                SubLevel::Edge | SubLevel::Border => "edge",
                SubLevel::Polygon | SubLevel::Element => "polygon",
            };
            let soft =
                self.soft.map_or(Value::Null, |s| json!({ "falloff": s.falloff, "pinch": s.pinch, "bubble": s.bubble, "edgeDistance": s.edge_distance }));
            json!({ "level": self.level.name(), list: self.picked, "soft": soft })
        }
    }

    impl SubSelection {
        /// A selection from its JSON spec: `{ level, vertex?, edge?, polygon?, soft? }`, the list
        /// for the level used (border: edges, element: polygons); `None` at object level.
        pub fn from_json(poly: &Poly, spec: &Value) -> Result<Option<Self>, String> {
            let Some(level) = spec.get("level").and_then(Value::as_str) else { return Ok(None) };
            let level = SubLevel::from_name(level).ok_or_else(|| format!("selection: no level {level}"))?;
            let list = match level {
                SubLevel::Vertex => "vertex",
                SubLevel::Edge | SubLevel::Border => "edge",
                SubLevel::Polygon | SubLevel::Element => "polygon",
            };
            let picked: Vec<u32> =
                spec.get(list).and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_u64).map(|i| i as u32).collect());
            let soft = match spec.get("soft").filter(|s| !s.is_null()) {
                Some(s) => {
                    if s.get("painted").is_some_and(|p| !p.is_null() && p != &Value::Bool(false)) {
                        return Err("selection: painted soft selection is not done yet".into());
                    }
                    let number = |k: &str, d: f32| s.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32);
                    Some(Soft {
                        falloff: number("falloff", 20.0),
                        pinch: number("pinch", 0.0),
                        bubble: number("bubble", 0.0),
                        edge_distance: s.get("edgeDistance").and_then(Value::as_u64).map(|n| n.clamp(1, 1000) as usize),
                    })
                }
                None => None,
            };
            Ok(Some(SubSelection::new(poly, level, &picked, soft)))
        }
    }
}
