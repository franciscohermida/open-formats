//! Each modifier's settings as data: name, label, kind, unit, range, default. One table per
//! modifier serves twice: `from_json` takes a setting left out from its default and holds it to
//! its range, and `packages/three-modifiers/src/modifier-parameters.ts` is written from it
//! ([`typescript`]), so an app builds its panel from the same numbers the engine runs on.

/// What kind of value a setting holds, as `ParameterSpec.kind` names it in TypeScript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Number,
    Integer,
    Boolean,
    Choice,
    /// x y z.
    Vector3,
    /// A box as [min, max] corners.
    Extent,
    /// Four rows (x, y and z axes, then the move; a point as a row vector, as Max writes them).
    Matrix,
    /// An FFD's control points.
    Points,
    /// A mod context: `{ frame, box }` ([`ModContext`](super::ModContext)).
    Context,
    /// A shape, as `Shape::to_json` writes one.
    Shape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Degrees,
    /// Scene units.
    Length,
}

/// The value a setting takes when it is left out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Default {
    Number(f64),
    Boolean(bool),
    Choice(&'static str),
    Vector3([f64; 3]),
    /// The identity matrix: the gizmo where the modifier was applied.
    Identity,
    /// Worked out from the geometry (a box fitted to it, a lattice at rest).
    Computed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parameter {
    /// The key in the modifier's JSON.
    pub name: &'static str,
    /// What 3ds Max's panel calls it.
    pub label: &'static str,
    pub kind: Kind,
    pub unit: Option<Unit>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub default: Default,
    pub choices: &'static [&'static str],
    /// What the setting does, in a line, when the label does not say it.
    pub hint: Option<&'static str>,
}

const fn base(name: &'static str, label: &'static str, kind: Kind, default: Default) -> Parameter {
    Parameter { name, label, kind, unit: None, min: None, max: None, default, choices: &[], hint: None }
}

pub const fn number(name: &'static str, label: &'static str, default: f64) -> Parameter {
    base(name, label, Kind::Number, Default::Number(default))
}

pub const fn integer(name: &'static str, label: &'static str, default: f64, min: f64, max: f64) -> Parameter {
    base(name, label, Kind::Integer, Default::Number(default)).range(min, max)
}

pub const fn boolean(name: &'static str, label: &'static str, default: bool) -> Parameter {
    base(name, label, Kind::Boolean, Default::Boolean(default))
}

pub const fn choice(name: &'static str, label: &'static str, choices: &'static [&'static str], default: &'static str) -> Parameter {
    Parameter { choices, ..base(name, label, Kind::Choice, Default::Choice(default)) }
}

pub const fn vector3(name: &'static str, label: &'static str, default: Default) -> Parameter {
    base(name, label, Kind::Vector3, default)
}

pub const fn matrix(name: &'static str, label: &'static str, default: Default) -> Parameter {
    base(name, label, Kind::Matrix, default)
}

pub const fn extent() -> Parameter {
    base("extent", "Extent", Kind::Extent, Default::Computed)
        .length()
        .hint("The box the modifier spreads over, as Max stored it when it was applied; the geometry's own box when left out")
}

/// The mod context the modifier was added in ([`ModContext`](super::ModContext)).
pub const CONTEXT: Parameter = base("context", "Mod Context", Kind::Context, Default::Computed).length().hint(
    "The frame and box fixed when the modifier was added (Max's mod context): centred on the selection it was added over, or the object's box. Left out: the whole mesh about the pivot, fitted again to a selection on every run",
);

pub const fn points(name: &'static str, label: &'static str) -> Parameter {
    base(name, label, Kind::Points, Default::Computed)
}

pub const fn shape(name: &'static str, label: &'static str) -> Parameter {
    base(name, label, Kind::Shape, Default::Computed)
}

pub const AXES: &[&str] = &["x", "y", "z"];

/// A SimpleMod deformer's centre sub-object.
pub const CENTER: Parameter = vector3("center", "Center", Default::Vector3([0.0; 3]))
    .length()
    .hint("The centre sub-object, in the gizmo's frame (relative to the pivot while the gizmo is unmoved)");

/// A SimpleMod deformer's gizmo.
pub const GIZMO: Parameter =
    matrix("gizmo", "Gizmo", Default::Identity).hint("Where the gizmo sits in object space; the deformation happens in its frame, the centre measured there");

impl Parameter {
    pub const fn length(self) -> Self {
        Parameter { unit: Some(Unit::Length), ..self }
    }

    pub const fn degrees(self) -> Self {
        Parameter { unit: Some(Unit::Degrees), ..self }
    }

