//! One modifier with its settings, as a value: what a modifier stack holds. The `.max` reader
//! reads each modifier on a node into one of these, `packages/three-modifiers` takes them as JSON
//! (with the `json` feature), and [`Modifier::apply`] runs any of them on a [`Mesh`].
//!
//! Each modifier lives in a file of its own under `modifier/`: its settings, its table of
//! parameters ([`params`]), its math, how it treats a sub-object selection passed up to it, and
//! its JSON. [`REGISTRY`] lists them all; the math they share (a gizmo's frame, subdivision, a
//! plane slice, polygons removed or turned round) is in [`crate::kernel`].

pub mod array;
pub mod bend;
pub mod bevel;
pub mod cap_holes;
pub mod chamfer;
pub mod conform;
pub mod extrude;
pub mod ffd;
mod imprint;
pub mod lathe;
pub mod loft;
pub mod mirror;
pub mod noise;
pub mod normalize_spline;
pub mod params;
pub mod path_deform;
pub mod push;
pub mod renderable_spline;
pub mod shell;
pub mod simple;
pub mod smart_bevel;
pub mod smooth;
pub mod spline_chamfer;
pub mod spline_mirror;
pub mod sweep;
pub mod symmetry;
pub mod taper;
pub mod twist;
pub mod unwrap;
pub mod uvw_map;
pub mod wave;
pub mod xform;

pub use bend::Bend;
pub use chamfer::Chamfer;
pub use ffd::Ffd;
pub use mirror::Mirror;
pub use noise::Noise;
pub use params::{ModifierSpec, SelectionUse};
pub use push::Push;
pub use shell::Shell;
pub use smooth::Smooth;
pub use symmetry::Symmetry;
pub use taper::{Taper, TaperEffect};
pub use twist::Twist;
pub use unwrap::Unwrap;
pub use uvw_map::{Mapping, UvwMap};
pub use wave::Wave;
pub use xform::Xform;

use crate::Mesh;
use crate::selection::SubSelection;

/// A box as its smallest and largest corner.
pub type Extent = ([f32; 3], [f32; 3]);

/// A modifier's mod context, as 3ds Max keeps one for each modifier on a stack: the frame it works
/// in and the box it spreads over, both fixed when the modifier is added, so a change below or a
/// new selection later moves nothing. A modifier holding one runs in its frame: its gizmo, centre
/// or matrix are measured there, and its box is this one. Bend, Twist, Taper, FFD, Mirror and
/// XForm take one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModContext {
    /// Object space into the context's frame (Max's `0x2510`): [`IDENTITY`](crate::kernel::IDENTITY)
    /// for a modifier added to the whole object, a move to the selection's middle for one added over
    /// a sub-object selection (selection-2027: −32.5 along Z for a 40 high box's upper half).
    pub frame: [[f32; 3]; 4],
    /// The box in the context's frame (Max's `0x2511`); the mesh's own, measured in the frame, when
    /// `None` (an empty box in the file).
    pub bounds: Option<Extent>,
}

impl ModContext {
    /// The context Max gives a modifier added on top of `mesh` with `selection` passed up to it:
    /// centred on the box the selection reaches (any weight above zero), or the whole mesh's box
    /// in object space when nothing is selected.
    pub fn added_over(mesh: &Mesh, selection: Option<&SubSelection>) -> ModContext {
        let fit = selection.filter(|s| s.weights.len() == mesh.positions.len()).and_then(|s| s.bounds(&mesh.positions));
        match fit {
            Some((min, max)) => {
                let middle = [0, 1, 2].map(|k| (min[k] + max[k]) / 2.0);
                let frame = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], middle.map(|c| -c)];
                ModContext { frame, bounds: Some(([0, 1, 2].map(|k| min[k] - middle[k]), [0, 1, 2].map(|k| max[k] - middle[k]))) }
            }
            None => ModContext { frame: crate::kernel::IDENTITY, bounds: (!mesh.positions.is_empty()).then(|| crate::kernel::bounds(&mesh.positions)) },
        }
    }
}

