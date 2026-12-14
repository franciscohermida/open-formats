//! Bend.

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
use crate::kernel::{bounds, centred_on, in_gizmo};

/// A Bend's parameters, as 3ds Max's Bend modifier has them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bend {
    /// How far the object bends over its extent, radians.
    pub angle: f32,
    /// Which way it bends around the axis, radians from the first axis after it, turning clockwise
    /// looking down the axis (gizmos-2027: 30° about Z bends toward −30° from X).
    pub direction: f32,
    /// 0 X, 1 Y, 2 Z.
    pub axis: usize,
    /// The bend's centre, in the gizmo's frame (Max's Bend centre; relative to the pivot when the
    /// gizmo is where it was applied).
    pub center: [f32; 3],
    /// The box whose extent along the axis the angle is spread over, in object space (not the
    /// gizmo's, as Max measures it); the mesh's own when `None`.
    pub extent: Option<([f32; 3], [f32; 3])>,
    /// The gizmo's placement in object space ([`IDENTITY`] where the modifier was applied); the
    /// deformation happens in its frame, with `center` measured there.
    pub gizmo: [[f32; 3]; 4],
    /// Limit Effect: (upper, lower) along the axis from the centre. Past a limit a point keeps going
    /// straight from where the bend stops (limits-2027).
    pub limit: Option<(f32, f32)>,
    /// The mod context it was added in; it then runs in that frame, over that box.
    pub context: Option<ModContext>,
}

/// Bend. Parameters: 0 angle (degrees), 1 direction (degrees), 2 axis (0 X, 1 Y, 2 Z), 3 limit on,
/// 4 and 5 the limits. The object sweeps through the angle over its extent along the axis,
/// measured from the centre: with the axis as Z and direction 0, a point at height `h` above the
/// centre turns through `angle * h / extent` on a circle of radius `extent / angle`, so `x`
/// becomes `r - (r - x) cos a` and the height `(r - x) sin a`.
///
/// The gizmo is a frame, not a second transform: points go into it through its inverse, bend
/// there about the centre and come back (gizmos-2027: Bend, Twist and Taper with gizmos moved,
/// turned and scaled, and centres moved, all to Max's vertices). The extent stays the mod
/// context's box in object space, unscaled by the gizmo.
pub fn bend(mesh: &mut Mesh, bend: &Bend) {
    let Bend { angle, direction, axis, center, extent, gizmo, limit, .. } = *bend;
    let axis = axis.min(2);
    if angle.abs() < 1e-6 {
        return;
    }
    // Work in a frame where the bend axis is Z, turned onto it as Max turns it: about Y for X, about X for Y
    // (settings-2027's BendX, BendY), so Z runs backward in the frame's X or Y.
    let ((u, su), (v, sv)) = match axis {
        0 => ((2, -1.0), (1, 1.0)),
        1 => ((0, 1.0), (2, -1.0)),
        _ => ((0, 1.0), (1, 1.0)),
    };
    let (min, max) = extent.unwrap_or_else(|| bounds(&mesh.positions));
    // With limits the whole angle is spent between them (limits-2027).
    let extent = limit.map_or(max[axis] - min[axis], |(upper, lower)| (upper - lower).abs());
    if extent <= 0.0 {
        return;
    }
    let radius = extent / angle;
    let (sd, cd) = (-direction).sin_cos();
    in_gizmo(&mut mesh.positions, gizmo, |p| {
        let (x, y, h) = (su * (p[u] - center[u]), sv * (p[v] - center[v]), p[axis] - center[axis]);
        // Turn the point so the bend direction lies along +x, bend in the x-h plane, turn back.
        let (rx, ry) = (x * cd + y * sd, -x * sd + y * cd);
        let inside = limit.map_or(h, |(upper, lower)| h.clamp(lower.min(upper), upper.max(lower)));
        let a = angle * inside / extent;
        let (sa, ca) = a.sin_cos();
        let past = h - inside;
        let (bx, bh) = (radius - (radius - rx) * ca + past * sa, (radius - rx) * sa + past * ca);
        p[u] = center[u] + su * (bx * cd - ry * sd);
        p[v] = center[v] + sv * (bx * sd + ry * cd);
        p[axis] = center[axis] + bh;
    });
}

impl Bend {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "bend",
        label: "Bend",
        parameters: &[
            params::number("angle", "Angle", 0.0).degrees(),
            params::number("direction", "Direction", 0.0).degrees(),
            params::choice("axis", "Bend Axis", AXES, "z"),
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
        bend(mesh, self);
        None
    }

    /// Fitted to `fit` when it has no box or mod context of its own.
    pub fn fitted(&self, fit: Option<Extent>) -> Self {
        if self.extent.is_some() || self.context.is_some() { *self } else { Bend { extent: fit, gizmo: centred_on(self.gizmo, fit), ..*self } }
    }
}

#[cfg(feature = "json")]
impl Bend {
    pub fn from_json(s: &Settings) -> Self {
        Bend {
            angle: s.angle("angle"),
            direction: s.angle("direction"),
            axis: s.choice("axis"),
            center: s.vector3_or_default("center"),
            extent: s.extent(),
            gizmo: s.rows("gizmo").unwrap_or(IDENTITY),
            limit: s.flag("limitEffect").then(|| (s.number("upperLimit"), s.number("lowerLimit"))),
            context: s.context(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({ "type": "bend", "angle": self.angle.to_degrees(), "direction": self.direction.to_degrees(), "axis": AXES[self.axis.min(2)], "center": self.center, "extent": extent_json(&self.extent), "gizmo": self.gizmo, "context": context_json(&self.context), "limitEffect": self.limit.is_some(), "upperLimit": self.limit.map_or(0.0, |l| l.0), "lowerLimit": self.limit.map_or(0.0, |l| l.1) })
    }
}