    pub const fn range(self, min: f64, max: f64) -> Self {
        Parameter { min: Some(min), max: Some(max), ..self }
    }

    pub const fn at_least(self, min: f64) -> Self {
        Parameter { min: Some(min), ..self }
    }

    pub const fn hint(self, hint: &'static str) -> Self {
        Parameter { hint: Some(hint), ..self }
    }
}

/// How a modifier treats the sub-object selection passed up to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionUse {
    /// A deformer with a box of its own: with none stored, fitted to the box the selection
    /// reaches and its gizmo centred there, as Max fits one added over a selection; then each
    /// vertex moved by its weight.
    Fit,
    /// Each vertex moved by its weight.
    Deform,
    /// Only the selected polygons changed (UVW Map maps them, fitted to them).
    Polygons,
    /// The whole mesh, as with no selection. One that changes the polygons drops the selection.
    Whole,
    /// It is the selection: an Edit Poly or a Poly Select passes up its own.
    Source,
}

impl SelectionUse {
    pub fn describe(self) -> &'static str {
        match self {
            SelectionUse::Fit => "fits its box to the selection, moves by weight",
            SelectionUse::Deform => "moves by weight",
            SelectionUse::Polygons => "changes the selected polygons only",
            SelectionUse::Whole => "acts on the whole mesh",
            SelectionUse::Source => "passes up its own selection",
        }
    }
}

/// One entry of the registry: a modifier as `packages/three-modifiers` names it.
#[derive(Debug, Clone, Copy)]
pub struct ModifierSpec {
    /// The `type` in its JSON.
    pub name: &'static str,
    /// 3ds Max's name for it.
    pub label: &'static str,
    pub parameters: &'static [Parameter],
    pub selection: SelectionUse,
    /// Whether it changes the polygons (and so drops a selection passed up to it).
    pub topology: bool,
    /// Why it has no settings, when it has none.
    pub note: Option<&'static str>,
}

impl ModifierSpec {
    /// Its setting `name`. A name no table holds is a mistake in the engine, so it panics.
    pub fn parameter(&self, name: &str) -> &Parameter {
        self.parameters.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{} has no setting {name}", self.name))
    }
}

#[cfg(feature = "json")]
pub use json::{Settings, typescript};

#[cfg(feature = "json")]
mod json {
    use serde_json::Value;

    use super::{Default, Kind, ModifierSpec, Parameter, Unit};

