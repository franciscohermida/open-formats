//! Path Deform: the mesh bent along a path, as 3ds Max's object-space Path Deform. Evidence: probes of
//! Max 2027 on bars 300 long round an L-shaped path (path-deform-2027).
//!
//! The path is laid at the pivot: its first knot there, its own place in the scene ignored, and turned
//! so it starts along the chosen axis (X as drawn; for Y turned +90° about Z; for Z turned so its X runs
//! up Z), half a turn more about Z with Flip (about Y for the Z axis: not checked against Max). A point
//! goes along the path by its coordinate on that axis, times Stretch, plus Percent of the path's length;
//! its other two coordinates stay its offset from the path, turned by Rotation and by Twist's share of
//! the way along (none before the start, all of it past the end), then carried round every turn the
//! path makes. At a corner a point takes the next segment's way; before the start and past the end the
//! path carries on straight.
//!
//! Curved segments are followed as their stepped points, so a point on a curve can be off Max's by
//! the steps' sag; the result says so.

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::shapes::Shape;

/// Path Deform's settings. Angles in radians; Percent a share of the length.
#[derive(Debug, Clone, PartialEq)]
pub struct PathDeform {
    pub path: Option<Shape>,
    /// The node the path was picked from, by name, for an editor that keeps the pick live (the engine reads only `path`).
    pub path_node: Option<String>,
    pub axis: usize,
    pub percent: f32,
    pub stretch: f32,
    pub rotation: f32,
    pub twist: f32,
    pub flip: bool,
}

type Rotation = [[f32; 3]; 3];

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { a.map(|c| c / l) } else { a }
}
/// `r` times `v` (a column).
fn turn(r: &Rotation, v: [f32; 3]) -> [f32; 3] {
    [dot(r[0], v), dot(r[1], v), dot(r[2], v)]
}
/// `a` after `b`.
fn compose(a: &Rotation, b: &Rotation) -> Rotation {
    let column = |j: usize| [b[0][j], b[1][j], b[2][j]];
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| dot(a[i], column(j))))
}
const IDENTITY: Rotation = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// A turn by `angle` about the unit `axis`.
fn about(axis: [f32; 3], angle: f32) -> Rotation {
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}
/// The turn taking unit `a` to unit `b`, the short way.
fn between(a: [f32; 3], b: [f32; 3]) -> Rotation {
    let axis = cross(a, b);
    let sine = dot(axis, axis).sqrt();
    let cosine = dot(a, b);
    if sine < 1e-7 {
        if cosine > 0.0 {
            return IDENTITY;
        }
        // Half a turn about any axis square to `a`.
        let side = if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        return about(unit(cross(a, side)), std::f32::consts::PI);
    }
    about(axis.map(|c| c / sine), sine.atan2(cosine))
}

