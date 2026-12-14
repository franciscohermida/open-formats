//! FFD 2x2x2, 3x3x3 and 4x4x4.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, CONTEXT, ModifierSpec, SelectionUse};
use super::{Extent, ModContext};
#[cfg(feature = "json")]
use super::{context_json, extent_json};
use crate::Mesh;

/// Free-form deformation: a lattice of `size` control points per axis spans the box `min`..`max`;
/// each vertex, placed in the box as (u, v, w) from 0 to 1, moves to the Bézier volume's point there,
/// `Σ B_i(u) B_j(v) B_k(w) P_ijk` with Bernstein polynomials of degree `size - 1`. `points` are in
/// the box's own units (0 to 1 on each axis where the lattice starts), x slowest and z fastest.
/// Vertices outside the box are left where they are unless `all` is set.
pub fn ffd(mesh: &mut Mesh, size: [usize; 3], points: &[[f32; 3]], min: [f32; 3], max: [f32; 3], all: bool) {
    let bernstein = |n: usize, t: f32| -> Vec<f32> {
        let d = n - 1;
        let mut binomial = 1.0f32;
        (0..n)
            .map(|i| {
                if i > 0 {
                    binomial = binomial * (d - i + 1) as f32 / i as f32;
                }
                binomial * t.powi(i as i32) * (1.0 - t).powi((d - i) as i32)
            })
            .collect()
    };
    if points.len() != size[0] * size[1] * size[2] || size.iter().any(|&n| n < 2) {
        return;
    }
    let extent = [0, 1, 2].map(|k| max[k] - min[k]);
    for p in &mut mesh.positions {
        let t = [0, 1, 2].map(|k| if extent[k].abs() > 0.0 { (p[k] - min[k]) / extent[k] } else { 0.0 });
        if !all && t.iter().any(|&x| !(-1e-4..=1.0 + 1e-4).contains(&x)) {
            continue;
        }
        let (bu, bv, bw) = (bernstein(size[0], t[0]), bernstein(size[1], t[1]), bernstein(size[2], t[2]));
        let mut q = [0.0f32; 3];
        for i in 0..size[0] {
            for j in 0..size[1] {
                for k in 0..size[2] {
                    let weight = bu[i] * bv[j] * bw[k];
                    let c = points[(i * size[1] + j) * size[2] + k];
                    for a in 0..3 {
                        q[a] += weight * c[a];
                    }
                }
            }
        }
        *p = [0, 1, 2].map(|k| min[k] + q[k] * extent[k]);
    }
}

/// Free-form deformation by a `size`³ lattice over `extent` (the mesh's box when `None`); `points`
/// in lattice units, x slowest and z fastest. `all` deforms vertices outside it too.
#[derive(Debug, Clone, PartialEq)]
pub struct Ffd {
    pub size: usize,
    pub points: Vec<[f32; 3]>,
    pub extent: Option<Extent>,
    pub all: bool,
    /// The mod context it was added in; it then runs in that frame, over that box.
    pub context: Option<ModContext>,
}

impl Ffd {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "ffd",
        label: "FFD",
        parameters: &[
            params::integer("size", "Lattice", 2.0, 2.0, 4.0).hint("Control points per side: FFD 2x2x2, 3x3x3 or 4x4x4"),
            params::points("points", "Control Points").hint("size³ points in lattice units (0 to 1 across the box), x slowest, z fastest"),
            params::extent(),
            params::boolean("allVertices", "All Vertices", false).hint("Deform vertices outside the lattice too (Max's Deform: All Vertices)"),
            CONTEXT,
        ],
        selection: SelectionUse::Fit,
        topology: false,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        let (min, max) = self.extent.unwrap_or_else(|| mesh.bounds());
        ffd(mesh, [self.size; 3], &self.points, min, max, self.all);
        None
    }

    /// Fitted to `fit` when it has no box or mod context of its own.
    pub fn fitted(&self, fit: Option<Extent>) -> Self {
        if self.context.is_some() { self.clone() } else { Ffd { extent: self.extent.or(fit), ..self.clone() } }
    }
}

#[cfg(feature = "json")]
impl Ffd {
    pub fn from_json(s: &Settings) -> Result<Self, String> {
        let size = s.count("size");
        let points = s.points("points");
        if points.len() != size * size * size {
            return Err(format!("an FFD {size}x{size}x{size} needs {} points, not {}", size * size * size, points.len()));
        }
        Ok(Ffd { size, points, extent: s.extent(), all: s.flag("allVertices"), context: s.context() })
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "ffd", "size": self.size, "points": self.points, "extent": extent_json(&self.extent), "allVertices": self.all, "context": context_json(&self.context) })
    }
}
