//! One step of a modifier stack given as JSON, with the sub-object selection that passes up it:
//! what `packages/three-modifiers`' ModifierStack and `applyModifiers` both run.

use serde_json::Value;

use crate::Mesh;
use crate::modifier::params::Settings;
use crate::modifier::{self, Modifier, REGISTRY};
use crate::poly::Poly;
use crate::selection::SubSelection;
use crate::shapes::{self, Shape};

/// What one step leaves: the mesh with its edge numbering (empty when the step changed the
/// polygons, to be walked again), the selection passed up, and a note when the result is known
/// to differ from 3ds Max's.
pub struct Step {
    pub poly: Poly,
    pub selection: Option<SubSelection>,
    pub note: Option<String>,
}

/// Runs `value` (a modifier as JSON) on `poly`, `selection` coming up from below.
///
/// - `{ type: "editpoly", ops, selection? }` replays its operations, then passes up its own
///   selection on the mesh they leave (none at object level);
/// - `{ type: "polyselect", selection }` changes nothing and passes up its selection;
/// - any other modifier runs with the selection ([`Modifier::apply_selected`]) and passes it on
///   when it keeps the polygons; one that changes them drops it, and says so.
pub fn apply_step(poly: &Poly, selection: Option<&SubSelection>, value: &Value) -> Result<Step, String> {
    let spec = value.get("selection").unwrap_or(&Value::Null);
    match value.get("type").and_then(Value::as_str) {
        Some("editpoly") => {
            let mut next = poly.clone();
            next.replay(value.get("ops").unwrap_or(&Value::Null)).map_err(|e| format!("editpoly: {e}"))?;
            let selection = SubSelection::from_json(&next, spec)?;
            Ok(Step { poly: next, selection, note: None })
        }
        // Its operands are other objects, which the JSON cannot carry.
        Some("boolean") => Err("a Boolean takes its operands from ModifierStack.setOperand".into()),
        Some("conform") => Err("a Conform takes its targets from ModifierStack.setOperand".into()),
        Some("polyselect") => {
            let selection = SubSelection::from_json(poly, spec)?;
            Ok(Step { poly: poly.clone(), selection, note: None })
        }
        _ => {
            let modifier = Modifier::from_json(value)?;
            let mut mesh = poly.mesh.clone();
            let mut note = modifier.apply_selected(&mut mesh, selection, &poly.edges).map(std::borrow::Cow::into_owned);
            // Polygons turned round (a mirror) keep their numbering, and the selection with it.
            let kept = mesh.positions.len() == poly.mesh.positions.len()
                && mesh.polygons.len() == poly.mesh.polygons.len()
                && mesh.polygons.iter().zip(&poly.mesh.polygons).all(|(p, q)| p == q || p.iter().eq(q.iter().rev()));
            let selection = if kept {
                selection.cloned()
            } else {
                if selection.is_some() && note.is_none() {
                    note = Some("the sub-object selection does not pass through it".into());
                }
                None
            };
            let edges = if kept { redirected(&poly.edges, &mesh.polygons) } else { Vec::new() };
            Ok(Step { poly: Poly { mesh, edges }, selection, note })
        }
    }
}

/// What a step on a shape leaves.
#[allow(clippy::large_enum_variant)]
pub enum ShapeStep {
    /// Still a shape.
    Shape(Shape),
    /// A mesh: Extrude, Lathe, Bevel, Sweep or Renderable Spline made one, or a modifier that needs one
    /// took the shape's flat surface, as Max does.
    Mesh(Step),
}

/// Runs `value` (a modifier as JSON) on a level that is still a shape. A deformer moves its knots
/// and handles as it would vertices (spline-ops-2027's MBend, MXform).
pub fn apply_shape_step(shape: &Shape, value: &Value) -> Result<ShapeStep, String> {
    let name = value.get("type").and_then(Value::as_str).ok_or("no type")?;
    let spec = REGISTRY.iter().find(|s| s.name == name).ok_or_else(|| format!("unknown modifier {name:?}"))?;
    let s = Settings { value, spec };
    let made = |mesh: Mesh| Ok(ShapeStep::Mesh(Step { poly: Poly::new(mesh), selection: None, note: None }));
    let keep = |change: &dyn Fn(&mut Shape)| {
        let mut next = shape.clone();
        change(&mut next);
        Ok(ShapeStep::Shape(next))
    };
    match name {
        "extrude" => made(modifier::extrude::run(&s, shape)),
        "lathe" => made(modifier::lathe::run(&s, shape)),
        "bevel" => made(modifier::bevel::run(&s, shape)),
        "sweep" => made(modifier::sweep::run(&s, shape)?),
        "loft" => made(modifier::loft::run(&s, shape)?),
        "renderablespline" => made(modifier::renderable_spline::run(&s, shape)),
        "splinechamfer" => keep(&|next| modifier::spline_chamfer::run(&s, next)),
        "normalizespline" => keep(&|next| modifier::normalize_spline::run(&s, next)),
        "splinemirror" => keep(&|next| modifier::spline_mirror::run(&s, next)),
        "editspline" => {
            let mut next = shape.clone();
            for (k, op) in value.get("ops").and_then(Value::as_array).into_iter().flatten().enumerate() {
                next.edit(op).map_err(|e| format!("editspline step {k}: {e}"))?;
            }
            Ok(ShapeStep::Shape(next))
        }
        "bend" | "twist" | "taper" | "ffd" | "xform" | "push" | "noise" | "wave" | "ripple" | "spherify" | "stretch" => {
            let deformer = Modifier::from_json(value)?;
            let mut points =
                Mesh::new(shape.splines.iter().flat_map(|sp| sp.knots.iter().flat_map(|k| [k.point, k.in_handle, k.out_handle])).collect(), Vec::new());
            let note = deformer.apply(&mut points);
            let mut next = shape.clone();
            let mut moved = points.positions.into_iter();
            for knot in next.splines.iter_mut().flat_map(|sp| sp.knots.iter_mut()) {
                knot.point = moved.next().unwrap();
                knot.in_handle = moved.next().unwrap();
                knot.out_handle = moved.next().unwrap();
            }
            let _ = note;
            for spline in &mut next.splines {
                spline.update_handles();
            }
            Ok(ShapeStep::Shape(next))
        }
        _ => {
            // A shape that renders is its tubes to what comes after, as the .max reader has it; one that doesn't, its surface.
            let mesh = match shape.render {
                Some(r) => shapes::tube(&shape.splines, shape.interpolation, r.thickness, r.sides, r.angle),
                None => shapes::surface(shape),
            };
            apply_step(&Poly::new(mesh), None, value).map(ShapeStep::Mesh)
        }
    }
}

/// `edges` each run the way a polygon beside it runs, after polygons were turned round: an edge no
/// polygon runs as it is stored is turned too.
fn redirected(edges: &[[u32; 2]], polygons: &[Vec<u32>]) -> Vec<[u32; 2]> {
    let mut runs = std::collections::HashSet::new();
    for p in polygons {
        for k in 0..p.len() {
            runs.insert([p[k], p[(k + 1) % p.len()]]);
        }
    }
    edges.iter().map(|&[a, b]| if !runs.contains(&[a, b]) && runs.contains(&[b, a]) { [b, a] } else { [a, b] }).collect()
}