/// What a modifier says about its result, when it differs from Max's in some detail or did something worth knowing:
/// most are fixed text; the Chamfer's Limit Effect says where it held the amount back.
pub type Note = Option<std::borrow::Cow<'static, str>>;

/// A modifier and its settings. Angles are radians here and degrees in JSON, as 3ds Max shows them.
#[derive(Debug, Clone, PartialEq)]
pub enum Modifier {
    Bend(Bend),
    Twist(Twist),
    Unwrap(Unwrap),
    Wave(Wave),
    Taper(Taper),
    Smooth(Smooth),
    Symmetry(Symmetry),
    Shell(Shell),
    UvwMap(UvwMap),
    Mirror(Mirror),
    Push(Push),
    Ffd(Ffd),
    Xform(Xform),
    CapHoles,
    Chamfer(Chamfer),
    SmartBevel(smart_bevel::SmartBevel),
    Noise(Noise),
    Spherify {
        percent: f32,
        /// The box it was fitted to; the mesh's own when `None`.
        extent: Option<Extent>,
    },
    Stretch {
        stretch: f32,
        amplify: f32,
        axis: usize,
        /// Limit Effect: (from, to) along the axis from the pivot.
        limit: Option<(f32, f32)>,
        /// The box it was fitted to; the mesh's own when `None`.
        extent: Option<Extent>,
    },
    Relax {
        value: f32,
        iterations: usize,
        boundary: bool,
    },
    /// From 0, as ids are kept; Max shows it plus one.
    Material {
        id: u16,
    },
    Normal {
        flip: bool,
    },
    AutoSmooth {
        auto: bool,
        threshold: f32,
        groups: u32,
    },
    DeleteMesh,
    VertexWeld {
        threshold: f32,
    },
    Array(Box<array::Array>),
    PathDeform(Box<path_deform::PathDeform>),
}

/// Every modifier `packages/three-modifiers` names, in the order its parameter table lists them.
/// Those after Cap Holes are run by the stack itself rather than by [`Modifier`]: Edit Poly and Poly
/// Select in [`crate::stack`], the Boolean with operands a stack holds, and the ones taking a shape
/// through [`crate::stack::apply_shape_step`].
pub const REGISTRY: &[ModifierSpec] = &[
    Bend::SPEC,
    Twist::SPEC,
    unwrap::SPEC,
    Wave::SPEC,
    Wave::RIPPLE_SPEC,
    Taper::SPEC,
    Smooth::TURBOSMOOTH,
    Smooth::MESHSMOOTH,
    Symmetry::SPEC,
    Shell::SPEC,
    UvwMap::SPEC,
    Mirror::SPEC,
    Push::SPEC,
    Ffd::SPEC,
    Xform::SPEC,
    cap_holes::SPEC,
    chamfer::SPEC,
    smart_bevel::SPEC,
    noise::SPEC,
    simple::SPHERIFY,
    simple::STRETCH,
    simple::RELAX,
    simple::MATERIAL,
    simple::NORMAL,
    simple::AUTO_SMOOTH,
    simple::DELETE_MESH,
    simple::VERTEX_WELD,
    array::SPEC,
    path_deform::SPEC,
    conform::SPEC,
    ModifierSpec {
        name: "editpoly",
        label: "Edit Poly",
        parameters: &[],
        selection: SelectionUse::Source,
        topology: true,
        note: Some("Its operations are made in the viewport (`editPoly`), not set by spinners."),
    },
    ModifierSpec {
        name: "polyselect",
        label: "Poly Select",
        parameters: &[],
        selection: SelectionUse::Source,
        topology: false,
        note: Some("Its selection is picked in the viewport, not set by spinners."),
    },
    ModifierSpec {
        name: "boolean",
        label: "Boolean",
        parameters: &[],
        selection: SelectionUse::Whole,
        topology: true,
        note: Some("Its operands are other objects, given with ModifierStack.setOperand."),
    },
    extrude::SPEC,
    lathe::SPEC,
    bevel::SPEC,
    sweep::SPEC,
    loft::SPEC,
    renderable_spline::SPEC,
    spline_chamfer::SPEC,
    normalize_spline::SPEC,
    spline_mirror::SPEC,
    ModifierSpec {
        name: "editspline",
        label: "Edit Spline",
        parameters: &[],
        selection: SelectionUse::Source,
        topology: true,
        note: Some("Its operations are made in the viewport (`editSpline`), not set by spinners."),
    },
];

