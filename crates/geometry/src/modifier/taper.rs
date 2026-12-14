//! Taper.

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

/// Which axes a Taper scales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaperEffect {
    /// The first axis after the taper's axis (X for a Z taper).
    First,
    /// The second (Y for a Z taper).
    Second,
    /// Both.
    Both,
}

/// A Taper's parameters, as 3ds Max's Taper modifier has them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taper {
    /// How much wider (or narrower, below 0) the far end becomes: 0.5 is half as wide again.
    pub amount: f32,
    /// How much the middle bulges (above 0) or pinches.
    pub curve: f32,
    /// 0 X, 1 Y, 2 Z: the axis along which the taper grows.
    pub axis: usize,
    pub effect: TaperEffect,
    /// Taper both ways from the centre alike.
    pub symmetric: bool,
    pub center: [f32; 3],
    pub extent: Option<([f32; 3], [f32; 3])>,
    /// The gizmo's placement in object space, as Bend's.
    pub gizmo: [[f32; 3]; 4],
    /// Limit Effect: (upper, lower) along the axis from the centre. A point past a limit scales as the limit does.
    pub limit: Option<(f32, f32)>,
    /// The mod context it was added in; it then runs in that frame, over that box.
    pub context: Option<ModContext>,
}

/// Taper: at height `h` above the centre over an extent `l`, with `t = h / l`, the effect axes are
/// scaled by `1 + amount · t + curve · t (1 − t)` (taper-2027: a box tapered 0.5 with curve 0.4
/// is 1.35 times as wide halfway up, 1.5 at the top).
pub fn taper(mesh: &mut Mesh, taper: &Taper) {
    let Taper { amount, curve, axis, effect, symmetric, center, extent, gizmo, limit, .. } = *taper;
    let axis = axis.min(2);
    if amount == 0.0 && curve == 0.0 {
        return;
    }
    let (u, v) = other_axes(axis);
    let (min, max) = extent.unwrap_or_else(|| bounds(&mesh.positions));
    let length = max[axis] - min[axis];
    if length <= 0.0 {
        return;
    }
    in_gizmo(&mut mesh.positions, gizmo, |p| {
        let h = p[axis] - center[axis];
        let h = limit.map_or(h, |(upper, lower)| h.clamp(lower.min(upper), upper.max(lower)));
        let h = if symmetric { h.abs() } else { h };
        let t = h / length;
        let f = 1.0 + amount * t + curve * t * (1.0 - t);
        if effect != TaperEffect::Second {
            p[u] = center[u] + (p[u] - center[u]) * f;
        }
        if effect != TaperEffect::First {
            p[v] = center[v] + (p[v] - center[v]) * f;
        }
    });
}

const EFFECTS: &[&str] = &["first", "second", "both"];

impl Taper {
    pub const SPEC: ModifierSpec = ModifierSpec {
        name: "taper",
        label: "Taper",
        parameters: &[
            params::number("amount", "Amount", 0.0).range(-10.0, 10.0),
            params::number("curve", "Curve", 0.0).range(-10.0, 10.0),
            params::choice("axis", "Primary", AXES, "z"),
            params::choice("effect", "Effect", EFFECTS, "both").hint("Which of the other two axes are scaled, in order after the primary"),
            params::boolean("symmetric", "Symmetry", false),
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
        taper(mesh, self);
        None
    }

    /// Fitted to `fit` when it has no box of its own.
    pub fn fitted(&self, fit: Option<Extent>) -> Self {
        if self.extent.is_some() || self.context.is_some() { *self } else { Taper { extent: fit, gizmo: centred_on(self.gizmo, fit), ..*self } }
    }
}

#[cfg(feature = "json")]
impl Taper {
    pub fn from_json(s: &Settings) -> Self {
        Taper {
            amount: s.number("amount"),
            curve: s.number("curve"),
            axis: s.choice("axis"),
            effect: [TaperEffect::First, TaperEffect::Second, TaperEffect::Both][s.choice("effect")],
            symmetric: s.flag("symmetric"),
            center: s.vector3_or_default("center"),
            extent: s.extent(),
            gizmo: s.rows("gizmo").unwrap_or(IDENTITY),
            limit: s.flag("limitEffect").then(|| (s.number("upperLimit"), s.number("lowerLimit"))),
            context: s.context(),
        }
    }

    pub fn to_json(&self) -> Value {
        let effect = match self.effect {
            TaperEffect::First => "first",
            TaperEffect::Second => "second",
            TaperEffect::Both => "both",
        };
        json!({
            "type": "taper", "amount": self.amount, "curve": self.curve, "axis": AXES[self.axis.min(2)], "effect": effect,
            "symmetric": self.symmetric, "center": self.center, "extent": extent_json(&self.extent), "gizmo": self.gizmo, "context": context_json(&self.context), "limitEffect": self.limit.is_some(), "upperLimit": self.limit.map_or(0.0, |l| l.0), "lowerLimit": self.limit.map_or(0.0, |l| l.1),
        })
    }
}
