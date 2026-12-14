//! Spline Mirror: a shape joined to its mirror image across a plane through the origin. The
//! math is [`crate::shapes::edit::mirror`].

use super::params::{self, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "splinemirror",
    label: "Spline Mirror",
    parameters: &[
        params::choice("axis", "Mirror Axis", params::AXES, "x"),
        params::boolean("flip", "Flip", false),
        params::boolean("slice", "Slice Along Mirror", true),
        params::boolean("weld", "Weld Seam", true),
        params::number("threshold", "Threshold", 10.0).length().at_least(0.0),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some("Takes a shape: on a stack that starts from one (ModifierStack.fromShape)."),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &mut crate::shapes::Shape) {
    crate::shapes::edit::mirror(
        shape,
        &crate::shapes::edit::Mirroring {
            axis: s.choice("axis"),
            flip: s.flag("flip"),
            slice: s.flag("slice"),
            weld: s.flag("weld"),
            threshold: s.number("threshold"),
        },
    );
}
