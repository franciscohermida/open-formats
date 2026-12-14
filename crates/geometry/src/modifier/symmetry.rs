//! Symmetry.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, AXES, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::kernel::slice;

/// Symmetry across the plane through the pivot square to `axis`: polygons on the far side are
/// removed (those crossing it are cut at it), the rest are mirrored, and mirrored vertices within
/// `threshold` of the plane are welded to their originals. Without `flip`, the positive side is
/// kept (symmetry-2027: X, the box's +X half mirrored onto −X).
pub fn symmetry(mesh: &mut Mesh, axis: usize, flip: bool, threshold: f32) {
    let side = |p: &[f32; 3]| if flip { -p[axis] } else { p[axis] };
    slice(mesh, axis, flip);
    let count = mesh.positions.len() as u32;
    // Each vertex's mirror: itself on the plane, a new vertex off it.
    let mut mirror = Vec::with_capacity(count as usize);
    for i in 0..count {
        let p = mesh.positions[i as usize];
        if side(&p).abs() <= threshold {
            mesh.positions[i as usize][axis] = 0.0;
            mirror.push(i);
        } else {
            let mut q = p;
            q[axis] = -q[axis];
            mirror.push(mesh.positions.len() as u32);
            mesh.positions.push(q);
        }
    }
    let originals = mesh.polygons.len();
    for f in 0..originals {
        let reversed: Vec<u32> = mesh.polygons[f].iter().rev().map(|&i| mirror[i as usize]).collect();
        mesh.polygons.push(reversed);
        for uvs in mesh.maps_mut() {
            let face = uvs.faces.get(f).map(|u| u.iter().rev().copied().collect()).unwrap_or_default();
            uvs.faces.push(face);
        }
        if !mesh.materials.is_empty() {
            mesh.materials.push(mesh.material(f));
        }
        if !mesh.smoothing.is_empty() {
            mesh.smoothing.push(mesh.smoothing[f]);
        }
    }
    mesh.diagonals = Vec::new();
}

/// Symmetry's settings: it cuts at the plane square to `axis` at `offset` along it, keeps the
/// positive side (the negative with `flip`), mirrors it and welds the seam within `threshold`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Symmetry {
    pub axis: usize,
    pub flip: bool,
    pub threshold: f32,
    pub offset: f32,
}

impl Symmetry {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "symmetry",
        label: "Symmetry",
        parameters: &[
            params::choice("axis", "Mirror Axis", AXES, "x"),
            params::boolean("flip", "Flip", false),
            params::number("threshold", "Threshold", 0.01).length().at_least(0.0),
            params::number("offset", "Mirror", 0.0).length().hint("Where the mirror plane sits along the axis (the Mirror sub-object's position)"),
        ],
        selection: SelectionUse::Whole,
        topology: true,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        let axis = self.axis.min(2);
        for p in &mut mesh.positions {
            p[axis] -= self.offset;
        }
        symmetry(mesh, axis, self.flip, self.threshold);
        for p in &mut mesh.positions {
            p[axis] += self.offset;
        }
        None
    }
}

#[cfg(feature = "json")]
impl Symmetry {
    pub fn from_json(s: &Settings) -> Self {
        Symmetry { axis: s.choice("axis"), flip: s.flag("flip"), threshold: s.number("threshold"), offset: s.number("offset") }
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "symmetry", "axis": AXES[self.axis.min(2)], "flip": self.flip, "threshold": self.threshold, "offset": self.offset })
    }
}
