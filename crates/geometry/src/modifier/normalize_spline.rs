//! Normalize Spline: knots at even distances along each spline. The math is
//! [`crate::shapes::edit::normalize_spline`].

use super::params::{self, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "normalizespline",
    label: "Normalize Spline",
    parameters: &[params::number("length", "Seg Length", 20.0).length().at_least(0.001)],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some("Takes a shape: on a stack that starts from one (ModifierStack.fromShape)."),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &mut crate::shapes::Shape) {
    crate::shapes::edit::normalize_spline(shape, s.number("length"));
}
