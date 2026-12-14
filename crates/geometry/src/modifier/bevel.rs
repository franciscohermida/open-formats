//! Bevel: a shape raised through up to three levels, each a height and an outline. The math is
//! [`crate::shapes::bevel`].

use super::params::{self, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "bevel",
    label: "Bevel",
    parameters: &[
        params::number("startOutline", "Start Outline", 0.0).length(),
        params::number("height1", "Level 1 Height", 0.0).length(),
        params::number("outline1", "Level 1 Outline", 0.0).length(),
        params::boolean("useLevel2", "Level 2", false),
        params::number("height2", "Level 2 Height", 0.0).length(),
        params::number("outline2", "Level 2 Outline", 0.0).length(),
        params::boolean("useLevel3", "Level 3", false),
        params::number("height3", "Level 3 Height", 0.0).length(),
        params::number("outline3", "Level 3 Outline", 0.0).length(),
        params::boolean("capStart", "Cap Start", true),
        params::boolean("capEnd", "Cap End", true),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some("Takes a shape: on a stack that starts from one (ModifierStack.fromShape)."),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &crate::shapes::Shape) -> crate::Mesh {
    let mut levels = vec![(s.number("height1"), s.number("outline1"))];
    if s.flag("useLevel2") {
        levels.push((s.number("height2"), s.number("outline2")));
    }
    if s.flag("useLevel3") {
        levels.push((s.number("height3"), s.number("outline3")));
    }
    crate::shapes::bevel(&shape.splines, shape.interpolation, s.number("startOutline"), &levels, s.flag("capStart"), s.flag("capEnd"))
}
