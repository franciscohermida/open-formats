//! Unwrap UVW as data: a channel's map, kept on the stack. Evidence: unwrap-2027, moved vertices, a
//! flatten, another channel, on a mesh and on a poly.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, ModifierSpec, SelectionUse};
use crate::{MapChannel, Mesh};

/// The map a channel takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Unwrap {
    /// 1 is the UVs, others the mesh's map channels.
    pub channel: u16,
    pub coords: Vec<[f32; 2]>,
    /// Per face, its corners' indices into `coords`.
    pub faces: Vec<Vec<u32>>,
    /// Per face, its corners' mesh vertices, as Max keeps them. With these the corners are matched by vertex
    /// and a mesh of quads can take the triangles Max keeps for it; without them, by position in the face.
    pub vertices: Option<Vec<Vec<u32>>>,
}

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "unwrap",
    label: "Unwrap UVW",
    parameters: &[params::integer("channel", "Map Channel", 1.0, 1.0, 99.0)],
    selection: SelectionUse::Whole,
    topology: false,
    note: Some("Replaces the channel's map while the polygons below are the ones it was made for."),
};

impl Unwrap {
    /// The map's faces laid over `mesh`'s polygons, when they fit.
    fn fitted(&self, mesh: &Mesh) -> Option<Vec<Vec<u32>>> {
        let Some(vertices) = &self.vertices else {
            let same = self.faces.len() == mesh.polygons.len() && self.faces.iter().zip(&mesh.polygons).all(|(f, p)| f.len() == p.len());
            return same.then(|| self.faces.clone());
        };
        // Faces in the polygons' order: one each, or a polygon's n − 2 triangles.
        let mut at = 0;
        let mut out = Vec::with_capacity(mesh.polygons.len());
        for polygon in &mesh.polygons {
            let take = if vertices.get(at).is_some_and(|f| f.len() == polygon.len()) { 1 } else { polygon.len().checked_sub(2)? };
            let end = at + take;
            let (faces, corners) = (self.faces.get(at..end)?, vertices.get(at..end)?);
            let mut face = Vec::with_capacity(polygon.len());
            for v in polygon {
                let found = corners.iter().zip(faces).find_map(|(c, f)| c.iter().position(|w| w == v).map(|k| f[k]))?;
                face.push(found);
            }
            out.push(face);
            at = end;
        }
        (at == vertices.len()).then_some(out)
    }

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        if self.coords.is_empty() {
            return None;
        }
        if self.faces.iter().flatten().any(|&c| c as usize >= self.coords.len()) {
            return Some("a face points past the map's vertices; its map is left as it was");
        }
        let Some(faces) = self.fitted(mesh) else {
            return Some("the polygons are not the ones it was made for; their map is left as it was");
        };
        let map = MapChannel { coords: self.coords.clone(), faces };
        if self.channel == 1 {
            mesh.uvs = Some(map);
        } else if let Some(existing) = mesh.channels.iter_mut().find(|(n, _)| *n == self.channel) {
            existing.1 = map;
        } else {
            mesh.channels.push((self.channel, map));
        }
        None
    }
}

#[cfg(feature = "json")]
impl Unwrap {
    pub fn from_json(s: &Settings) -> Self {
        let lists = |key: &str| -> Option<Vec<Vec<u32>>> {
            let list = s.value.get(key)?.as_array()?;
            Some(list.iter().map(|f| f.as_array().map_or(Vec::new(), |c| c.iter().filter_map(|i| i.as_u64().map(|i| i as u32)).collect())).collect())
        };
        let coords = s.value.get("coords").and_then(Value::as_array).map_or(Vec::new(), |list| {
            list.iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    Some([p.first()?.as_f64()? as f32, p.get(1)?.as_f64()? as f32])
                })
                .collect()
        });
        Unwrap { channel: s.count("channel").max(1) as u16, coords, faces: lists("faces").unwrap_or_default(), vertices: lists("vertices") }
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "unwrap", "channel": self.channel, "coords": self.coords, "faces": self.faces, "vertices": self.vertices })
    }
}
