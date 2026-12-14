//! TurboSmooth, and MeshSmooth's NURMS method: Catmull–Clark subdivision.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::kernel::catmull_clark;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smooth {
    pub iterations: usize,
    /// MeshSmooth rather than TurboSmooth; the two subdivide alike.
    pub meshsmooth: bool,
}

/// The most iterations run: each one makes four polygons of every quad, so 6 is 4,096 times the
/// polygons. Max takes more (batch Max accepts `TurboSmooth.iterations = 20`).
const MOST: usize = 6;
const LIMIT: &str = "At most 6 here; Max takes more";

impl Smooth {
    pub const TURBOSMOOTH: ModifierSpec = ModifierSpec {
        name: "turbosmooth",
        label: "TurboSmooth",
        parameters: &[params::integer("iterations", "Iterations", 1.0, 0.0, MOST as f64).hint(LIMIT)],
        selection: SelectionUse::Whole,
        topology: true,
        note: None,
    };

    pub const MESHSMOOTH: ModifierSpec = ModifierSpec {
        name: "meshsmooth",
        label: "MeshSmooth",
        parameters: &[params::integer("iterations", "Iterations", 1.0, 0.0, MOST as f64).hint("NURMS subdivision. At most 6 here; Max takes more")],
        selection: SelectionUse::Whole,
        topology: true,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        for _ in 0..self.iterations.min(MOST) {
            catmull_clark(mesh);
        }
        (self.iterations > MOST).then_some("subdivided 6 times, the most the engine runs")
    }
}

#[cfg(feature = "json")]
impl Smooth {
    pub fn from_json(s: &Settings, meshsmooth: bool) -> Self {
        Smooth { iterations: s.count("iterations"), meshsmooth }
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": if self.meshsmooth { "meshsmooth" } else { "turbosmooth" }, "iterations": self.iterations })
    }
}
