//! Lathe: a shape turned about an axis. The math is [`crate::shapes::lathe`].

use super::params::{self, Default, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "lathe",
    label: "Lathe",
    parameters: &[
        params::number("degrees", "Degrees", 360.0).degrees().range(0.0, 360.0).hint("Max builds a turn below 0 as none at all"),
        params::integer("segments", "Segments", 16.0, 3.0, 10000.0),
        params::vector3("origin", "Axis Position", Default::Vector3([0.0; 3])).length().hint("Where the axis passes, in object space"),
        params::vector3("axis", "Axis Direction", Default::Vector3([0.0, 1.0, 0.0])).hint("Max's Direction buttons: Y by default"),
        params::boolean("capStart", "Cap Start", false).hint("A closed spline turned less than all the way round: its first end closed over"),
        params::boolean("capEnd", "Cap End", false).hint("And its last end"),
        params::boolean("weldCore", "Weld Core", false)
            .hint("Points on the axis made one vertex, so the faces round it are triangles: within 1 % of the farthest point's distance, under 0.01"),
        params::boolean("mapCoords", "Generate Mapping Coords.", false)
            .hint("U along each spline by length, 0 at its first point to 1; V round the turn, 0 at its start to 1 at its end"),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some("Takes a shape: on a stack that starts from one (ModifierStack.fromShape)."),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &crate::shapes::Shape) -> crate::Mesh {
    let axis = crate::shapes::normalize(s.vector3_or_default("axis"));
    use crate::shapes::{LatheOptions, ShapeMapping};
    let options = LatheOptions {
        cap_start: s.flag("capStart"),
        cap_end: s.flag("capEnd"),
        weld_core: s.flag("weldCore"),
        mapping: if s.flag("mapCoords") { ShapeMapping::Unit } else { ShapeMapping::None },
    };
    crate::shapes::lathe_with(&shape.splines, shape.interpolation, s.number("degrees"), s.count("segments"), s.vector3_or_default("origin"), axis, options)
}
