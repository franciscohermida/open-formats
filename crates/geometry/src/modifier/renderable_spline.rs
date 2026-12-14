//! Renderable Spline: a shape's tubes as a mesh. The math is [`crate::shapes::tube`].

use super::params::{self, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "renderablespline",
    label: "Renderable Spline",
    parameters: &[
        params::number("thickness", "Thickness", 1.0).length().at_least(0.0),
        params::integer("sides", "Sides", 12.0, 3.0, 100.0),
        params::number("angle", "Angle", 0.0).degrees(),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some("Takes a shape: on a stack that starts from one (ModifierStack.fromShape)."),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &crate::shapes::Shape) -> crate::Mesh {
    crate::shapes::tube(&shape.splines, shape.interpolation, s.number("thickness"), s.count("sides"), s.angle("angle"))
}