impl PathDeform {
    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        let Some(shape) = self.path.as_ref() else { return Some("No path is given: the mesh is left as it is.") };
        let spline = shape.splines.first()?;
        let mut points = spline.points(shape.interpolation);
        if spline.closed
            && let Some(&first) = points.first()
        {
            points.push(first);
        }
        points.dedup_by(|a, b| dot(sub(*a, *b), sub(*a, *b)) < 1e-12);
        if points.len() < 2 {
            return None;
        }
        let curved = spline.knots.iter().any(|k| !k.line && (k.in_handle != k.point || k.out_handle != k.point));
        // The path laid at the pivot, turned to start along the axis.
        let axis = self.axis.min(2);
        let lay: Rotation = match axis {
            0 => IDENTITY,
            1 => about([0.0, 0.0, 1.0], std::f32::consts::FRAC_PI_2),
            _ => about([0.0, 1.0, 0.0], -std::f32::consts::FRAC_PI_2),
        };
        let lay = if self.flip { compose(&about(if axis == 2 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] }, std::f32::consts::PI), &lay) } else { lay };
        let start = points[0];
        let path: Vec<[f32; 3]> = points.iter().map(|&p| turn(&lay, sub(p, start))).collect();
        let tangents: Vec<[f32; 3]> = path.windows(2).map(|w| unit(sub(w[1], w[0]))).collect();
        let mut at = vec![0.0f32];
        for w in path.windows(2) {
            at.push(at.last().unwrap() + dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt());
        }
        let length = *at.last().unwrap();
        if length <= 0.0 {
            return None;
        }
        // Each segment's turn from the first, carried round every corner.
        // The frame at the start: the turn from the laid path's X (the axis) to the way the path starts, so a path
        // that does not start along its own X still carries the mesh square to itself. Every probed path started along X,
        // where this is no turn at all (ours past that).
        let start_turn = between(turn(&lay, [1.0, 0.0, 0.0]), tangents[0]);
        let mut carried = vec![start_turn];
        for k in 1..tangents.len() {
            let step = between(tangents[k - 1], tangents[k]);
            carried.push(compose(&step, &carried[k - 1]));
        }
        let eps = 1e-5 * length.max(1.0);
        let last = tangents.len() - 1;
        let along = |s: f32| -> ([f32; 3], Rotation) {
            if s <= 0.0 {
                return (tangents[0].map(|c| c * s), carried[0]);
            }
            if s >= length {
                let end = path[path.len() - 1];
                return ([0, 1, 2].map(|j| end[j] + tangents[last][j] * (s - length)), carried[last]);
            }
            // A point at a corner takes the next segment.
            let k = at.partition_point(|&a| a <= s + eps).saturating_sub(1).min(last);
            let t = ((s - at[k]) / (at[k + 1] - at[k]).max(1e-12)).max(0.0);
            ([0, 1, 2].map(|j| path[k][j] + (path[k + 1][j] - path[k][j]) * t), carried[k])
        };
        let mut e = [0.0f32; 3];
        e[axis] = 1.0;
        for p in &mut mesh.positions {
            let a = p[axis];
            // Flipped, the path runs the other way along the axis.
            let s = self.stretch * if self.flip { -a } else { a } + self.percent * length;
            let mut offset = *p;
            offset[axis] = 0.0;
            let spin = about(e, self.rotation + self.twist * (s / length).clamp(0.0, 1.0));
            let (point, frame) = along(s);
            let moved = turn(&frame, turn(&spin, offset));
            *p = [0, 1, 2].map(|j| point[j] + moved[j]);
        }
        mesh.diagonals = Vec::new();
        curved.then_some("approximate: curved segments are followed as their stepped points")
    }
}

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "pathdeform",
    label: "Path Deform",
    parameters: &[
        params::shape("path", "Path")
            .hint("The path's shape (its own space; it is laid at the pivot), as `shapePoints` and `fromShape` take one: Max's picked path"),
        params::number("percent", "Percent", 0.0).hint("Percent of the path's length the mesh is moved along it"),
        params::number("stretch", "Stretch", 1.0),
        params::number("rotation", "Rotation", 0.0).degrees(),
        params::number("twist", "Twist", 0.0).degrees().hint("Turns the mesh about the path by this much over the path's length"),
        params::choice("axis", "Path Deform Axis", params::AXES, "z"),
        params::boolean("flip", "Flip", false),
    ],
    selection: SelectionUse::Deform,
    topology: false,
    note: Some("The path is given inline (`path`), in its own space: it is laid at the pivot, starting along the axis."),
};

#[cfg(feature = "json")]
impl PathDeform {
    pub fn from_json(s: &Settings) -> Result<PathDeform, String> {
        let path = match s.value.get("path").filter(|v| !v.is_null()) {
            Some(v) => Some(Shape::from_json(v)?),
            None => None,
        };
        Ok(PathDeform {
            path,
            path_node: s.value.get("pathNode").and_then(serde_json::Value::as_str).map(str::to_string),
            axis: s.choice("axis"),
            percent: s.number("percent") / 100.0,
            stretch: s.number("stretch"),
            rotation: s.angle("rotation"),
            twist: s.angle("twist"),
            flip: s.flag("flip"),
        })
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "pathdeform",
            "path": self.path.as_ref().map(Shape::to_json),
            "pathNode": self.path_node,
            "percent": self.percent * 100.0,
            "stretch": self.stretch,
            "rotation": self.rotation.to_degrees(),
            "twist": self.twist.to_degrees(),
            "axis": params::AXES[self.axis],
            "flip": self.flip,
        })
    }
}

#[cfg(all(test, feature = "json"))]
mod tests {
    use super::*;
    use crate::shapes::{Interpolation, Knot, KnotKind, Spline};

    fn l_path(first: [f32; 3]) -> Shape {
        let knot = |p: [f32; 3]| Knot { kind: KnotKind::Corner, line: true, point: p, in_handle: p, out_handle: p };
        let at = |x: f32, y: f32| knot([first[0] + x, first[1] + y, first[2]]);
        Shape {
            splines: vec![Spline { closed: false, knots: vec![at(0.0, 0.0), at(100.0, 0.0), at(100.0, 100.0)] }],
            interpolation: Interpolation { steps: 6, optimize: true },
            render: None,
        }
    }

