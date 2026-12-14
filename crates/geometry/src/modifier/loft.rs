//! Loft: shapes at levels along the shape below, which is its path. The math is [`crate::shapes::loft`], checked against
//! 19 Lofts made by hand in Max 2027; what is not Max's yet is listed in its header.

use super::params::{self, ModifierSpec, SelectionUse};

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "loft",
    label: "Loft",
    parameters: &[
        params::integer("shapeSteps", "Shape Steps", 5.0, 0.0, 100.0).hint("Points inside each segment of every shape, straight ones too"),
        params::integer("pathSteps", "Path Steps", 5.0, 0.0, 100.0).hint("Points inside each segment of the path, straight ones too"),
        params::boolean("optimizeShapes", "Optimize Shapes", false).hint("No shape steps on a shape's straight segments"),
        params::boolean("optimizePath", "Optimize Path", false).hint("No path steps on the path's straight segments"),
        params::boolean("adaptivePath", "Adaptive Path Steps", true).hint("A ring also at every shape's level and every deformation point"),
        params::boolean("contour", "Contour", true).hint("Each shape turns to face along the path; off, all keep the first one's facing"),
        params::boolean("banking", "Banking", true).hint("Shapes carried round the path's turns without twisting; off, each keeps its Y as near up as it can"),
        params::boolean("constantCrossSection", "Constant Cross-Section", true).hint("Shapes widened at a bend so the skin keeps its width"),
        params::boolean("linearInterpolation", "Linear Interpolation", false).hint("Straight between shapes; off, a smooth curve through them"),
        params::boolean("flipNormals", "Flip Normals", false),
        params::boolean("quadSides", "Quad Sides", true).hint("Quads between rings; off, triangles"),
        params::boolean("capStart", "Cap Start", true),
        params::boolean("capEnd", "Cap End", true),
        params::choice("capType", "Cap Type", &["morph", "grid"], "morph").hint("Grid is built as Morph for now"),
        params::boolean("smoothLength", "Smooth Length", true),
        params::boolean("smoothWidth", "Smooth Width", true),
        params::boolean("mapCoords", "Apply Mapping", false),
        params::number("lengthRepeat", "Length Repeat", 1.0),
        params::number("widthRepeat", "Width Repeat", 1.0),
        params::boolean("normalize", "Normalize", true).hint("Mapping by length along the path and round the shapes; off, by ring and by point"),
        params::boolean("materialIds", "Generate Material IDs", true),
    ],
    selection: SelectionUse::Whole,
    topology: true,
    note: Some(
        "Takes a shape, its path: on a stack that starts from one (ModifierStack.fromShape). `shapes` lists the shapes, each \
         `{ at, shape, node? }`: its level along the path in percent of its length, the shape in its own space (its pivot on \
         the path), and the node it was picked from (the engine reads only `shape`). Deformations are curves, each a list of \
         `{ at, value, in?, out? }` (at in percent of the path, Bezier handles as [along, value] offsets): `scaleX`, `scaleY` \
         (percent; Y as X when it has none), `twist` (degrees), `teeterX`, `teeterY` (degrees; Y as X when it has none), \
         `bevel` (an amount taken in). Checked against Max 2027 (vertices within 0.04 on 15 of 19 Lofts made by hand); unequal \
         shapes, Grid caps and a Helix path are not Max's yet.",
    ),
};

#[cfg(feature = "json")]
pub fn run(s: &params::Settings, path: &crate::shapes::Shape) -> Result<crate::Mesh, String> {
    use crate::shapes::Shape;
    use crate::shapes::loft::{CapType, Curve, CurvePoint, Loft, LoftShape};
    use serde_json::Value;
    let mut shapes = Vec::new();
    for (k, entry) in s.value.get("shapes").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let at = entry.get("at").and_then(Value::as_f64).unwrap_or(0.0) as f32 / 100.0;
        let Some(shape) = entry.get("shape").filter(|v| !v.is_null()) else { continue };
        let shape = Shape::from_json(shape).map_err(|e| format!("loft shape {k}: {e}"))?;
        shapes.push(LoftShape { at: at.clamp(0.0, 1.0), shape });
    }
    let pair = |v: Option<&Value>| -> Option<[f32; 2]> {
        let a = v?.as_array()?;
        Some([a.first()?.as_f64()? as f32 / 100.0, a.get(1)?.as_f64()? as f32])
    };
    let curve = |key: &str| -> Option<Curve> {
        let list = s.value.get(key)?.as_array()?;
        let mut points: Vec<CurvePoint> = list
            .iter()
            .filter_map(|p| {
                Some(CurvePoint {
                    at: p.get("at")?.as_f64()? as f32 / 100.0,
                    value: p.get("value")?.as_f64()? as f32,
                    in_handle: pair(p.get("in")),
                    out_handle: pair(p.get("out")),
                })
            })
            .collect();
        points.sort_by(|a, b| a.at.total_cmp(&b.at));
        (!points.is_empty()).then_some(Curve { points })
    };
    let mut loft = Loft::new(shapes);
    loft.path_length_steps = path.interpolation.steps;
    loft.shape_steps = s.count("shapeSteps");
    loft.path_steps = s.count("pathSteps");
    loft.optimize_shapes = s.flag("optimizeShapes");
    loft.optimize_path = s.flag("optimizePath");
    loft.adaptive_path = s.flag("adaptivePath");
    loft.contour = s.flag("contour");
    loft.banking = s.flag("banking");
    loft.constant_cross_section = s.flag("constantCrossSection");
    loft.linear = s.flag("linearInterpolation");
    loft.flip_normals = s.flag("flipNormals");
    loft.quad_sides = s.flag("quadSides");
    loft.cap_start = s.flag("capStart");
    loft.cap_end = s.flag("capEnd");
    loft.cap_type = if s.choice("capType") == 1 { CapType::Grid } else { CapType::Morph };
    loft.smooth_length = s.flag("smoothLength");
    loft.smooth_width = s.flag("smoothWidth");
    loft.map_coords = s.flag("mapCoords");
    loft.length_repeat = s.number("lengthRepeat");
    loft.width_repeat = s.number("widthRepeat");
    loft.normalize = s.flag("normalize");
    loft.material_ids = s.flag("materialIds");
    loft.scale_x = curve("scaleX");
    loft.scale_y = curve("scaleY");
    loft.twist = curve("twist");
    loft.teeter_x = curve("teeterX");
    loft.teeter_y = curve("teeterY");
    loft.bevel = curve("bevel");
    loft.apply(&path.splines)
}
