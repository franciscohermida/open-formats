//! Sweep: a section carried along a shape. The math is [`crate::shapes::sweep`].

use super::params::{self, ModifierSpec, SelectionUse};

/// The built-in sections, in the order of Max's list.
pub const SECTIONS: &[&str] = &["angle", "bar", "channel", "cylinder", "halfRound", "pipe", "quarterRound", "tee", "tube", "wideFlange", "egg", "ellipse"];

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "sweep",
    label: "Sweep",
    parameters: &[
        params::choice("section", "Built-In Section", SECTIONS, "angle"),
        params::boolean("mirrorXZ", "Mirror On XZ Plane", false),
        params::boolean("mirrorXY", "Mirror On XY Plane", false),
        params::number("xOffset", "X Offset", 0.0).length(),
        params::number("yOffset", "Y Offset", 0.0).length(),
        params::number("angle", "Angle", 0.0).degrees(),
        params::integer("pivot", "Pivot Alignment", -1.0, -1.0, 8.0)
            .hint("One of the nine buttons, 0 to 8: that point of the section's box sits on the path; -1 for none, the section's own pivot"),
        params::boolean("banking", "Banking", true),
        params::boolean("smoothSection", "Smooth Section", true),
        params::boolean("smoothPath", "Smooth Path", true),
        params::boolean("mapCoords", "Gen. Mapping Coords", false),
        params::boolean("materialIds", "Generate Material IDs", true),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some(
        "Takes a shape: on a stack that starts from one (ModifierStack.fromShape). `customSection` holds a shape to use in place of the built-in section; `sectionSize` a built-in section's own settings.",
    ),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, shape: &crate::shapes::Shape) -> Result<crate::Mesh, String> {
    use crate::shapes::{Shape, sweep};
    let section = match s.value.get("customSection").filter(|c| !c.is_null()) {
        Some(custom) => Shape::from_json(custom)?,
        None => match s.value.get("sectionSize").filter(|c| !c.is_null()) {
            Some(size) => {
                // A built-in section with its own settings is that parametric shape.
                let name = SECTIONS[s.choice("section")];
                let mut settings = size.clone();
                settings["type"] = serde_json::Value::from(built_in_shape(name));
                section_of(name, &settings)?
            }
            None => sweep::built_in(s.choice("section")).ok_or("no such section")?,
        },
    };
    let mut sweep = sweep::Sweep::new(section);
    sweep.mirror_xz = s.flag("mirrorXZ");
    sweep.mirror_xy = s.flag("mirrorXY");
    sweep.x_offset = s.number("xOffset");
    sweep.y_offset = s.number("yOffset");
    sweep.angle = s.angle("angle");
    let pivot = s.number("pivot");
    sweep.pivot = (pivot >= 0.0).then_some(pivot as u8);
    sweep.banking = s.flag("banking");
    sweep.smooth_section = s.flag("smoothSection");
    sweep.smooth_path = s.flag("smoothPath");
    sweep.map_coords = s.flag("mapCoords");
    sweep.material_ids = s.flag("materialIds");
    Ok(sweep.apply(&shape.splines, shape.interpolation))
}

#[cfg(feature = "json")]
fn built_in_shape(name: &str) -> &'static str {
    match name {
        "angle" => "angle",
        "bar" => "rectangle",
        "channel" => "channel",
        "cylinder" => "circle",
        "tee" => "tee",
        "tube" => "wrectangle",
        "wideFlange" => "wideflange",
        "egg" => "egg",
        "ellipse" => "ellipse",
        _ => "arc",
    }
}

#[cfg(feature = "json")]
fn section_of(name: &str, settings: &serde_json::Value) -> Result<crate::shapes::Shape, String> {
    use crate::shapes::{Interpolation, Shape, builders};
    let radius = settings.get("radius").and_then(serde_json::Value::as_f64).unwrap_or(3.0) as f32;
    let splines = match name {
        "halfRound" => vec![builders::arc(radius, 0.0, 180.0, true, false)],
        "quarterRound" => vec![builders::arc(radius, 0.0, 90.0, true, false)],
        "pipe" => {
            let thickness = settings.get("thickness").and_then(serde_json::Value::as_f64).unwrap_or(0.5) as f32;
            builders::donut(radius, radius - thickness)
        }
        _ => return Shape::parametric(settings),
    };
    Ok(Shape { splines, interpolation: Interpolation { steps: 6, optimize: true }, render: None })
}