    fn deform(p: [f32; 3], settings: serde_json::Value) -> [f32; 3] {
        let mut value = settings;
        value["type"] = "pathdeform".into();
        let modifier = PathDeform::from_json(&Settings { value: &value, spec: &SPEC }).unwrap();
        let mut mesh = Mesh::new(vec![p], Vec::new());
        modifier.apply(&mut mesh);
        mesh.positions[0]
    }

    #[track_caller]
    fn near(a: [f32; 3], b: [f32; 3]) {
        assert!((0..3).all(|k| (a[k] - b[k]).abs() < 2e-3), "{a:?} not {b:?}");
    }

    #[test]
    fn a_bar_bends_round_the_path_as_max_bends_it() {
        use serde_json::json;
        // In the bar's own space (pivot at x = 50 in the probes): Max's points less (50, 0, -1).
        let path = l_path([0.0, 0.0, 0.0]).to_json();
        let x = |p, more: serde_json::Value| {
            let mut v = json!({ "path": path, "axis": "x" });
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            deform(p, v)
        };
        near(x([-150.0, -1.0, 0.0], json!({})), [-150.0, -1.0, 0.0]);
        near(x([100.0, -1.0, 0.0], json!({})), [101.0, 0.0, 0.0]);
        near(x([150.0, -1.0, 0.0], json!({})), [101.0, 50.0, 0.0]);
        near(x([50.0, -1.0, 0.0], json!({ "percent": 25 })), [101.0, 0.0, 0.0]);
        near(x([-150.0, -1.0, 0.0], json!({ "stretch": 1.5 })), [-225.0, -1.0, 0.0]);
        near(x([75.0, -1.0, 0.0], json!({ "stretch": 1.5 })), [101.0, 12.5, 0.0]);
        near(x([0.0, -1.0, 0.0], json!({ "rotation": 90 })), [0.0, 0.0, -1.0]);
        near(x([25.0, -1.0, 0.0], json!({ "twist": 90 })), [25.0, -0.98079, -0.19509]);
        near(x([150.0, -1.0, 0.0], json!({ "twist": 90 })), [100.38268, 50.0, -0.92388]);
        near(x([150.0, -1.0, 0.0], json!({ "twist": 90, "stretch": 2 })), [100.0, 200.0, -1.0]);
        near(x([-150.0, -1.0, 0.0], json!({ "flip": true })), [-99.0, -50.0, 0.0]);
        near(x([150.0, -1.0, 0.0], json!({ "flip": true })), [150.0, -1.0, 0.0]);
        // The path's first knot goes to the pivot, wherever it is drawn.
        let off = l_path([30.0, 20.0, 0.0]).to_json();
        near(deform([150.0, -1.0, 0.0], json!({ "path": off, "axis": "x" })), [101.0, 50.0, 0.0]);
    }

    #[test]
    fn a_path_that_starts_another_way_carries_the_mesh_square_to_it() {
        use serde_json::json;
        // A straight path up +Y: a bar along X follows it whole, its offsets turned with it, not flattened.
        let knot = |p: [f32; 3]| Knot { kind: KnotKind::Corner, line: true, point: p, in_handle: p, out_handle: p };
        let up = Shape {
            splines: vec![Spline { closed: false, knots: vec![knot([0.0, 0.0, 0.0]), knot([0.0, 100.0, 0.0])] }],
            interpolation: Interpolation { steps: 6, optimize: true },
            render: None,
        };
        let path = up.to_json();
        near(deform([50.0, -1.0, 0.0], json!({ "path": path, "axis": "x" })), [1.0, 50.0, 0.0]);
        near(deform([50.0, 0.0, 2.0], json!({ "path": path, "axis": "x" })), [0.0, 50.0, 2.0]);
    }

    #[test]
    fn the_other_axes_lay_the_path_as_max_does() {
        use serde_json::json;
        let path = l_path([0.0, 0.0, 0.0]).to_json();
        // A bar up Z standing on its pivot: Max's (-1, -1, 200) from (-1, -1, 300) in its own space.
        near(deform([-1.0, -1.0, 300.0], json!({ "path": path, "axis": "z" })), [-1.0, 200.0, 101.0]);
        // Along Y, pivot at y = 50: Max's (-50, 149) from (-1, 100).
        near(deform([-1.0, 150.0, 0.0], json!({ "path": path, "axis": "y" })), [-50.0, 99.0, 0.0]);
        near(deform([-1.0, -150.0, 0.0], json!({ "path": path, "axis": "y", "flip": true })), [50.0, -101.0, 0.0]);
    }
}
