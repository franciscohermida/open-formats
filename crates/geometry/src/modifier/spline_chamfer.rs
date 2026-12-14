//! Spline Chamfer: corners cut and rounded. The math is [`crate::shapes::edit::corners`]. Its knots are
//! checked against Max (spline-ops-2027's MChamfer, MChamferDepth); its handles on corners that are not
//! right angles are close.

use super::params::{self, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "splinechamfer",
    label: "Spline Chamfer",
    parameters: &[
        params::number("amount", "Amount", 1.0).length().at_least(0.0),
        params::number("depth", "Depth", 0.5).range(0.0, 2.0).hint("0 cuts straight, 0.5 rounds as a fillet does"),
        params::boolean("useRadius", "Use Fixed Radius", false),
        params::boolean("useMinAngle", "Min Angle", true),
        params::number("minAngle", "Min Angle Value", 20.0).degrees(),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some("Takes a shape: on a stack that starts from one (ModifierStack.fromShape)."),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &mut crate::shapes::Shape) {
    use crate::shapes::edit::{Corners, corners};
    let settings = Corners {
        amount: s.number("amount"),
        depth: s.number("depth"),
        radius: s.flag("useRadius"),
        min_angle: if s.flag("useMinAngle") { s.angle("minAngle") } else { 0.0 },
    };
    for spline in &mut shape.splines {
        corners(spline, settings, |_| true);
    }
}
