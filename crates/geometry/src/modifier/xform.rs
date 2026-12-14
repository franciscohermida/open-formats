//! XForm.

#[cfg(feature = "json")]
use serde_json::{Value, json};

use super::ModContext;
#[cfg(feature = "json")]
use super::context_json;
#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, CONTEXT, Default, ModifierSpec, SelectionUse};
use crate::Mesh;

/// Every vertex through `matrix` (three rows for x, y and z, then the translation; a point is a
/// row vector, as 3ds Max multiplies them).
pub fn transform(mesh: &mut Mesh, matrix: [[f32; 3]; 4]) {
    for p in &mut mesh.positions {
        *p = [0, 1, 2].map(|j| p[0] * matrix[0][j] + p[1] * matrix[1][j] + p[2] * matrix[2][j] + matrix[3][j]);
    }
}

/// XForm: every point through `matrix` (rows for x, y and z, then the move; a point as a row
/// vector, as Max writes matrices).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xform {
    pub matrix: [[f32; 3]; 4],
    /// The mod context it was added in; it then runs in that frame, over that box.
    pub context: Option<ModContext>,
}

impl Xform {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "xform",
        label: "XForm",
        parameters: &[params::matrix("matrix", "Gizmo", Default::Identity), CONTEXT],
        selection: SelectionUse::Deform,
        topology: false,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        transform(mesh, self.matrix);
        None
    }
}

#[cfg(feature = "json")]
impl Xform {
    pub fn from_json(s: &Settings) -> Result<Self, String> {
        Ok(Xform { matrix: s.rows("matrix").ok_or("xform: matrix needs four rows of three")?, context: s.context() })
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "xform", "matrix": self.matrix, "context": context_json(&self.context) })
    }
}