impl Modifier {
    /// Its entry in [`REGISTRY`].
    pub fn spec(&self) -> &'static ModifierSpec {
        match self {
            Modifier::Bend(_) => &Bend::SPEC,
            Modifier::Twist(_) => &Twist::SPEC,
            Modifier::Wave(m) => {
                if m.ripple {
                    &Wave::RIPPLE_SPEC
                } else {
                    &Wave::SPEC
                }
            }
            Modifier::Taper(_) => &Taper::SPEC,
            Modifier::Smooth(s) => {
                if s.meshsmooth {
                    &Smooth::MESHSMOOTH
                } else {
                    &Smooth::TURBOSMOOTH
                }
            }
            Modifier::Symmetry(_) => &Symmetry::SPEC,
            Modifier::Shell(_) => &Shell::SPEC,
            Modifier::UvwMap(_) => &UvwMap::SPEC,
            Modifier::Mirror(_) => &Mirror::SPEC,
            Modifier::Push(_) => &Push::SPEC,
            Modifier::Ffd(_) => &Ffd::SPEC,
            Modifier::Xform(_) => &Xform::SPEC,
            Modifier::CapHoles => &cap_holes::SPEC,
            Modifier::Chamfer(_) => &chamfer::SPEC,
            Modifier::SmartBevel(_) => &smart_bevel::SPEC,
            Modifier::Unwrap(_) => &unwrap::SPEC,
            Modifier::Noise(_) => &noise::SPEC,
            Modifier::Spherify { .. } => &simple::SPHERIFY,
            Modifier::Stretch { .. } => &simple::STRETCH,
            Modifier::Relax { .. } => &simple::RELAX,
            Modifier::Material { .. } => &simple::MATERIAL,
            Modifier::Normal { .. } => &simple::NORMAL,
            Modifier::AutoSmooth { .. } => &simple::AUTO_SMOOTH,
            Modifier::DeleteMesh => &simple::DELETE_MESH,
            Modifier::VertexWeld { .. } => &simple::VERTEX_WELD,
            Modifier::Array(_) => &array::SPEC,
            Modifier::PathDeform(_) => &path_deform::SPEC,
        }
    }

    /// How it treats a selection passed up to it.
    pub fn selection_use(&self) -> SelectionUse {
        self.spec().selection
    }

    /// Its mod context, when it holds one.
    pub fn context(&self) -> Option<ModContext> {
        match self {
            Modifier::Bend(m) => m.context,
            Modifier::Twist(m) => m.context,
            Modifier::Wave(m) => m.context,
            Modifier::Taper(m) => m.context,
            Modifier::Ffd(m) => m.context,
            Modifier::Mirror(m) => m.context,
            Modifier::Xform(m) => m.context,
            _ => None,
        }
    }

    /// The same modifier as it runs inside its context's frame: no context, the context's box as
    /// its own.
    fn in_frame(&self, context: ModContext) -> Modifier {
        match self {
            Modifier::Bend(m) => Modifier::Bend(Bend { context: None, extent: context.bounds, ..*m }),
            Modifier::Twist(m) => Modifier::Twist(Twist { context: None, extent: context.bounds, ..*m }),
            Modifier::Wave(m) => Modifier::Wave(Wave { context: None, extent: context.bounds, ..*m }),
            Modifier::Taper(m) => Modifier::Taper(Taper { context: None, extent: context.bounds, ..*m }),
            Modifier::Ffd(m) => Modifier::Ffd(Ffd { context: None, extent: context.bounds, ..m.clone() }),
            Modifier::Mirror(m) => Modifier::Mirror(Mirror { context: None, ..*m }),
            Modifier::Xform(m) => Modifier::Xform(Xform { context: None, ..*m }),
            other => other.clone(),
        }
    }

    /// Runs the modifier on `mesh`. Returns a note when the result is known to differ from 3ds
    /// Max's in some detail. One with a mod context runs in its frame: the points go into it, are
    /// changed there and come back.
    pub fn apply(&self, mesh: &mut Mesh) -> Note {
        // Normals a modifier below gave (Smart Bevel's) describe that level only.
        if !matches!(self, Modifier::SmartBevel(_)) {
            mesh.normals.clear();
        }
        if let Some(context) = self.context()
            && let Some(back) = crate::kernel::invert(context.frame)
        {
            for p in &mut mesh.positions {
                *p = crate::kernel::apply(context.frame, *p);
            }
            let note = self.in_frame(context).apply(mesh);
            for p in &mut mesh.positions {
                *p = crate::kernel::apply(back, *p);
            }
            return note;
        }
        let note: Option<&'static str> = match self {
            Modifier::Bend(m) => m.apply(mesh),
            Modifier::Twist(m) => m.apply(mesh),
            Modifier::Wave(m) => m.apply(mesh),
            Modifier::Taper(m) => m.apply(mesh),
            Modifier::Smooth(m) => m.apply(mesh),
            Modifier::Symmetry(m) => m.apply(mesh),
            Modifier::Shell(m) => m.apply(mesh),
            Modifier::UvwMap(m) => m.apply(mesh),
            Modifier::Mirror(m) => m.apply(mesh),
            Modifier::Push(m) => m.apply(mesh),
            Modifier::Ffd(m) => m.apply(mesh),
            Modifier::Xform(m) => m.apply(mesh),
            Modifier::CapHoles => cap_holes::apply(mesh),
            Modifier::Chamfer(m) => return m.run_noted(mesh, None),
            Modifier::SmartBevel(m) => m.run(mesh, None),
            Modifier::Unwrap(m) => m.apply(mesh),
            Modifier::Noise(m) => m.apply(mesh),
            Modifier::Spherify { percent, extent } => {
                simple::spherify(mesh, *percent, *extent);
                None
            }
            Modifier::Stretch { stretch, amplify, axis, limit, extent } => {
                simple::stretch(mesh, *stretch, *amplify, *axis, *limit, *extent);
                None
            }
            Modifier::Relax { value, iterations, boundary } => {
                simple::relax(mesh, *value, *iterations, *boundary);
                Some("approximate: Max's own Relax keeps volume by a rule not worked out")
            }
            Modifier::Material { id } => {
                simple::set_material(mesh, *id, None);
                None
            }
            Modifier::Normal { flip } => {
                if *flip {
                    simple::flip_normals(mesh, None);
                }
                None
            }
            Modifier::AutoSmooth { auto, threshold, groups } => {
                simple::smooth(mesh, *auto, *threshold, *groups);
                None
            }
            Modifier::DeleteMesh => {
                simple::delete_mesh(mesh, None);
                None
            }
            Modifier::VertexWeld { threshold } => {
                mesh.weld_within(*threshold);
                None
            }
            Modifier::Array(m) => m.apply(mesh),
            Modifier::PathDeform(m) => m.apply(mesh),
        };
        note.map(Into::into)
    }

    /// The modifier fitted to `fit`, the box a selection reaches, as Max fits a deformer added over
    /// a selection: one with a box or a mod context of its own keeps it.
    fn fitted(&self, fit: Option<Extent>) -> Modifier {
        match self {
            Modifier::Bend(m) => Modifier::Bend(m.fitted(fit)),
            Modifier::Twist(m) => Modifier::Twist(m.fitted(fit)),
            Modifier::Wave(m) => Modifier::Wave(m.fitted(fit)),
            Modifier::Taper(m) => Modifier::Taper(m.fitted(fit)),
            Modifier::Spherify { percent, extent: None } => Modifier::Spherify { percent: *percent, extent: fit },
            Modifier::Stretch { stretch, amplify, axis, limit, extent: None } => {
                Modifier::Stretch { stretch: *stretch, amplify: *amplify, axis: *axis, limit: *limit, extent: fit }
            }
            Modifier::Ffd(m) => Modifier::Ffd(m.fitted(fit)),
            other => other.clone(),
        }
    }

    /// Runs the modifier on `mesh` with a sub-object `selection` passed up from below (see
    /// [`crate::selection`]), as its [`SelectionUse`] says: a deformer moves each vertex by its
    /// weight (fitted first to the box the selection reaches, when it fits); UVW Map maps only
    /// the selected polygons; the rest run on the whole mesh (those that change the polygons drop
    /// the selection; the caller sees that by comparing them).
    pub fn apply_selected(&self, mesh: &mut Mesh, selection: Option<&SubSelection>, edges: &[[u32; 2]]) -> Note {
        if !matches!(self, Modifier::SmartBevel(_)) {
            mesh.normals.clear();
        }
        let Some(selection) = selection.filter(|s| s.weights.len() == mesh.positions.len() && s.faces.len() == mesh.polygons.len()) else {
            return self.apply(mesh);
        };
        let deform = |modifier: &Modifier, mesh: &mut Mesh| {
            let before = mesh.positions.clone();
            let note = modifier.apply(mesh);
            for ((p, b), &w) in mesh.positions.iter_mut().zip(&before).zip(&selection.weights) {
                *p = [0, 1, 2].map(|c| b[c] + (p[c] - b[c]) * w);
            }
            note
        };
        let note: Option<&'static str> = match (self.selection_use(), self) {
            (SelectionUse::Fit, _) => return deform(&self.fitted(selection.bounds(&mesh.positions)), mesh),
            (SelectionUse::Deform, _) => return deform(self, mesh),
            (SelectionUse::Polygons, Modifier::UvwMap(m)) => m.apply_to_polygons(mesh, &selection.faces),
            (_, Modifier::Material { id }) => {
                simple::set_material(mesh, *id, Some(&selection.faces));
                None
            }
            (_, Modifier::Normal { flip }) => {
                if *flip {
                    simple::flip_normals(mesh, Some(&selection.faces));
                }
                None
            }
            (_, Modifier::DeleteMesh) => {
                simple::delete_mesh(mesh, Some(&selection.faces));
                None
            }
            // Shell on chosen polygons: those polygons shelled as their own piece (`shell::shell_selected`).
            (_, Modifier::Shell(m)) if matches!(selection.level, crate::selection::SubLevel::Polygon | crate::selection::SubLevel::Element) => {
                shell::shell_selected(mesh, &selection.faces, m.inner, m.outer, m.segments.max(1));
                Some("UVs on the shelled piece's rim are its border's: Max's own rim mapping is not built yet")
            }
            (_, Modifier::Chamfer(m)) => {
                let chosen = chosen_edges(mesh, selection, edges);
                return m.run_noted(mesh, chosen.as_ref());
            }
            (_, Modifier::SmartBevel(m)) => {
                let chosen = chosen_edges(mesh, selection, edges);
                m.run(mesh, chosen.as_ref())
            }
            _ => return self.apply(mesh),
        };
        note.map(Into::into)
    }
}

