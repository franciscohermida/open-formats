//! Shapes as JSON, as `packages/three-modifiers` takes them: a shape's splines, the parametric
//! shapes' settings, and Editable Spline's operations.

use serde_json::{Value, json};

use super::edit::{self, Corners, Pick, SplineBoolean};
use super::{Interpolation, Knot, KnotKind, Render, Shape, Spline, builders};

fn triple(v: Option<&Value>) -> Option<[f32; 3]> {
    let a = v?.as_array()?;
    Some([0, 1, 2].map(|k| a.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32))
}

fn knot_kind(name: Option<&str>) -> KnotKind {
    match name {
        Some("smooth") => KnotKind::Smooth,
        Some("bezier") => KnotKind::Bezier,
        Some("bezierCorner") => KnotKind::BezierCorner,
        _ => KnotKind::Corner,
    }
}

fn kind_name(kind: KnotKind) -> &'static str {
    match kind {
        KnotKind::Smooth => "smooth",
        KnotKind::Corner => "corner",
        KnotKind::Bezier => "bezier",
        KnotKind::BezierCorner => "bezierCorner",
    }
}

impl Shape {
    /// `{ splines: [{ closed, knots: [{ kind, line, point, in, out }] }], steps, optimize, render }`.
    pub fn to_json(&self) -> Value {
        let splines: Vec<Value> = self
            .splines
            .iter()
            .map(|s| {
                let knots: Vec<Value> = s
                    .knots
                    .iter()
                    .map(|k| json!({ "kind": kind_name(k.kind), "line": k.line, "point": k.point, "in": k.in_handle, "out": k.out_handle }))
                    .collect();
                json!({ "closed": s.closed, "knots": knots })
            })
            .collect();
        let render = self.render.map_or(Value::Null, |r| json!({ "thickness": r.thickness, "sides": r.sides, "angle": r.angle.to_degrees() }));
        json!({ "splines": splines, "steps": self.interpolation.steps, "optimize": self.interpolation.optimize, "render": render })
    }

    /// Reads what [`to_json`](Self::to_json) writes; a knot's handles left out are worked out from
    /// its kind, so `{ point }` alone is a Corner knot.
    pub fn from_json(value: &Value) -> Result<Shape, String> {
        let list = value.get("splines").and_then(Value::as_array).ok_or("a shape has `splines`")?;
        let mut splines = Vec::with_capacity(list.len());
        for s in list {
            let closed = s.get("closed").and_then(Value::as_bool).unwrap_or(false);
            let knots = s.get("knots").and_then(Value::as_array).ok_or("a spline has `knots`")?;
            let mut out = Vec::with_capacity(knots.len());
            for k in knots {
                let point = triple(k.get("point")).ok_or("a knot has a `point`")?;
                out.push(Knot {
                    kind: knot_kind(k.get("kind").and_then(Value::as_str)),
                    line: k.get("line").and_then(Value::as_bool).unwrap_or(false),
                    point,
                    in_handle: triple(k.get("in")).unwrap_or(point),
                    out_handle: triple(k.get("out")).unwrap_or(point),
                });
            }
            let mut spline = Spline { closed, knots: out };
            // What it was given stands, as a file's handles do; only knots with none are worked out.
            if knots.iter().any(|k| k.get("in").is_none() || k.get("out").is_none()) {
                spline.update_handles();
            }
            splines.push(spline);
        }
        let render = value.get("render").filter(|r| !r.is_null()).map(|r| Render {
            thickness: r.get("thickness").and_then(Value::as_f64).unwrap_or(1.0) as f32,
            sides: r.get("sides").and_then(Value::as_u64).unwrap_or(12) as usize,
            angle: (r.get("angle").and_then(Value::as_f64).unwrap_or(0.0) as f32).to_radians(),
        });
        let interpolation = Interpolation {
            steps: value.get("steps").and_then(Value::as_u64).unwrap_or(6).min(100) as usize,
            optimize: value.get("optimize").and_then(Value::as_bool).unwrap_or(true),
        };
        Ok(Shape { splines, interpolation, render })
    }

