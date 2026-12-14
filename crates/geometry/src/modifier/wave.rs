//! Wave and Ripple. Evidence: waves-2027, a fine plane under each with phase, decay and two amplitudes,
//! exact to the file's precision.

#[cfg(feature = "json")]
use serde_json::{Value, json};

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, CENTER, CONTEXT, GIZMO, ModifierSpec, SelectionUse};
use super::{Extent, ModContext};
#[cfg(feature = "json")]
use super::{context_json, extent_json};
use crate::Mesh;
#[cfg(feature = "json")]
use crate::kernel::IDENTITY;
use crate::kernel::{bounds, centred_on, in_gizmo};

/// A Wave's or Ripple's parameters, as 3ds Max has them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    /// Ripple: rings round the centre. Wave: crests along X, travelling along Y.
    pub ripple: bool,
    pub amplitude1: f32,
    pub amplitude2: f32,
    pub wavelength: f32,
    /// In whole wavelengths.
    pub phase: f32,
    pub decay: f32,
    /// Relative to the pivot.
    pub center: [f32; 3],
    /// The box whose width a Wave's two amplitudes are spread over, in object space; the mesh's own when `None`.
    pub extent: Option<Extent>,
    /// The gizmo's placement in object space; the deformation happens in its frame.
    pub gizmo: [[f32; 3]; 4],
    /// The mod context it was added in; it then runs in that frame, over that box.
    pub context: Option<ModContext>,
}

/// Each point rises along Z by `a · sin(2π (d / wavelength + phase)) · e^(−decay |d|)`, `d` its distance
/// from the centre (Ripple) or along Y (Wave). With two amplitudes, Ripple goes from the first along ±X to
/// the second square to X by a smoothstep of the angle from X, which is measured in 3D (noise-2027's MRipple); Wave from the first at the middle of the box's width
/// to the second at its sides, by the square of the distance.
pub fn wave(mesh: &mut Mesh, wave: &Wave) {
    let Wave { ripple, amplitude1, amplitude2, wavelength, phase, decay, center, extent, gizmo, .. } = *wave;
    if wavelength == 0.0 {
        return;
    }
    let (min, max) = extent.unwrap_or_else(|| bounds(&mesh.positions));
    let width = (max[0] - min[0]).max(1e-6);
    in_gizmo(&mut mesh.positions, gizmo, |p| {
        let (x, y) = (p[0] - center[0], p[1] - center[1]);
        let (distance, mix) = if ripple {
            let r = x.hypot(y);
            let whole = r.hypot(p[2] - center[2]);
            let turn = if whole > 0.0 { (x / whole).clamp(-1.0, 1.0).acos() / std::f32::consts::PI } else { 0.0 };
            let u = 2.0 * if turn > 0.5 { 1.0 - turn } else { turn };
            (r, u * u * (3.0 - 2.0 * u))
        } else {
            let u = (2.0 * x / width).abs();
            (y, u * u)
        };
        let amplitude = amplitude1 * (1.0 - mix) + amplitude2 * mix;
        p[2] += amplitude * (std::f32::consts::TAU * (distance / wavelength + phase)).sin() * (-decay * distance.abs()).exp();
    });
}

const PARAMETERS: &[params::Parameter] = &[
    params::number("amplitude1", "Amplitude 1", 0.0).length(),
    params::number("amplitude2", "Amplitude 2", 0.0).length(),
    params::number("wavelength", "Wave Length", 50.0).length(),
    params::number("phase", "Phase", 0.0),
    params::number("decay", "Decay", 0.0).at_least(0.0),
    CENTER,
    params::extent(),
    GIZMO,
    CONTEXT,
];

const fn spec(name: &'static str, label: &'static str) -> ModifierSpec {
    ModifierSpec { name, label, parameters: PARAMETERS, selection: SelectionUse::Fit, topology: false, note: None }
}

impl Wave {
    pub const SPEC: ModifierSpec = spec("wave", "Wave");
    pub const RIPPLE_SPEC: ModifierSpec = spec("ripple", "Ripple");

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        wave(mesh, self);
        None
    }

    /// Fitted to `fit` when it has no box of its own.
    pub fn fitted(&self, fit: Option<Extent>) -> Self {
        if self.extent.is_some() || self.context.is_some() { *self } else { Wave { extent: fit, gizmo: centred_on(self.gizmo, fit), ..*self } }
    }
}

#[cfg(feature = "json")]
impl Wave {
    pub fn from_json(s: &Settings, ripple: bool) -> Self {
        Wave {
            ripple,
            amplitude1: s.number("amplitude1"),
            amplitude2: s.number("amplitude2"),
            wavelength: s.number("wavelength"),
            phase: s.number("phase"),
            decay: s.number("decay"),
            center: s.vector3_or_default("center"),
            extent: s.extent(),
            gizmo: s.rows("gizmo").unwrap_or(IDENTITY),
            context: s.context(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "type": if self.ripple { "ripple" } else { "wave" }, "amplitude1": self.amplitude1, "amplitude2": self.amplitude2, "wavelength": self.wavelength,
            "phase": self.phase, "decay": self.decay, "center": self.center, "extent": extent_json(&self.extent), "gizmo": self.gizmo, "context": context_json(&self.context),
        })
    }
}