/// The edges a selection reaches, as vertex pairs, for a modifier working on edges: those picked at edge
/// and border level, those with both ends picked at vertex level, those of the picked polygons at polygon
/// and element level. `edges` is the numbering edge selections count.
fn chosen_edges(mesh: &Mesh, selection: &SubSelection, edges: &[[u32; 2]]) -> Option<std::collections::HashSet<(u32, u32)>> {
    use crate::selection::SubLevel;
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut out = std::collections::HashSet::new();
    match selection.level {
        SubLevel::Edge | SubLevel::Border => {
            out.extend(selection.indices.iter().filter_map(|&e| edges.get(e as usize)).map(|e| key(e[0], e[1])));
        }
        SubLevel::Vertex => {
            let on: std::collections::HashSet<u32> = selection.indices.iter().copied().collect();
            for p in &mesh.polygons {
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    if on.contains(&a) && on.contains(&b) {
                        out.insert(key(a, b));
                    }
                }
            }
        }
        SubLevel::Polygon | SubLevel::Element => {
            for &f in &selection.indices {
                if let Some(p) = mesh.polygons.get(f as usize) {
                    for k in 0..p.len() {
                        out.insert(key(p[k], p[(k + 1) % p.len()]));
                    }
                }
            }
        }
    }
    Some(out)
}