    /// A modifier's JSON read against its table: a setting left out takes its default, a number
    /// is held to its range.
    pub struct Settings<'a> {
        pub value: &'a Value,
        pub spec: &'a ModifierSpec,
    }

    impl Settings<'_> {
        fn clamp(&self, p: &Parameter, v: f64) -> f64 {
            let v = p.min.map_or(v, |min| v.max(min));
            p.max.map_or(v, |max| v.min(max))
        }

        pub fn number(&self, name: &str) -> f32 {
            let p = self.spec.parameter(name);
            let fallback = match p.default {
                Default::Number(v) => v,
                _ => 0.0,
            };
            let v = self.value.get(name).and_then(Value::as_f64).unwrap_or(fallback);
            self.clamp(p, if p.kind == Kind::Integer { v.trunc() } else { v }) as f32
        }

        /// A number in degrees, as radians.
        pub fn angle(&self, name: &str) -> f32 {
            self.number(name).to_radians()
        }

        pub fn count(&self, name: &str) -> usize {
            self.number(name).max(0.0) as usize
        }

        pub fn flag(&self, name: &str) -> bool {
            let p = self.spec.parameter(name);
            self.value.get(name).and_then(Value::as_bool).unwrap_or(matches!(p.default, Default::Boolean(true)))
        }

        /// The chosen entry of a choice, as its position in the list (the default when the value
        /// is missing or not one of them).
        pub fn choice(&self, name: &str) -> usize {
            let p = self.spec.parameter(name);
            let wanted = self.value.get(name).and_then(Value::as_str);
            let default = match p.default {
                Default::Choice(c) => c,
                _ => "",
            };
            let find = |c: &str| p.choices.iter().position(|&x| x == c);
            wanted.and_then(find).or_else(|| find(default)).unwrap_or(0)
        }

        pub fn vector3(&self, name: &str) -> Option<[f32; 3]> {
            triple(self.value.get(name)?)
        }

        /// A vector, its default when left out.
        pub fn vector3_or_default(&self, name: &str) -> [f32; 3] {
            self.vector3(name).unwrap_or_else(|| match self.spec.parameter(name).default {
                Default::Vector3(v) => v.map(|c| c as f32),
                _ => [0.0; 3],
            })
        }

        pub fn extent(&self) -> Option<([f32; 3], [f32; 3])> {
            let e = self.value.get("extent")?.as_array()?;
            Some((triple(e.first()?)?, triple(e.get(1)?)?))
        }

        /// The `context` setting, when it is given.
        pub fn context(&self) -> Option<super::super::ModContext> {
            let c = self.value.get("context").filter(|c| !c.is_null())?;
            let frame = Settings { value: c, spec: self.spec }.rows("frame")?;
            let bounds = c.get("box").and_then(Value::as_array).and_then(|e| Some((triple(e.first()?)?, triple(e.get(1)?)?)));
            Some(super::super::ModContext { frame, bounds })
        }

        pub fn rows(&self, name: &str) -> Option<[[f32; 3]; 4]> {
            let r = self.value.get(name)?.as_array()?;
            if r.len() != 4 {
                return None;
            }
            Some([triple(&r[0])?, triple(&r[1])?, triple(&r[2])?, triple(&r[3])?])
        }

        pub fn points(&self, name: &str) -> Vec<[f32; 3]> {
            self.value.get(name).and_then(Value::as_array).map(|list| list.iter().filter_map(triple).collect()).unwrap_or_default()
        }
    }

    pub(crate) fn triple(v: &Value) -> Option<[f32; 3]> {
        let a = v.as_array()?;
        Some([0, 1, 2].map(|k| a.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32))
    }

    fn num(v: f64) -> String {
        if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
    }

    fn quoted(s: &str) -> String {
        serde_json::to_string(s).unwrap()
    }

    fn parameter(p: &Parameter) -> String {
        let kind = match p.kind {
            Kind::Number => "number",
            Kind::Integer => "integer",
            Kind::Boolean => "boolean",
            Kind::Choice => "choice",
            Kind::Vector3 => "vector3",
            Kind::Extent => "extent",
            Kind::Matrix => "matrix",
            Kind::Points => "points",
            Kind::Context => "context",
            Kind::Shape => "shape",
        };
        let mut s = format!("{{ name: {}, label: {}, kind: \"{kind}\"", quoted(p.name), quoted(p.label));
        if let Some(unit) = p.unit {
            s += match unit {
                Unit::Degrees => ", unit: \"degrees\"",
                Unit::Length => ", unit: \"length\"",
            };
        }
        if let Some(min) = p.min {
            s += &format!(", min: {}", num(min));
        }
        if let Some(max) = p.max {
            s += &format!(", max: {}", num(max));
        }
        if !p.choices.is_empty() {
            s += &format!(", choices: [{}]", p.choices.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(", "));
        }
        s += ", default: ";
        s += &match p.default {
            Default::Number(v) => num(v),
            Default::Boolean(b) => b.to_string(),
            Default::Choice(c) => quoted(c),
            Default::Vector3(v) => format!("[{}]", v.map(num).join(", ")),
            Default::Identity => "IDENTITY".into(),
            Default::Computed => "null".into(),
        };
        if let Some(hint) = p.hint {
            s += &format!(", hint: {}", quoted(hint));
        }
        s + " }"
    }

    /// `packages/three-modifiers/src/modifier-parameters.ts`, written from `specs`.
    pub fn typescript(specs: &[ModifierSpec]) -> String {
        let mut s = String::from(
            "// Generated, by a program kept with the private tests, from each
// modifier's table in crates/geometry/src/modifier: the defaults are the ones the engine takes for
// a setting left out, which are 3ds Max's own; ranges are Max's spinner limits (tighter where a
// hint says the engine's are), and the engine holds a value to them. Do not edit by hand: change the table and run the example again.
import type { ModifierSpec } from \"./parameters.ts\";
import type { Modifier } from \"./types.ts\";

const IDENTITY = [
  [1, 0, 0],
  [0, 1, 0],
  [0, 0, 1],
  [0, 0, 0],
];

export const modifierParameters: { readonly [T in Modifier[\"type\"]]: ModifierSpec } = {
",
        );
        for spec in specs {
            if let Some(note) = spec.note {
                s += &format!("  // {note}\n");
            }
            if spec.parameters.is_empty() {
                s += &format!("  {}: {{ label: {}, parameters: [] }},\n", spec.name, quoted(spec.label));
                continue;
            }
            s += &format!("  {}: {{\n    label: {},\n    parameters: [\n", spec.name, quoted(spec.label));
            for p in spec.parameters {
                s += &format!("      {},\n", parameter(p));
            }
            s += "    ],\n  },\n";
        }
        s + "};\n"
    }
}