    /// A parametric shape from its settings, in Max's names (`{ type: "star", radius1: 25, … }`), a
    /// setting left out taking the value a new one has in Max. Takes `steps` and `optimize` too.
    pub fn parametric(value: &Value) -> Result<Shape, String> {
        let num = |name: &str, default: f32| value.get(name).and_then(Value::as_f64).map_or(default, |v| v as f32);
        let flag = |name: &str, default: bool| value.get(name).and_then(Value::as_bool).unwrap_or(default);
        let kind = value.get("type").and_then(Value::as_str).ok_or("a shape has a `type`")?;
        let outline = |on: &str, by: &str, default: bool, thickness: f32| flag(on, default).then(|| num(by, thickness));
        let sync = flag("syncCornerFillets", true);
        let splines = match kind {
            "line" => return Err("a line is given as `splines`".into()),
            "rectangle" => vec![super::rectangle(num("width", 25.0), num("length", 10.0), num("cornerRadius", 0.0))],
            "circle" => vec![super::circle(num("radius", 25.0))],
            "ellipse" => builders::ellipse(num("length", 25.0), num("width", 35.0), outline("outline", "thickness", false, 0.0)),
            "arc" => vec![builders::arc(num("radius", 25.0), num("from", 45.0), num("to", 135.0), flag("pie", false), flag("reverse", false))],
            "donut" => builders::donut(num("radius1", 35.0), num("radius2", 25.0)),
            "ngon" => vec![builders::ngon(
                num("radius", 25.0),
                num("nsides", 6.0) as usize,
                num("scribe", 0.0) as i32,
                num("cornerRadius", 0.0),
                flag("circular", false),
            )],
            "star" => vec![builders::star(
                num("radius1", 25.0),
                num("radius2", 12.0),
                num("numPoints", 6.0) as usize,
                num("distort", 0.0),
                num("fillet1", 0.0),
                num("fillet2", 0.0),
            )],
            "helix" => vec![builders::helix(
                num("radius1", 35.0),
                num("radius2", 15.0),
                num("height", 25.0),
                num("turns", 2.0),
                num("bias", 0.0),
                num("direction", 0.0) == 0.0,
            )],
            "egg" => builders::egg(num("length", 60.0), num("width", 40.0), outline("outline", "thickness", true, 5.0), num("angle", 0.0)),
            "wrectangle" => {
                builders::walled_rectangle(num("length", 30.0), num("width", 40.0), num("thickness", 2.0), num("radius", 0.0), num("radius2", 0.0), sync)
            }
            "channel" => vec![builders::channel(num("length", 30.0), num("width", 40.0), num("thickness", 2.0), num("radius", 0.0), num("radius2", 0.0), sync)],
            "angle" => vec![builders::angle(
                num("length", 30.0),
                num("width", 40.0),
                num("thickness", 2.0),
                num("radius", 0.0),
                num("radius2", 0.0),
                sync,
                num("edgeFillet", 0.0),
            )],
            "tee" => vec![builders::tee(num("length", 30.0), num("width", 40.0), num("thickness", 2.0), num("radius", 0.0))],
            "wideflange" => vec![builders::wide_flange(num("length", 30.0), num("width", 40.0), num("thickness", 2.0), num("radius", 0.0))],
            other => return Err(format!("no shape called {other:?}")),
        };
        let interpolation = Interpolation { steps: num("steps", 6.0).clamp(0.0, 100.0) as usize, optimize: flag("optimize", true) };
        Ok(Shape { splines, interpolation, render: None })
    }

