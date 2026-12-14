//! Extrude: a shape raised into a mesh. The math is [`crate::shapes::extrude`].

use super::params::{self, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "extrude",
    label: "Extrude",
    parameters: &[
        params::number("amount", "Amount", 0.0).length(),
        params::integer("segments", "Segments", 1.0, 1.0, 1000.0),
        params::boolean("capStart", "Cap Start", true),
        params::boolean("capEnd", "Cap End", true),
        params::boolean("mapCoords", "Generate Mapping Coords.", false)
            .hint("U along each spline by length, 0 at its first point to 1; V up the extrusion, 0 at the bottom; caps flat across the closed splines' box"),
        params::boolean("realWorldMapSize", "Real-World Map Size", false).hint("With mapping: lengths and heights in the shape's units in place of 0 to 1"),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some("Takes a shape: on a stack that starts from one (ModifierStack.fromShape)."),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &crate::shapes::Shape) -> crate::Mesh {
    use crate::shapes::ShapeMapping;
    let mapping = match (s.flag("mapCoords"), s.flag("realWorldMapSize")) {
        (false, _) => ShapeMapping::None,
        (true, false) => ShapeMapping::Unit,
        (true, true) => ShapeMapping::RealWorld,
    };
    crate::shapes::extrude_mapped(&shape.splines, shape.interpolation, s.number("amount"), s.count("segments"), s.flag("capStart"), s.flag("capEnd"), mapping)
}
