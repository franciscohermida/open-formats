//! UVW Map.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, Default, ModifierSpec, SelectionUse};
use crate::MapChannel;
use crate::Mesh;
use crate::kernel::{bounds, polygon_normal};

/// The mapping a UVW Map lays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    Planar,
    Cylindrical,
    Spherical,
    Box,
}

/// UVW Map's parameters: the gizmo is `size` (width along X, length along Y, height along Z; the
/// mesh's bounding box when `None`), centred on the mesh's bounding box and aligned with its axes,
/// and the result repeats `tile` times across U and V.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvwMap {
    pub mapping: Mapping,
    pub size: Option<[f32; 3]>,
    pub tile: [f32; 2],
    /// The map channel it writes (1 the UVs; a carton's artwork might map channel 2).
    pub channel: u16,
    /// Object space into the gizmo's, when its gizmo was placed (rows for x, y, z and the move, a
    /// point as a row vector, as Max writes matrices). Without it the gizmo sits at the centre of
    /// the bounding box, square to the axes.
    pub gizmo: Option<[[f32; 3]; 4]>,
}

/// UVW Map with its gizmo at the centre of the mesh's bounding box, aligned with the mesh's axes.
/// Checked corner by corner against 3ds Max (uvw-map-2027):
/// - planar: u = x / width + 0.5, v = y / length + 0.5;
/// - box: each polygon projects along the axis its normal is nearest, +Z as planar, −Z with u
///   mirrored, ±Y as (x, z), ±X as (y, z), mirrored on the negative sides;
/// - cylindrical and spherical: u = angle / 2π + 0.75 about Z (the seam faces +Y); v is
///   z / height + 0.5 for a cylinder and the latitude for a sphere. A polygon that crosses the
///   seam is kept whole on one side; a corner on the axis takes the mean u of its polygon's others.
pub fn uvw_map(mesh: &mut Mesh, map: &UvwMap) {
    let (min, max) = bounds(&mesh.positions);
    let [width, length, height] = map.size.unwrap_or_else(|| [0, 1, 2].map(|k| (max[k] - min[k]).max(1e-6)));
    let tile = map.tile;
    let centre = [0, 1, 2].map(|k| (min[k] + max[k]) / 2.0);
    let local = |i: u32| {
        let p = mesh.positions[i as usize];
        match map.gizmo {
            Some(m) => [0, 1, 2].map(|k| p[0] * m[0][k] + p[1] * m[1][k] + p[2] * m[2][k] + m[3][k]),
            None => [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]],
        }
    };
    let around = |p: [f32; 3]| (p[1].atan2(p[0]) / std::f32::consts::TAU + 0.75).rem_euclid(1.0);
    let mut coords = Vec::new();
    let mut faces = Vec::with_capacity(mesh.polygons.len());
    for polygon in &mesh.polygons {
        let points: Vec<[f32; 3]> = polygon.iter().map(|&i| local(i)).collect();
        let mut uvs: Vec<[f32; 2]> = match map.mapping {
            Mapping::Planar => points.iter().map(|p| [p[0] / width + 0.5, p[1] / length + 0.5]).collect(),
            Mapping::Box => {
                // The face's normal in the gizmo's space, which picks the side it projects onto.
                let n = polygon_normal(&points, &(0..points.len() as u32).collect::<Vec<_>>());
                let a = n.map(f32::abs);
                points
                    .iter()
                    .map(|p| {
                        let (x, y, z) = (p[0] / width + 0.5, p[1] / length + 0.5, p[2] / height + 0.5);
                        let (mx, my) = (-p[0] / width + 0.5, -p[1] / length + 0.5);
                        if a[2] >= a[0] && a[2] >= a[1] {
                            if n[2] >= 0.0 { [x, y] } else { [mx, y] }
                        } else if a[1] >= a[0] {
                            if n[1] < 0.0 { [x, z] } else { [mx, z] }
                        } else if n[0] > 0.0 {
                            [y, z]
                        } else {
                            [my, z]
                        }
                    })
                    .collect()
            }
            Mapping::Cylindrical | Mapping::Spherical => {
                let mut uvs: Vec<[f32; 2]> = points
                    .iter()
                    .map(|p| {
                        let v = if map.mapping == Mapping::Cylindrical {
                            p[2] / height + 0.5
                        } else {
                            let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-12);
                            (p[2] / r).clamp(-1.0, 1.0).asin() / std::f32::consts::PI + 0.5
                        };
                        [around(*p), v]
                    })
                    .collect();
                let on_axis: Vec<bool> = points.iter().map(|p| p[0].abs() < 1e-4 && p[1].abs() < 1e-4).collect();
                // Unwrap across the seam, unless the polygon goes all the way round (a cap).
                let ring: Vec<usize> = (0..uvs.len()).filter(|&k| !on_axis[k]).collect();
                let turns: f32 = (0..ring.len())
                    .map(|j| {
                        let d = uvs[ring[(j + 1) % ring.len()]][0] - uvs[ring[j]][0];
                        if d > 0.5 {
                            d - 1.0
                        } else if d < -0.5 {
                            d + 1.0
                        } else {
                            d
                        }
                    })
                    .sum();
                if turns.abs() < 0.5 && ring.len() > 1 {
                    let first = uvs[ring[0]][0];
                    for &k in &ring[1..] {
                        let d = uvs[k][0] - first;
                        if d > 0.5 {
                            uvs[k][0] -= 1.0;
                        } else if d < -0.5 {
                            uvs[k][0] += 1.0;
                        }
                    }
                    // Keep the whole polygon in 0 to 1 where it can be.
                    if ring.iter().any(|&k| uvs[k][0] < 0.0) {
                        for &k in &ring {
                            uvs[k][0] += 1.0;
                        }
                    }
                }
                let mean = if ring.is_empty() { 0.5 } else { ring.iter().map(|&k| uvs[k][0]).sum::<f32>() / ring.len() as f32 };
                for (k, &axis) in on_axis.iter().enumerate() {
                    if axis {
                        uvs[k][0] = mean;
                    }
                }
                uvs
            }
        };
        for uv in &mut uvs {
            *uv = [uv[0] * tile[0], uv[1] * tile[1]];
        }
        let start = coords.len() as u32;
        faces.push((start..start + uvs.len() as u32).collect());
        coords.extend(uvs);
    }
    mesh.set_channel(map.channel.max(1), MapChannel { coords, faces });
}

