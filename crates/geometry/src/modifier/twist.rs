//! Twist.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, AXES, CENTER, CONTEXT, GIZMO, ModifierSpec, SelectionUse};
use super::{Extent, ModContext};
#[cfg(feature = "json")]
use super::{context_json, extent_json};
use crate::Mesh;
#[cfg(feature = "json")]
use crate::kernel::IDENTITY;
use crate::kernel::{bounds, centred_on, in_gizmo, other_axes};

/// A Twist's parameters, as 3ds Max's Twist modifier has them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Twist {
    /// The turn at the far end of the extent, radians.
    pub angle: f32,
    /// −100 to 100: how the turn gathers toward the ends (0 spreads it evenly).
    pub bias: f32,
    /// 0 X, 1 Y, 2 Z.
    pub axis: usize,
    /// The twist's centre (relative to the pivot); heights are measured from it.
    pub center: [f32; 3],
    /// The box whose extent along the axis the angle is spread over, in object space (not the
    /// gizmo's, as Max measures it); the mesh's own when `None`.
    pub extent: Option<([f32; 3], [f32; 3])>,
    /// The gizmo's placement in object space ([`IDENTITY`] where the modifier was applied); the
    /// deformation happens in its frame, with `center` measured there.
    pub gizmo: [[f32; 3]; 4],
    /// Limit Effect: (upper, lower) along the axis from the centre. A point past a limit turns as the limit does.
    pub limit: Option<(f32, f32)>,
    /// The mod context it was added in; it then runs in that frame, over that box.
    pub context: Option<ModContext>,
}

/// Twist: each point turns about the axis through `angle · h / extent`, `h` its height above the
/// centre, or with a bias, `angle · |h / extent|^p` (signed), where `p = ln(b) / ln(0.5)` and
/// `b = 1 − (bias + 100) / 200`.
pub fn twist(mesh: &mut Mesh, twist: &Twist) {
    let Twist { angle, bias, axis, center, extent, gizmo, limit, .. } = *twist;
    let axis = axis.min(2);
    if angle.abs() < 1e-9 {
        return;
    }
    let (u, v) = other_axes(axis);
    let (min, max) = extent.unwrap_or_else(|| bounds(&mesh.positions));
    let height = max[axis] - min[axis];
    if height <= 0.0 {
        return;
    }
    let power = (bias != 0.0).then(|| (1.0 - (bias + 100.0) / 200.0).clamp(0.00001, 0.99999).ln() / 0.5f32.ln());
    in_gizmo(&mut mesh.positions, gizmo, |p| {
        let (x, y, h) = (p[u] - center[u], p[v] - center[v], p[axis] - center[axis]);
        let h = limit.map_or(h, |(upper, lower)| h.clamp(lower.min(upper), upper.max(lower)));
        let t = h / height;
        let a = match power {
            Some(power) => angle * t.abs().powf(power) * t.signum(),
            None => angle * t,
        };
        // A positive angle turns clockwise looking down the axis (twist-2027: 90° gives −11.25°
        // an eighth of the way up).
        let (s, c) = (-a).sin_cos();
        p[u] = center[u] + c * x - s * y;
        p[v] = center[v] + s * x + c * y;
    });
}

impl Twist {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "twist",
        label: "Twist",
        parameters: &[
            params::number("angle", "Angle", 0.0).degrees(),
            params::number("bias", "Bias", 0.0).range(-100.0, 100.0),
            params::choice("axis", "Twist Axis", AXES, "z"),
            params::boolean("limitEffect", "Limit Effect", false),
            params::number("upperLimit", "Upper Limit", 0.0).length().at_least(0.0),
            params::number("lowerLimit", "Lower Limit", 0.0).length(),
            CENTER,
            params::extent(),
            GIZMO,
            CONTEXT,
        ],
        selection: SelectionUse::Fit,
        topology: false,
        note: None,
    };

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        twist(mesh, self);
        None
    }

    /// Fitted to `fit` when it has no box of its own.
    pub fn fitted(&self, fit: Option<Extent>) -> Self {
        if self.extent.is_some() || self.context.is_some() { *self } else { Twist { extent: fit, gizmo: centred_on(self.gizmo, fit), ..*self } }
    }
}

#[cfg(feature = "json")]
impl Twist {
    pub fn from_json(s: &Settings) -> Self {
        Twist {
            angle: s.angle("angle"),
            bias: s.number("bias"),
            axis: s.choice("axis"),
            center: s.vector3_or_default("center"),
            extent: s.extent(),
            gizmo: s.rows("gizmo").unwrap_or(IDENTITY),
            limit: s.flag("limitEffect").then(|| (s.number("upperLimit"), s.number("lowerLimit"))),
            context: s.context(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "twist", "angle": self.angle.to_degrees(), "bias": self.bias, "axis": AXES[self.axis.min(2)], "center": self.center, "extent": extent_json(&self.extent), "gizmo": self.gizmo, "context": context_json(&self.context), "limitEffect": self.limit.is_some(), "upperLimit": self.limit.map_or(0.0, |l| l.0), "lowerLimit": self.limit.map_or(0.0, |l| l.1) })
    }
}
