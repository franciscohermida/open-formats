//! Mirror.

#[cfg(feature = "json")]
use serde_json::{Value, json};

use super::ModContext;
#[cfg(feature = "json")]
use super::context_json;
#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, CENTER, CONTEXT, ModifierSpec, SelectionUse};
use crate::Mesh;

/// Mirror: the mesh reflected across the planes through `center` square to each axis in `axes`
/// (one axis, or two for 3ds Max's XY, YZ and ZX), then moved `offset` along them; its polygons
/// turn round so they still face out. With `copy` the reflection is added beside the original
/// (vertices and polygons after the original's, nothing welded); without it the mesh is replaced,
/// keeping its numbering.
pub fn mirror(mesh: &mut Mesh, axes: [bool; 3], center: [f32; 3], offset: f32, copy: bool) {
    let reflect = |p: [f32; 3]| [0, 1, 2].map(|k| if axes[k] { 2.0 * center[k] - p[k] + offset } else { p[k] });
    let count = mesh.positions.len() as u32;
    let polygons = mesh.polygons.len();
    let reversed = |polygon: &Vec<u32>, shift: u32| -> Vec<u32> { polygon.iter().rev().map(|&i| i + shift).collect() };
    if copy {
        let mirrored: Vec<[f32; 3]> = mesh.positions.iter().map(|&p| reflect(p)).collect();
        mesh.positions.extend(mirrored);
        for f in 0..polygons {
            let r = reversed(&mesh.polygons[f], count);
            mesh.polygons.push(r);
        }
        for map in mesh.maps_mut() {
            for f in 0..polygons {
                let r = map.faces.get(f).map(|u| reversed(u, 0)).unwrap_or_default();
                map.faces.push(r);
            }
        }
        if !mesh.materials.is_empty() {
            mesh.materials.extend_from_within(..polygons);
        }
        if !mesh.smoothing.is_empty() {
            mesh.smoothing.extend_from_within(..polygons);
        }
    } else {
        for p in &mut mesh.positions {
            *p = reflect(*p);
        }
        for polygon in &mut mesh.polygons {
            polygon.reverse();
        }
        for map in mesh.maps_mut() {
            for face in &mut map.faces {
                face.reverse();
            }
        }
    }
    mesh.diagonals = Vec::new();
}

/// Mirror's settings: `axes` one axis, or two for 3ds Max's XY, YZ and ZX.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mirror {
    pub axes: [bool; 3],
    pub center: [f32; 3],
    pub offset: f32,
    pub copy: bool,
    /// The mod context it was added in; it then runs in that frame, over that box.
    pub context: Option<ModContext>,
}

const MIRROR_AXES: &[&str] = &["x", "y", "z", "xy", "yz", "zx"];
#[cfg(feature = "json")]
const AXIS_SETS: [[bool; 3]; 6] =
    [[true, false, false], [false, true, false], [false, false, true], [true, true, false], [false, true, true], [true, false, true]];

impl Mirror {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "mirror",
        label: "Mirror",
        parameters: &[
            params::choice("axis", "Mirror Axis", MIRROR_AXES, "x"),
            CENTER,
            params::number("offset", "Offset", 0.0).length(),
            params::boolean("copy", "Copy", false),
            CONTEXT,
        ],
        // Over a sub-object selection Max mirrors the whole mesh, every polygon turned round, about
        // the selection's middle (selection-2027's SelMirror): the selection places the gizmo when
        // the modifier is added and moves nothing by itself.
        selection: SelectionUse::Whole,
        topology: false,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        mirror(mesh, self.axes, self.center, self.offset, self.copy);
        None
    }
}

#[cfg(feature = "json")]
impl Mirror {
    pub fn from_json(s: &Settings) -> Self {
        Mirror {
            axes: AXIS_SETS[s.choice("axis")],
            center: s.vector3_or_default("center"),
            offset: s.number("offset"),
            copy: s.flag("copy"),
            context: s.context(),
        }
    }

    pub fn to_json(&self) -> Value {
        let axis = AXIS_SETS.iter().position(|a| *a == self.axes).map_or("x", |i| MIRROR_AXES[i]);
        json!({ "type": "mirror", "axis": axis, "center": self.center, "offset": self.offset, "copy": self.copy, "context": context_json(&self.context) })
    }
}
