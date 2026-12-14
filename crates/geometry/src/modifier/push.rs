//! Push.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::kernel::polygon_normal;

/// Push: every vertex moved `amount` along its normal: the unit normals of the polygons around it,
/// each weighted by the polygon's angle at the vertex (deformers-2027: a sphere pushed in by 1.5
/// lands on radius 8.5 to 5e-4, where an unweighted sum misses by more; a box is the same either way).
pub fn push(mesh: &mut Mesh, amount: f32) {
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 { v.map(|c| c / l) } else { v }
    };
    let mut normals = vec![[0.0f32; 3]; mesh.positions.len()];
    for polygon in &mesh.polygons {
        let n = unit(polygon_normal(&mesh.positions, polygon));
        let len = polygon.len();
        for k in 0..len {
            let at = mesh.positions[polygon[k] as usize];
            let (prev, next) = (mesh.positions[polygon[(k + len - 1) % len] as usize], mesh.positions[polygon[(k + 1) % len] as usize]);
            let (u, w) = (unit([0, 1, 2].map(|j| prev[j] - at[j])), unit([0, 1, 2].map(|j| next[j] - at[j])));
            let angle = (u[0] * w[0] + u[1] * w[1] + u[2] * w[2]).clamp(-1.0, 1.0).acos();
            let v = &mut normals[polygon[k] as usize];
            *v = [0, 1, 2].map(|j| v[j] + n[j] * angle);
        }
    }
    for (p, n) in mesh.positions.iter_mut().zip(normals) {
        let n = unit(n);
        *p = [0, 1, 2].map(|k| p[k] + n[k] * amount);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Push {
    pub amount: f32,
}

impl Push {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "push",
        label: "Push",
        parameters: &[params::number("amount", "Push Value", 0.0).length()],
        selection: SelectionUse::Deform,
        topology: false,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        push(mesh, self.amount);
        // Max's own vertex normals follow its triangulation; ours land within 2% of the push
        // (deformers-2027: exact on a box, 0.026 off for 1.5 on a sphere).
        Some("vertex normals approximate")
    }
}

#[cfg(feature = "json")]
impl Push {
    pub fn from_json(s: &Settings) -> Self {
        Push { amount: s.number("amount") }
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "push", "amount": self.amount })
    }
}