const MAPPINGS: &[&str] = &["planar", "cylindrical", "spherical", "box"];

impl UvwMap {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "uvwmap",
        label: "UVW Map",
        parameters: &[
            params::choice("mapping", "Mapping", MAPPINGS, "planar"),
            params::vector3("size", "Length, Width, Height", Default::Computed)
                .length()
                .hint("The gizmo's width, length and height; fitted to the geometry when left out"),
            params::number("tileU", "U Tile", 1.0),
            params::number("tileV", "V Tile", 1.0),
            params::integer("channel", "Map Channel", 1.0, 1.0, 99.0),
            params::matrix("gizmo", "Gizmo", Default::Computed)
                .hint("Object space into the gizmo's; centred on the geometry's box, square to its axes, when left out"),
        ],
        selection: SelectionUse::Polygons,
        topology: false,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        uvw_map(mesh, self);
        None
    }

    /// Maps only the polygons `faces` marks, fitted to their corners; the others keep the mapping
    /// they had.
    pub fn apply_to_polygons(&self, mesh: &mut Mesh, faces: &[bool]) -> Option<&'static str> {
        let corners: Vec<[f32; 3]> =
            mesh.polygons.iter().zip(faces).filter(|(_, on)| **on).flat_map(|(p, _)| p.iter().map(|&v| mesh.positions[v as usize])).collect();
        if corners.is_empty() {
            return None;
        }
        let (min, max) = bounds(&corners);
        let size = self.size.or_else(|| Some([0, 1, 2].map(|k| (max[k] - min[k]).max(1e-6))));
        let centre = [0, 1, 2].map(|k| (min[k] + max[k]) / 2.0);
        let gizmo = self.gizmo.or(Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], centre.map(|c| -c)]));
        let mut mapped = mesh.clone();
        uvw_map(&mut mapped, &UvwMap { size, gizmo, ..*self });
        fn pick(m: &Mesh, channel: u16) -> Option<&MapChannel> {
            if channel <= 1 { m.uvs.as_ref() } else { m.channels.iter().find(|(n, _)| *n == channel).map(|(_, c)| c) }
        }
        let (channel, count) = (self.channel, mesh.polygons.len());
        let new_map = pick(&mapped, channel).cloned()?;
        let old = pick(mesh, channel)
            .cloned()
            .filter(|m| m.faces.len() == count)
            .unwrap_or_else(|| MapChannel { coords: vec![[0.0, 0.0]], faces: mesh.polygons.iter().map(|p| vec![0; p.len()]).collect() });
        // The selected polygons take the new map, appended after the old coordinates.
        let offset = old.coords.len() as u32;
        let mut merged = old;
        merged.coords.extend(new_map.coords.iter().copied());
        for (f, _) in faces.iter().enumerate().take(count).filter(|(_, on)| **on) {
            merged.faces[f] = new_map.faces[f].iter().map(|&m| m + offset).collect();
        }
        drop_unused_coords(&mut merged);
        if channel <= 1 {
            mesh.uvs = Some(merged);
        } else if let Some(slot) = mesh.channels.iter_mut().find(|(n, _)| *n == channel) {
            slot.1 = merged;
        } else {
            mesh.channels.push((channel, merged));
            mesh.channels.sort_by_key(|(n, _)| *n);
        }
        None
    }
}

/// A map channel with the coordinates no face uses taken out, the rest numbered down in order.
fn drop_unused_coords(map: &mut MapChannel) {
    let mut used = vec![false; map.coords.len()];
    for &m in map.faces.iter().flatten() {
        if let Some(u) = used.get_mut(m as usize) {
            *u = true;
        }
    }
    let mut renumber = vec![0u32; map.coords.len()];
    let mut coords = Vec::new();
    for (i, c) in map.coords.iter().enumerate() {
        if used[i] {
            renumber[i] = coords.len() as u32;
            coords.push(*c);
        }
    }
    for m in map.faces.iter_mut().flatten() {
        *m = renumber.get(*m as usize).copied().unwrap_or(0);
    }
    map.coords = coords;
}

#[cfg(feature = "json")]
impl UvwMap {
    pub fn from_json(s: &Settings) -> Self {
        UvwMap {
            mapping: [Mapping::Planar, Mapping::Cylindrical, Mapping::Spherical, Mapping::Box][s.choice("mapping")],
            size: s.vector3("size"),
            tile: [s.number("tileU"), s.number("tileV")],
            channel: s.number("channel") as u16,
            gizmo: s.rows("gizmo"),
        }
    }

    pub fn to_json(&self) -> Value {
        let mapping = match self.mapping {
            Mapping::Planar => "planar",
            Mapping::Cylindrical => "cylindrical",
            Mapping::Spherical => "spherical",
            Mapping::Box => "box",
        };
        json!({
            "type": "uvwmap", "mapping": mapping, "size": self.size, "tileU": self.tile[0], "tileV": self.tile[1],
            "channel": self.channel, "gizmo": self.gizmo,
        })
    }
}
