//! The Noise modifier. Each axis takes noise from the other two coordinates and the seed's slice of
//! the lattice: with `s = p / scale + 0.5`, X moves by `strength.x × noise(s.y, s.z, slice)`, Y by
//! `strength.y × noise(s.x, s.z, slice)`, Z by `strength.z × noise(s.x, s.y, slice)`. Evidence:
//! noise-2027's NoiseX, NoiseY, NoiseZ, NoiseSeed, NoiseScale, NoiseFractal, NoiseRough, to 0.03.

use super::params::{self, Default, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::kernel::noise::{fractal, noise3, seed_slice};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "noise",
    label: "Noise",
    parameters: &[
        params::integer("seed", "Seed", 0.0, 0.0, 99_999_999.0),
        params::number("scale", "Scale", 100.0).at_least(0.0001),
        params::boolean("fractal", "Fractal", false),
        params::number("roughness", "Roughness", 0.0).range(0.0, 1.0),
        params::number("iterations", "Iterations", 6.0).range(1.0, 10.0),
        params::vector3("strength", "Strength", Default::Vector3([0.0; 3])).length(),
        params::CENTER,
        params::matrix("gizmo", "Gizmo", Default::Identity)
            .hint("Where the gizmo sits in object space; the noise is measured in its frame, and moves back out through it"),
    ],
    selection: SelectionUse::Deform,
    topology: false,
    note: None,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    pub seed: i32,
    pub scale: f32,
    pub fractal: bool,
    pub roughness: f32,
    pub iterations: f32,
    pub strength: [f32; 3],
    /// The centre the lattice is measured from, in the gizmo's frame.
    pub center: [f32; 3],
    pub gizmo: [[f32; 3]; 4],
}

impl Noise {
    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        let slice = seed_slice(self.seed);
        let back = crate::kernel::invert(self.gizmo).unwrap_or(crate::kernel::IDENTITY);
        let value = |a: f32, b: f32| if self.fractal { fractal(a, b, slice, self.iterations, self.roughness) } else { noise3(a, b, slice) };
        for p in &mut mesh.positions {
            let q = crate::kernel::apply(back, *p);
            let s = [0, 1, 2].map(|k| (q[k] - self.center[k]) / self.scale + 0.5);
            let moved = [q[0] + self.strength[0] * value(s[1], s[2]), q[1] + self.strength[1] * value(s[0], s[2]), q[2] + self.strength[2] * value(s[0], s[1])];
            *p = crate::kernel::apply(self.gizmo, moved);
        }
        None
    }
}

#[cfg(feature = "json")]
impl Noise {
    pub fn from_json(s: &params::Settings) -> Self {
        Noise {
            seed: s.value.get("seed").and_then(serde_json::Value::as_i64).unwrap_or(0) as i32,
            scale: s.number("scale"),
            fractal: s.flag("fractal"),
            roughness: s.number("roughness"),
            iterations: s.number("iterations"),
            strength: s.vector3_or_default("strength"),
            center: s.vector3_or_default("center"),
            gizmo: s.rows("gizmo").unwrap_or(crate::kernel::IDENTITY),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "noise", "seed": self.seed, "scale": self.scale, "fractal": self.fractal, "roughness": self.roughness,
            "iterations": self.iterations, "strength": self.strength, "center": self.center, "gizmo": self.gizmo,
        })
    }
}