#[cfg(feature = "json")]
mod json {
    use serde_json::Value;

    use super::params::Settings;
    use super::{
        Bend, Chamfer, Extent, Ffd, Mirror, ModContext, Modifier, Noise, Push, REGISTRY, Shell, Smooth, Symmetry, Taper, Twist, Unwrap, UvwMap, Wave, Xform,
    };

    pub(crate) fn extent_json(e: &Option<Extent>) -> Value {
        e.map_or(Value::Null, |(min, max)| serde_json::json!([min, max]))
    }

    /// `{ "frame": [x, y, z, move], "box": [min, max] | null }`, or null.
    pub(crate) fn context_json(c: &Option<ModContext>) -> Value {
        c.map_or(Value::Null, |c| serde_json::json!({ "frame": c.frame, "box": extent_json(&c.bounds) }))
    }

    impl Modifier {
        /// The modifier as `packages/three-modifiers` takes it: `{ "type": "bend", "angle": 90, … }`,
        /// every setting written out, angles in degrees.
        pub fn to_json(&self) -> Value {
            match self {
                Modifier::Bend(m) => m.to_json(),
                Modifier::Twist(m) => m.to_json(),
                Modifier::Wave(m) => m.to_json(),
                Modifier::Taper(m) => m.to_json(),
                Modifier::Smooth(m) => m.to_json(),
                Modifier::Symmetry(m) => m.to_json(),
                Modifier::Shell(m) => m.to_json(),
                Modifier::UvwMap(m) => m.to_json(),
                Modifier::Mirror(m) => m.to_json(),
                Modifier::Push(m) => m.to_json(),
                Modifier::Ffd(m) => m.to_json(),
                Modifier::Xform(m) => m.to_json(),
                Modifier::CapHoles => serde_json::json!({ "type": "capholes" }),
                Modifier::Chamfer(m) => m.to_json(),
                Modifier::SmartBevel(m) => m.to_json(),
                Modifier::Unwrap(m) => m.to_json(),
                Modifier::Noise(m) => m.to_json(),
                Modifier::Spherify { percent, extent } => serde_json::json!({ "type": "spherify", "percent": percent, "extent": extent_json(extent) }),
                Modifier::Stretch { stretch, amplify, axis, limit, extent } => {
                    serde_json::json!({ "type": "stretch", "stretch": stretch, "amplify": amplify, "axis": (["x", "y", "z"][*axis]), "limitEffect": limit.is_some(), "from": limit.map_or(0.0, |l| l.0), "to": limit.map_or(0.0, |l| l.1), "extent": extent_json(extent) })
                }
                Modifier::Relax { value, iterations, boundary } => {
                    serde_json::json!({ "type": "relax", "value": value, "iterations": iterations, "boundary": boundary })
                }
                Modifier::Material { id } => serde_json::json!({ "type": "material", "id": u32::from(*id) + 1 }),
                Modifier::Normal { flip } => serde_json::json!({ "type": "normal", "flip": flip }),
                Modifier::AutoSmooth { auto, threshold, groups } => {
                    serde_json::json!({ "type": "smooth", "auto": auto, "threshold": threshold.to_degrees(), "groups": groups })
                }
                Modifier::DeleteMesh => serde_json::json!({ "type": "deletemesh" }),
                Modifier::VertexWeld { threshold } => serde_json::json!({ "type": "vertexweld", "threshold": threshold }),
                Modifier::Array(m) => m.to_json(),
                Modifier::PathDeform(m) => m.to_json(),
            }
        }