    /// One Editable Spline operation. `request`: `{ op, level, selection, ...settings }`, the
    /// selection `[spline, index]` pairs at vertex and segment level and spline numbers at spline
    /// level. Returns what is selected after it. The operations and their settings are listed in
    /// `packages/three-modifiers`' `editSpline`.
    pub fn edit(&mut self, request: &Value) -> Result<SplineEdited, String> {
        let op = request.get("op").and_then(Value::as_str).ok_or("no op")?;
        let level = request.get("level").and_then(Value::as_str).unwrap_or("vertex");
        let list = request.get("selection").and_then(Value::as_array).cloned().unwrap_or_default();
        let picks: Vec<Pick> = list
            .iter()
            .filter_map(|p| {
                let pair = p.as_array()?;
                Some((pair.first()?.as_u64()? as usize, pair.get(1)?.as_u64()? as usize))
            })
            .collect();
        let splines: Vec<usize> = list.iter().filter_map(Value::as_u64).map(|v| v as usize).collect();
        let num = |name: &str, default: f32| request.get(name).and_then(Value::as_f64).map_or(default, |v| v as f32);
        let flag = |name: &str, default: bool| request.get(name).and_then(Value::as_bool).unwrap_or(default);
        let offset = triple(request.get("offset")).unwrap_or([0.0; 3]);
        let matrix: Option<[[f32; 3]; 4]> = request
            .get("matrix")
            .and_then(Value::as_array)
            .filter(|m| m.len() == 4)
            .and_then(|m| Some([triple(m.first())?, triple(m.get(1))?, triple(m.get(2))?, triple(m.get(3))?]));
        let transform = move |p: [f32; 3]| match matrix {
            Some(m) => [0, 1, 2].map(|k| p[0] * m[0][k] + p[1] * m[1][k] + p[2] * m[2][k] + m[3][k]),
            None => [p[0] + offset[0], p[1] + offset[1], p[2] + offset[2]],
        };
        let mut boolean_used = None;
        let mut note = None;
        let first_spline = |this: &Shape| -> Result<usize, String> {
            splines.first().copied().or_else(|| picks.first().map(|p| p.0)).filter(|&s| s < this.splines.len()).ok_or_else(|| "pick a spline".to_string())
        };
        match op {
            "refine" => {
                let (s, k) = *picks.first().ok_or("refine takes a segment")?;
                let spline = self.splines.get_mut(s).ok_or("no such spline")?;
                spline.refine(k, num("t", 0.5));
            }
            "divide" => {
                // Every chosen segment, as Max divides them (2026-12-11: only the first was), each once, the
                // last of a spline first so the knots one adds leave the numbers of those still to come.
                if picks.is_empty() {
                    return Err("divide takes a segment".into());
                }
                let count = num("count", 1.0).max(1.0) as usize;
                let chosen: std::collections::BTreeSet<Pick> = picks.iter().copied().collect();
                for &(s, k) in chosen.iter().rev() {
                    let spline = self.splines.get_mut(s).ok_or("no such spline")?;
                    if k < spline.segments() {
                        edit::divide(spline, k, count);
                    }
                }
            }
            "move" => {
                // At each level the knots the selection reaches, handles with them, each knot once however many
                // picks reach it.
                let mut reached = std::collections::BTreeSet::new();
                for &(s, k) in &picks {
                    let Some(spline) = self.splines.get(s) else { continue };
                    let n = spline.knots.len().max(1);
                    reached.insert((s, k));
                    if level == "segment" {
                        reached.insert((s, (k + 1) % n));
                    }
                }
                for &(s, k) in &reached {
                    if let Some(knot) = self.splines.get_mut(s).and_then(|sp| sp.knots.get_mut(k)) {
                        knot.point = transform(knot.point);
                        knot.in_handle = transform(knot.in_handle);
                        knot.out_handle = transform(knot.out_handle);
                    }
                }
                let touched: std::collections::BTreeSet<usize> = reached.iter().map(|&(s, _)| s).collect();
                for s in touched {
                    if let Some(spline) = self.splines.get_mut(s) {
                        spline.update_handles();
                    }
                }
            }
            "setType" => {
                let kind = knot_kind(request.get("kind").and_then(Value::as_str));
                for &(s, k) in &picks {
                    let Some(spline) = self.splines.get_mut(s) else { continue };
                    if let Some(knot) = spline.knots.get_mut(k) {
                        knot.kind = kind;
                    }
                    spline.update_handles();
                }
            }
            "setHandles" => {
                let (s, k) = *picks.first().ok_or("setHandles takes a knot")?;
                let knot = self.splines.get_mut(s).and_then(|sp| sp.knots.get_mut(k)).ok_or("no such knot")?;
                if let Some(h) = triple(request.get("in")) {
                    knot.in_handle = h;
                }
                if let Some(h) = triple(request.get("out")) {
                    knot.out_handle = h;
                }
                // A Corner or Smooth knot's handles are worked out from its neighbours at the next edit.
                knot.kind = if matches!(knot.kind, KnotKind::Corner | KnotKind::Smooth) { KnotKind::BezierCorner } else { knot.kind };
            }
            "delete" => match level {
                "vertex" => {
                    let mut sorted = picks.clone();
                    sorted.sort_unstable();
                    for &(s, k) in sorted.iter().rev() {
                        if let Some(spline) = self.splines.get_mut(s) {
                            spline.delete_knot(k);
                        }
                    }
                    self.splines.retain(|s| s.knots.len() >= 2);
                }
                "segment" => edit::delete_segments(self, &picks),
                _ => {
                    edit::detach(self, &splines);
                }
            },
            "reverse" => {
                for &s in &splines {
                    if let Some(spline) = self.splines.get_mut(s) {
                        spline.reverse();
                    }
                }
            }
            "close" => {
                for &s in &splines {
                    if let Some(spline) = self.splines.get_mut(s) {
                        spline.close();
                    }
                }
            }
            "open" => {
                for &s in &splines {
                    if let Some(spline) = self.splines.get_mut(s) {
                        spline.open();
                    }
                }
            }
            "makeFirst" => {
                let (s, k) = *picks.first().ok_or("makeFirst takes a knot")?;
                self.splines.get_mut(s).ok_or("no such spline")?.set_first(k);
            }
            "outline" => {
                let s = first_spline(self)?;
                edit::outline(self, s, num("amount", 1.0));
            }
            "weld" => edit::weld(self, &picks, num("threshold", 0.1)),
            "fuse" => edit::fuse(self, &picks),
            "collapse" => edit::collapse(self, &picks),
            "fillet" | "chamfer" => {
                let settings =
                    Corners { amount: num("amount", 1.0), depth: if op == "fillet" { 0.5 } else { 0.0 }, radius: flag("radius", false), min_angle: 0.0 };
                for s in 0..self.splines.len() {
                    let chosen: Vec<usize> = picks.iter().filter(|p| p.0 == s).map(|p| p.1).collect();
                    if !chosen.is_empty() {
                        edit::corners(&mut self.splines[s], settings, |k| chosen.contains(&k));
                    }
                }
            }
            "break" => {
                let (s, k) = *picks.first().ok_or("break takes a knot")?;
                edit::break_knot(self, s, k);
            }
            "extrude" => match level {
                "segment" => edit::extrude_segments(self, &picks, transform),
                _ => edit::extrude_knots(self, &picks, transform),
            },
            "cloneSegments" => edit::clone_segments(self, &picks, transform),
            "smartExtrude" => {
                let done = edit::smart_extrude_segments(self, &picks, offset);
                boolean_used = Some(done.boolean);
                note = done.note.map(str::to_string);
            }
            "boolean" => {
                let &[a, b, ..] = splines.as_slice() else { return Err("a Boolean takes two splines".into()) };
                let operation = match request.get("operation").and_then(Value::as_str) {
                    Some("subtract") => SplineBoolean::Subtract,
                    Some("intersect") => SplineBoolean::Intersect,
                    _ => SplineBoolean::Union,
                };
                edit::boolean(self, a, b, operation)?;
            }
            "attach" => {
                let other = Shape::from_json(request.get("shape").ok_or("attach takes a `shape`")?)?;
                self.splines.extend(other.splines);
            }
            "detach" => {
                let s: Vec<usize> = if splines.is_empty() { picks.iter().map(|p| p.0).collect() } else { splines.clone() };
                let gone = edit::detach(self, &s);
                return Ok(SplineEdited {
                    boolean: None,
                    note: None,
                    detached: Some(Shape { splines: gone, interpolation: self.interpolation, render: None }),
                });
            }
            other => return Err(format!("{other} is not an Editable Spline operation here")),
        }
        Ok(SplineEdited { boolean: boolean_used, note, detached: None })
    }
}

/// What [`Shape::edit`] made beside the changed shape.
pub struct SplineEdited {
    /// For a Smart Extrude: whether the sweep crossed the outline and a Boolean was used.
    pub boolean: Option<bool>,
    /// For a Smart Extrude: why it did less than it might have.
    pub note: Option<String>,
    /// What a Detach took away.
    pub detached: Option<Shape>,
}