        /// Reads a modifier written as [`to_json`](Self::to_json) writes it. Every setting but
        /// `type` may be left out and takes its default from the modifier's table, which is 3ds
        /// Max's; a number is held to the table's range.
        pub fn from_json(value: &Value) -> Result<Modifier, String> {
            let name = value.get("type").and_then(Value::as_str).ok_or("no type")?;
            let spec = REGISTRY.iter().find(|s| s.name == name).ok_or_else(|| format!("unknown modifier {name:?}"))?;
            let s = Settings { value, spec };
            Ok(match name {
                "bend" => Modifier::Bend(Bend::from_json(&s)),
                "twist" => Modifier::Twist(Twist::from_json(&s)),
                "wave" => Modifier::Wave(Wave::from_json(&s, false)),
                "ripple" => Modifier::Wave(Wave::from_json(&s, true)),
                "taper" => Modifier::Taper(Taper::from_json(&s)),
                "turbosmooth" => Modifier::Smooth(Smooth::from_json(&s, false)),
                "meshsmooth" => Modifier::Smooth(Smooth::from_json(&s, true)),
                "symmetry" => Modifier::Symmetry(Symmetry::from_json(&s)),
                "shell" => Modifier::Shell(Shell::from_json(&s)),
                "uvwmap" => Modifier::UvwMap(UvwMap::from_json(&s)),
                "mirror" => Modifier::Mirror(Mirror::from_json(&s)),
                "push" => Modifier::Push(Push::from_json(&s)),
                "ffd" => Modifier::Ffd(Ffd::from_json(&s)?),
                "xform" => Modifier::Xform(Xform::from_json(&s)?),
                "capholes" => Modifier::CapHoles,
                "chamfer" => Modifier::Chamfer(Chamfer::from_json(&s)),
                "smartbevel" => Modifier::SmartBevel(super::smart_bevel::SmartBevel::from_json(&s)),
                "unwrap" => Modifier::Unwrap(Unwrap::from_json(&s)),
                "noise" => Modifier::Noise(Noise::from_json(&s)),
                "spherify" => Modifier::Spherify { percent: s.number("percent"), extent: s.extent() },
                "stretch" => Modifier::Stretch {
                    stretch: s.number("stretch"),
                    amplify: s.number("amplify"),
                    axis: s.choice("axis"),
                    limit: s.flag("limitEffect").then(|| (s.number("from"), s.number("to"))),
                    extent: s.extent(),
                },
                "relax" => Modifier::Relax { value: s.number("value"), iterations: s.count("iterations"), boundary: s.flag("boundary") },
                "material" => Modifier::Material { id: (s.number("id") as u32).saturating_sub(1) as u16 },
                "normal" => Modifier::Normal { flip: s.flag("flip") },
                "smooth" => Modifier::AutoSmooth {
                    auto: s.flag("auto"),
                    threshold: s.angle("threshold"),
                    groups: s.value.get("groups").and_then(serde_json::Value::as_u64).unwrap_or(0) as u32,
                },
                "deletemesh" => Modifier::DeleteMesh,
                "vertexweld" => Modifier::VertexWeld { threshold: s.number("threshold") },
                "array" => Modifier::Array(Box::new(super::array::Array::from_json(&s)?)),
                "pathdeform" => Modifier::PathDeform(Box::new(super::path_deform::PathDeform::from_json(&s)?)),
                other => return Err(format!("{other} is run by the stack, not as a modifier on its own")),
            })
        }
    }
}

#[cfg(feature = "json")]
pub(crate) use json::{context_json, extent_json};
