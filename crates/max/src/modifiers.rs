//! Modifiers evaluated the way 3ds Max does, checked against the world-space vertices Max reports
//! for the same scenes.

use crate::primitives::Param;
use open_formats_geometry::kernel::{IDENTITY, invert};
use open_formats_geometry::modifier::{
    Bend, Chamfer, Ffd, Mapping, Mirror, Noise, Push, Shell, Smooth, Symmetry, Taper, TaperEffect, Twist, Unwrap, UvwMap, Wave, Xform,
};
use open_formats_geometry::modifier::{ModContext, Modifier};

use crate::chunk::Chunk;
use crate::edit_poly;
use crate::scene::{Mesh, Node, Scene};
use open_formats_geometry::selection::{SelectionSpec, Soft, SubLevel, SubSelection};

pub mod class_ids {
    pub const BEND: (u32, u32) = (0x10, 0);
    pub const TURBOSMOOTH: (u32, u32) = (0x0d72_7b3e, 0x491d_29a7);
    pub const MESHSMOOTH: (u32, u32) = (0x32, 0x7f9e);
    pub const SYMMETRY: (u32, u32) = (0x2d7e_702b, 0x0be4_1a6e);
    pub const SHELL: (u32, u32) = (0x3b9b_1a16, 0x6d84_e8d0);
    pub const UVW_MAP: (u32, u32) = (0x000f_72b1, 0);
    pub const TWIST: (u32, u32) = (0x90, 0);
    pub const UNWRAP: (u32, u32) = (0x02df_2e3a, 0x72ba_4e1f);
    pub const RIPPLE: (u32, u32) = (69, 0);
    pub const WAVE: (u32, u32) = (71, 0);
    pub const TAPER: (u32, u32) = (0x20, 0);
    pub const MIRROR: (u32, u32) = (0xef92_aa7c, 0x511b_be75);
    pub const PUSH: (u32, u32) = (0x0618_372d, 0x67ad_0adf);
    pub const XFORM: (u32, u32) = (0x2521_5824, 0);
    pub const FFD_2: (u32, u32) = (0x2132_5596, 0x2cd1_0bd0);
    pub const FFD_3: (u32, u32) = (0x2132_5596, 0x2cd1_0bd9);
    pub const FFD_4: (u32, u32) = (0x2132_5596, 0x2cd1_0bd8);
    pub const FFD_BOX: (u32, u32) = (0x8ab3_6cc5, 0x82d7_fe74);
    pub const EXTRUDE: (u32, u32) = (0xa0, 0);
    pub const LATHE: (u32, u32) = (0xb0, 0);
    pub const EDIT_POLY: (u32, u32) = (0x79aa_6e1d, 0x71a0_75b7);
    pub const CAP_HOLES: (u32, u32) = (0x470a_1d7a, 0x5395_5c31);
    pub const BOOLEAN: (u32, u32) = (0x7bc2_09ad, 0x01bb_ac5d);
    pub const ARRAY: (u32, u32) = (0x8eb2_b3f7, 0x57da_4442);
    pub const PATH_DEFORM: (u32, u32) = (0x7f47_6a93, 0x2b96_3407);
    pub const CONFORM: (u32, u32) = (0x0b00, 0x57da_4442);
    pub const NOISE: (u32, u32) = (0xf997_b124, 0);
    pub const SPHERIFY: (u32, u32) = (0xde17_a34e, 0x8a41_e2a0);
    pub const STRETCH: (u32, u32) = (0x0001_00b0, 0x00bc_2d21);
    pub const RELAX: (u32, u32) = (0x64, 0x7f9e);
    pub const MATERIAL: (u32, u32) = (0x000f_8612, 0);
    pub const NORMAL: (u32, u32) = (0x000f_8614, 0);
    pub const SMOOTH: (u32, u32) = (0x000f_8613, 0);
    pub const DELETE_MESH: (u32, u32) = (0xf826_ee01, 0);
    pub const VERTEX_WELD: (u32, u32) = (0x7090_29e0, 0x2cfa_07bd);
    pub const CHAMFER: (u32, u32) = (0x332c_9510, 0x38bb_548c);
    pub const SWEEP: (u32, u32) = (0x25eb_c866, 0x1f88_220f);
    pub const BEVEL: (u32, u32) = (0x1017, 0x7f9e);
    pub const RENDERABLE_SPLINE: (u32, u32) = (0x817f_4d17, 0x8bc7_074a);
    pub const SPLINE_CHAMFER: (u32, u32) = (0x72ac_81a1, 0xdacd_97e0);
    pub const NORMALIZE_SPLINE: (u32, u32) = (0x72ac_81a1, 0xdacd_97da);
    pub const SPLINE_MIRROR: (u32, u32) = (0x72ac_81a1, 0x0be4_1a6e);
    pub const OPTIMIZE_SPLINE: (u32, u32) = (0x2cc9_9d17, 0x7c20_cd30);
}

/// Modifiers that leave the vertices where they are: they change mapping, smoothing, normals,
/// selection or material ids, or act only at render time. They are passed through, with a note
/// of what they would have changed.
const GEOMETRY_UNCHANGED: &[((u32, u32), &str)] = &[
    ((0x5f32_de13, 0), "its UV transform is not applied yet"),            // UVW Xform
    ((0x765f_3fe6, 0x1571_6c20), "displacement happens at render time"),  // VRayDisplacementMod
    ((0x73d8_ff93, 0), "selection only"),                                 // Mesh Select
    ((0x7ce5_206b, 0x3118_1505), "selection only"),                       // Poly Select
    ((0x000f_8611, 0), "selection only"),                                 // Vol. Select
    ((0x597d_58ee, 0x0dec_17af), "its material ids are not applied yet"), // MaterialByElement
    ((0x21ce_6ea4, 0x7ed4_34db), "its UVs are not rebuilt yet"),          // Camera Map
];

const MODIFIER_SUPER_CLASS: u32 = 0x810;
const MOD_CONTEXT: u16 = 0x2500;
const MOD_CONTEXT_BOX: u16 = 0x2511;
const MOD_CONTEXT_FRAME: u16 = 0x2510;

/// What became of each modifier on a node, top of the stack first.
#[derive(Debug, Clone, PartialEq)]
pub struct ModifierResult {
    pub index: usize,
    pub class: String,
    pub applied: bool,
    /// Why it was not applied; or, when it was, what it would change that is left out.
    pub reason: Option<String>,
}

/// A node's geometry with as many of its modifiers applied as we can evaluate, bottom of the
/// stack up. Evaluation stops at the first modifier we cannot apply, because everything above it
/// would be computed on the wrong input.
pub struct Evaluated {
    pub mesh: Mesh,
    pub modifiers: Vec<ModifierResult>,
}

/// A node's modifier stack as an editor holds it: a base mesh, and above it the modifiers as
/// values that can be changed and run again ([`Modifier::apply`]). Applying, bottom first, every
/// entry that is not `in_base`, is `applied` and has a `modifier` gives the node's evaluated mesh.
pub struct Stack {
    /// The geometry under the editable part of the stack: the object, or, when the stack holds a
    /// modifier that has no [`Modifier`] form (Edit Poly, a shape's Extrude or Lathe), the result
    /// of the topmost such one, with everything below it.
    pub base: Mesh,
    /// Top of the stack first, as Max lists it.
    pub modifiers: Vec<StackEntry>,
    /// The sub-object selection the base passes up (an Edit Poly in it left at a level), which
    /// the modifiers above act on ([`Modifier::apply_selected`]).
    pub selection: Option<SelectionSpec>,
}

pub struct StackEntry {
    pub result: ModifierResult,
    /// Its settings, when it has a [`Modifier`] form. `None` for a modifier that leaves the
    /// geometry alone here (Unwrap UVW, Smooth), one in the base, and one that cannot be read.
    pub modifier: Option<Modifier>,
    /// A Boolean or a Conform, whose operands or targets are other nodes, named: run it with
    /// [`Scene::apply_operated`], or give an editor's stack the nodes' meshes.
    pub operated: Option<Operated>,
    /// Already part of [`Stack::base`].
    pub in_base: bool,
}

/// A modifier on the stack that takes other nodes: a Boolean's operands (each node's name and its operation), or a
/// Conform's settings and its targets' names.
#[derive(Debug, Clone, PartialEq)]
pub enum Operated {
    Boolean(Vec<(String, open_formats_geometry::boolean::OperandOperation)>),
    Conform(open_formats_geometry::modifier::conform::ConformSettings, Vec<String>),
}

/// What one modifier on the stack does, as read from the file.
enum Stage {
    Modifier(Modifier),
    /// Its operations, and the selection it passes up (none at object level).
    EditPoly(Vec<edit_poly::Operation>, Option<SelectionSpec>),
    /// A Boolean's operands in turn: each node's name and its operation.
    Boolean(Vec<(String, open_formats_geometry::boolean::OperandOperation)>),
    /// An Array, and the object its spline is (a node), when it has one.
    Array(Box<open_formats_geometry::modifier::array::Array>, Option<usize>),
    /// A Conform: its settings and the objects it lays the mesh on (nodes).
    Conform(open_formats_geometry::modifier::conform::ConformSettings, Vec<usize>),
    /// Passed through; the note says what Max would have changed.
    Unchanged(String),
}

/// `a` then `b`, for matrices taking a point as a row vector (rows for x, y, z, then the move).
fn then(a: [[f32; 3]; 4], b: [[f32; 3]; 4]) -> [[f32; 3]; 4] {
    let row = |r: [f32; 3]| [0, 1, 2].map(|k| r[0] * b[0][k] + r[1] * b[1][k] + r[2] * b[2][k]);
    let t = row(a[3]);
    [row(a[0]), row(a[1]), row(a[2]), [t[0] + b[3][0], t[1] + b[3][1], t[2] + b[3][2]]]
}

impl Scene {
    pub fn evaluate(&self, node: &Node) -> Option<Evaluated> {
        self.run(node, false).map(|(evaluated, _)| evaluated)
    }

    /// The node's modifier stack, with its base and each modifier's settings; `None` when the
    /// geometry under it is not read yet.
    pub fn stack(&self, node: &Node) -> Option<Stack> {
        let (evaluated, stack) = self.run(node, true)?;
        let (base, read, operated, base_top, selection) = stack?;
        let count = evaluated.modifiers.len();
        let modifiers = evaluated
            .modifiers
            .into_iter()
            .zip(read.into_iter().zip(operated))
            .enumerate()
            .map(|(k, (result, (modifier, operated)))| {
                // `k` counts from the top; the base holds the bottom `count - base_top` of them.
                let in_base = base_top.is_some_and(|top| count - 1 - k <= top);
                StackEntry { modifier: if in_base { None } else { modifier }, operated: if in_base { None } else { operated }, result, in_base }
            })
            .collect();
        Some(Stack { base, modifiers, selection })
    }

    /// Evaluates the stack; with `keep_stack`, also the base an editor starts from, each
    /// modifier's settings (top first) and the bottom-up position of the topmost modifier the base
    /// holds.
    #[allow(clippy::type_complexity)]
    fn run(
        &self,
        node: &Node,
        keep_stack: bool,
    ) -> Option<(Evaluated, Option<(Mesh, Vec<Option<Modifier>>, Vec<Option<Operated>>, Option<usize>, Option<SelectionSpec>)>)> {
        let stacked = self.stacked_modifiers(node);
        // A shape under its stack: the modifiers at the bottom keep it a shape until one makes a mesh.
        let base_object = self.base_object(node)?;
        let (mut mesh, generated) =
            match (self.shape(base_object).is_some() && !stacked.is_empty()).then(|| self.shape_up_stack(base_object, &stacked)).flatten() {
                Some((mesh, count)) => (mesh, Some(count)),
                None => (self.node_mesh(node)?, None),
            };
        if stacked.is_empty() {
            let stack = keep_stack.then(|| (mesh.clone(), Vec::new(), Vec::new(), None, None));
            return Some((Evaluated { mesh, modifiers: Vec::new() }, stack));
        }
        // Each stack holds one mod context per modifier, in the same order as its modifiers.
        let mut contexts = Vec::with_capacity(stacked.len());
        let mut position_in_stack = 0;
        for (k, &(_, stack)) in stacked.iter().enumerate() {
            if k > 0 && stacked[k - 1].1 != stack {
                position_in_stack = 0;
            }
            contexts.push(self.mod_contexts(stack).get(position_in_stack).copied());
            position_in_stack += 1;
        }
        let modifiers: Vec<usize> = stacked.iter().map(|&(m, _)| m).collect();
        let mut results: Vec<ModifierResult> = Vec::new();
        let mut read: Vec<Option<Modifier>> = Vec::new();
        let mut operated: Vec<Option<Operated>> = Vec::new();
        let mut stopped: Option<String> = None;
        // The base: the mesh as it stands above the topmost modifier without a Modifier form.
        let mut base = keep_stack.then(|| mesh.clone());
        let mut base_top: Option<usize> = None;
        // The sub-object selection passed up, from an Edit Poly left at a level, and the one the
        // stack's base passes.
        let mut base_selection: Option<SelectionSpec> = None;
        let mut selection: Option<SubSelection> = None;
        // Set once a chamfer below has numbered the mesh our way: what counts Max's numbers above it can't run.
        let mut renumbered = false;
        // Modifiers are listed top first; apply from the bottom.
        for (position, &modifier) in modifiers.iter().enumerate().rev() {
            let class = self.class_of(modifier).map_or_else(|| "modifier".to_string(), |c| c.name.clone());
            let from_bottom = modifiers.len() - 1 - position;
            if generated.is_some_and(|count| from_bottom < count) {
                results.push(ModifierResult { index: modifier, class, applied: true, reason: self.generated_note(modifier) });
                read.push(None);
                operated.push(None);
                base_top = Some(from_bottom);
                continue;
            }
            // An Array's spline is resolved here, where the node is known, so the stack holds it whole. One whose picked
            // spline (or a Path Deform whose path) cannot be read is refused, but its settings and the node's name still
            // go to the stack, for an editor to give it the shape.
            let mut kept: Option<Modifier> = None;
            let stage = match self.read_modifier(modifier, contexts.get(position).copied().flatten()) {
                Ok(Stage::Array(array, spline)) => {
                    let named = Modifier::Array(Box::new(open_formats_geometry::modifier::array::Array {
                        spline_node: spline.and_then(|s| self.nodes().into_iter().find(|n| n.index == s).map(|n| n.name)),
                        ..(*array).clone()
                    }));
                    let resolved = if array.kind == open_formats_geometry::modifier::array::ArrayType::Spline {
                        self.array_with_spline(node, *array, spline).map(|a| Stage::Modifier(Modifier::Array(Box::new(a))))
                    } else {
                        Ok(Stage::Modifier(named.clone()))
                    };
                    if resolved.is_err() {
                        kept = Some(named);
                    }
                    resolved
                }
                Ok(Stage::Modifier(Modifier::PathDeform(m))) if m.path.is_none() && m.path_node.is_some() => {
                    kept = Some(Modifier::PathDeform(m));
                    Err("its path's shape is not read".to_string())
                }
                other => other,
            };
            read.push(match &stage {
                Ok(Stage::Modifier(m)) => Some(m.clone()),
                _ => kept,
            });
            operated.push(match &stage {
                Ok(Stage::Boolean(operands)) => Some(Operated::Boolean(operands.clone())),
                Ok(Stage::Conform(settings, targets)) => {
                    let nodes = self.nodes();
                    Some(Operated::Conform(*settings, targets.iter().filter_map(|t| nodes.iter().find(|n| n.index == *t).map(|n| n.name.clone())).collect()))
                }
                _ => None,
            });
            let outcome = match (&stopped, stage) {
                (Some(below), _) => Err(format!("{below} below it was not applied")),
                (None, Ok(Stage::EditPoly(..) | Stage::Modifier(Modifier::Unwrap(_)))) if renumbered => {
                    Err("a chamfer below it numbered the mesh our way: not replayed yet".to_string())
                }
                (None, Err(reason)) => Err(reason),
                (None, Ok(Stage::Unchanged(note))) => Ok(Some(note)),
                (None, Ok(Stage::Modifier(m))) => {
                    let before = (mesh.geometry.polygons.clone(), mesh.geometry.positions.len());
                    let note = m.apply_selected(&mut mesh.geometry, selection.as_ref(), &mesh.edges).map(std::borrow::Cow::into_owned);
                    // The selection passes a modifier that keeps the polygons.
                    if mesh.geometry.polygons != before.0 || mesh.geometry.positions.len() != before.1 {
                        selection = None;
                    }
                    Ok(note)
                }
                (None, Ok(Stage::Conform(settings, targets))) => self
                    .run_conform(node, &mut mesh, &settings, &targets, selection.as_ref().map(|s| s.weights.as_slice()))
                    .map(|missed| (missed > 0).then(|| format!("{missed} points met no target and stayed"))),
                (None, Ok(Stage::Array(..))) => Err("an Array's spline was not resolved".to_string()),
                (None, Ok(Stage::Boolean(operands))) => self.run_boolean(node, &mut mesh, &operands).map(|()| {
                    selection = None;
                    None
                }),
                (None, Ok(Stage::EditPoly(operations, passed))) => edit_poly::replay(&mut mesh, &operations).and_then(|numbered_by_us| {
                    renumbered |= numbered_by_us;
                    // What it passes up counts Max's numbers, which a chamfer numbered our way no longer are.
                    if numbered_by_us && position > 0 && passed.is_some() {
                        return Err("the selection it passes up, after a chamfer numbered our way: not replayed yet".to_string());
                    }
                    selection = passed.as_ref().map(|p| p.on(&open_formats_geometry::poly::Poly::with_edges(mesh.geometry.clone(), mesh.edges.clone())));
                    if keep_stack {
                        base = Some(mesh.clone());
                        base_top = Some(from_bottom);
                        base_selection = passed;
                    }
                    Ok(numbered_by_us.then(|| {
                        "a chamfer approximated: its points are Max's but for the fill where three or more chosen edges meet, its numbers and UVs ours"
                            .to_string()
                    }))
                }),
            };
            match outcome {
                Ok(note) => results.push(ModifierResult { index: modifier, class, applied: true, reason: note }),
                Err(reason) => {
                    stopped.get_or_insert_with(|| class.clone());
                    results.push(ModifierResult { index: modifier, class, applied: false, reason: Some(reason) });
                }
            }
        }
        results.reverse();
        read.reverse();
        operated.reverse();
        let stack = base.map(|base| (base, read, operated, base_top, base_selection));
        Some((Evaluated { mesh, modifiers: results }, stack))
    }

    /// Each stack holds one mod context per modifier, in the same order as its modifiers.
    fn stack_contexts(&self, stacked: &[(usize, usize)]) -> Vec<Option<&Chunk>> {
        let mut position_in_stack = 0;
        stacked
            .iter()
            .enumerate()
            .map(|(k, &(_, stack))| {
                if k > 0 && stacked[k - 1].1 != stack {
                    position_in_stack = 0;
                }
                let found = self.mod_contexts(stack).get(position_in_stack).copied();
                position_in_stack += 1;
                found
            })
            .collect()
    }

    /// A node's shape with the modifiers that keep it a shape applied, up to the first that doesn't.
    pub fn shape_through_stack(&self, node: &Node) -> Option<open_formats_geometry::shapes::Shape> {
        let mut shape = self.shape(self.base_object(node)?)?;
        let stacked = self.stacked_modifiers(node);
        let contexts = self.stack_contexts(&stacked);
        for (position, &(modifier, _)) in stacked.iter().enumerate().rev() {
            if !self.shape_modifier(modifier, contexts[position], &mut shape) {
                break;
            }
        }
        Some(shape)
    }

    /// A node's shape run up its stack from the bottom: what keeps it a shape changes its splines
    /// (Spline Chamfer, Normalize, Spline Mirror, a deformer moving knots and handles), until a
    /// modifier makes a mesh of it (Extrude, Lathe, Bevel, Sweep, Renderable Spline). Returns the mesh
    /// and how many modifiers from the bottom it took. A shape nothing makes a mesh of, set to render,
    /// is its tubes. `None` when it never becomes a mesh.
    fn shape_up_stack(&self, base: usize, stacked: &[(usize, usize)]) -> Option<(Mesh, usize)> {
        use open_formats_geometry::shapes;
        let mut shape = self.shape(base)?;
        let contexts = self.stack_contexts(stacked);
        let mut ran = 0;
        for (done, (position, &(modifier, _))) in stacked.iter().enumerate().rev().enumerate() {
            match self.generate(modifier, base, &shape) {
                Ok(mesh) => return Some((mesh, done + 1)),
                Err(_) => {
                    if !self.shape_modifier(modifier, contexts[position], &mut shape) {
                        break;
                    }
                    ran += 1;
                }
            }
        }
        let render = shape.render?;
        let tube = shapes::tube(&shape.splines, shape.interpolation, render.thickness, render.sides, render.angle);
        // Whatever could not run stays above it, as for any mesh; what ran has moved the knots already.
        Some((Mesh { kind: crate::scene::GeometryKind::Shape, source: base, geometry: tube, edges: Vec::new() }, ran))
    }

    /// The box a modifier without a gizmo was fitted to, from its mod context; one fitted to a turned or moved
    /// frame (over a sub-object selection) is refused.
    fn fitted_box(&self, context: Option<&Chunk>, class: &str) -> Result<Option<open_formats_geometry::modifier::Extent>, String> {
        match self.mod_context(context) {
            Some(found) if found.frame != IDENTITY => Err(format!("{class} added over a selection is not evaluated yet")),
            Some(found) => Ok(found.bounds),
            None => Ok(None),
        }
    }

    /// What a modifier that made its mesh from a shape left unlike Max's.
    fn generated_note(&self, modifier: usize) -> Option<String> {
        let class = self.class_of(modifier)?.class_id;
        let grid = |name: &str| self.param(modifier, name).is_some_and(|p| p.int() == 1);
        if (class == class_ids::EXTRUDE && grid("capType")) || (class == class_ids::BEVEL && grid("Cap_Type")) {
            Some("Grid caps are one polygon here: the same area, without Max's vertices inside".to_string())
        } else if class == class_ids::SWEEP {
            Some("approximate past the path's first bend: within 3.4% of the section's size (sweep-2027)".to_string())
        } else {
            None
        }
    }

    /// A modifier that leaves a shape a shape. Returns whether it was one this reader can run.
    fn shape_modifier(&self, modifier: usize, context: Option<&Chunk>, shape: &mut open_formats_geometry::shapes::Shape) -> bool {
        use open_formats_geometry::shapes::edit;
        let Some(entry) = self.class_of(modifier) else { return false };
        let number = |name: &str, default: f32| self.param(modifier, name).map_or(default, |p| p.float());
        let on = |name: &str, default: bool| self.param(modifier, name).map_or(default, |p| p.int() != 0);
        match entry.class_id {
            // With nothing selected it works on every knot: `useSelection` narrows only a selection
            // passed up, which a plain shape has not.
            class_ids::SPLINE_CHAMFER => {
                if on("CornerKnotsOnly", false) {
                    return false;
                }
                let settings = edit::Corners {
                    amount: number("amount", 1.0),
                    depth: number("depth", 0.5),
                    radius: on("UseRadius", false),
                    // Max skips corners under the minimum angle with Limit Effect off too (spline-ops' MChamfer: 7 knots).
                    min_angle: if on("useminangle", true) { number("minangle", 20.0).to_radians() } else { 0.0 },
                };
                for spline in &mut shape.splines {
                    edit::corners(spline, settings, |_| true);
                }
                true
            }
            class_ids::NORMALIZE_SPLINE => {
                // By length only: by knot count is not built.
                if self.param(modifier, "NormalizeType").is_some_and(|p| p.int() != 0) {
                    return false;
                }
                edit::normalize_spline(shape, number("length", 20.0));
                true
            }
            class_ids::SPLINE_MIRROR => {
                let settings = edit::Mirroring {
                    axis: self.param(modifier, "axis").map_or(0, |p| p.int().clamp(0, 2) as usize),
                    flip: on("flip", false),
                    slice: on("slice", true),
                    weld: on("weld", true),
                    threshold: number("threshold", 10.0),
                };
                edit::mirror(shape, &settings);
                true
            }
            _ => {
                // A deformer moves every knot and handle as it would a vertex.
                let Ok(Stage::Modifier(m)) = self.read_modifier(modifier, context) else { return false };
                if !matches!(
                    m,
                    Modifier::Bend(_)
                        | Modifier::Twist(_)
                        | Modifier::Taper(_)
                        | Modifier::Ffd(_)
                        | Modifier::Xform(_)
                        | Modifier::Noise(_)
                        | Modifier::Wave(_)
                        | Modifier::Spherify { .. }
                        | Modifier::Stretch { .. }
                        | Modifier::Push(_)
                ) {
                    return false;
                }
                let mut positions = Vec::new();
                for spline in &shape.splines {
                    for k in &spline.knots {
                        positions.extend([k.point, k.in_handle, k.out_handle]);
                    }
                }
                let mut points = open_formats_geometry::Mesh::new(positions, Vec::new());
                m.apply(&mut points);
                let mut moved = points.positions.into_iter();
                for spline in &mut shape.splines {
                    for k in &mut spline.knots {
                        k.point = moved.next().unwrap();
                        k.in_handle = moved.next().unwrap();
                        k.out_handle = moved.next().unwrap();
                    }
                    // A Corner knot's handles follow from where its neighbours went (settings-2027's Shape cases).
                    spline.update_handles();
                }
                true
            }
        }
    }

    /// An Extrude's or a Lathe's mapping: none unless Generate Mapping Coords is on, and then by Real-World Map
    /// Size, which neither keeps in its parameter block: chunk `0x2150`, there once the setting has been touched,
    /// holds it as a `u32` at `0x0110` / `0x0130` (shape-maps-2027: 1 on MapArcReal and MapLatheReal, 0 on the rest).
    fn shape_mapping(&self, modifier: usize, mapped: bool) -> open_formats_geometry::shapes::ShapeMapping {
        use open_formats_geometry::shapes::ShapeMapping;
        if !mapped {
            return ShapeMapping::None;
        }
        let real = self
            .object(modifier)
            .and_then(|o| o.child(0x2150))
            .and_then(|c| c.child(0x0110))
            .and_then(|c| c.child(0x0130))
            .and_then(|c| c.data(self.bytes()))
            .is_some_and(|d| d.first().is_some_and(|&b| b != 0));
        if real { ShapeMapping::RealWorld } else { ShapeMapping::Unit }
    }

    /// A mesh made from a shape by a modifier. Extrude: ParamBlock2 at reference 0, 0 amount, 1
    /// segments, 2 cap start, 3 cap end, 6 Generate Mapping Coords. Lathe: an older ParamBlock at reference 1 (0
    /// degrees, 1 segments, 2 cap start, 3 cap end, 5 Weld Core, 7 Generate Mapping Coords; shape-maps-2027 against shapes-2027
    /// and splines-2027 shows which) and its axis, the Z axis of the gizmo at reference 0 (Lathe's X, Y and Z buttons turn
    /// the gizmo: splines-2027's, at Y, is turned −90° about X). Bevel and Sweep by their property
    /// names, Sweep's section as `sweep_section` finds it. Renderable Spline: tubes.
    fn generate(&self, modifier: usize, base: usize, shape: &open_formats_geometry::shapes::Shape) -> Result<Mesh, String> {
        use open_formats_geometry::shapes;
        let entry = self.class_of(modifier).ok_or("unknown class")?;
        let number = |name: &str, default: f32| self.param(modifier, name).map_or(default, |p| p.float());
        let on = |name: &str, default: bool| self.param(modifier, name).map_or(default, |p| p.int() != 0);
        let geometry = match entry.class_id {
            class_ids::EXTRUDE => {
                let params = self.param_block(self.reference(modifier, 0).ok_or("no parameter block")?).ok_or("no parameter block")?;
                let on = |i| int(&params, i).is_none_or(|v| v != 0);
                shapes::extrude_mapped(
                    &shape.splines,
                    shape.interpolation,
                    float(&params, 0).unwrap_or(0.0),
                    int(&params, 1).unwrap_or(1).max(1) as usize,
                    on(2),
                    on(3),
                    self.shape_mapping(modifier, int(&params, 6).is_some_and(|v| v != 0)),
                )
            }
            class_ids::LATHE => {
                let params = self.param_block(self.reference(modifier, 1).ok_or("no parameter block")?).ok_or("no parameter block")?;
                let gizmo = self.reference(modifier, 0).and_then(|r| self.transform(r)).map(|t| t.matrix());
                let (origin, axis) = gizmo.map_or(([0.0; 3], [0.0, 1.0, 0.0]), |m| (m[3], m[2]));
                let length = axis.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-9);
                let axis = axis.map(|c| c / length);
                let on = |i| int(&params, i).is_some_and(|v| v != 0);
                shapes::lathe_with(
                    &shape.splines,
                    shape.interpolation,
                    float(&params, 0).unwrap_or(360.0),
                    int(&params, 1).unwrap_or(16).max(1) as usize,
                    origin,
                    axis,
                    shapes::LatheOptions { cap_start: on(2), cap_end: on(3), mapping: self.shape_mapping(modifier, on(7)), weld_core: on(5) },
                )
            }
            class_ids::BEVEL => {
                if self.param(modifier, "Side_Type").is_some_and(|p| p.int() != 0) || self.param(modifier, "segments").is_some_and(|p| p.int() > 1) {
                    return Err("a curved or segmented Bevel side is not built yet".into());
                }
                let mut levels = vec![(number("Level_1_Height", 0.0), number("Level_1_Outline", 0.0))];
                if on("Use_Level_2", false) {
                    levels.push((number("Level_2_Height", 0.0), number("Level_2_Outline", 0.0)));
                }
                if on("Use_Level_3", false) {
                    levels.push((number("Level_3_Height", 0.0), number("Level_3_Outline", 0.0)));
                }
                shapes::bevel(&shape.splines, shape.interpolation, number("Starting_Outline", 0.0), &levels, on("Cap_Bottom", true), on("Cap_Top", true))
            }
            class_ids::SWEEP => {
                let section = self.sweep_section(modifier).ok_or("its section is not read")?;
                let mut sweep = shapes::sweep::Sweep::new(section);
                sweep.mirror_xz = on("MirrorXZPlane", false);
                sweep.mirror_xy = on("MirrorXYPlane", false);
                sweep.x_offset = number("XOffset", 0.0);
                sweep.y_offset = number("yOffset", 0.0);
                sweep.angle = number("angle", 0.0);
                sweep.pivot = self.param(modifier, "PivotAlignment").map(|p| p.int()).filter(|&p| (0..9).contains(&p)).map(|p| p as u8);
                sweep.banking = on("Banking", true);
                sweep.smooth_section = on("SmoothSection", true);
                sweep.smooth_path = on("SmoothPath", true);
                sweep.map_coords = on("GenerateMappingCoords", false);
                sweep.material_ids = on("GenMatIDs", true);
                sweep.apply(&shape.splines, shape.interpolation)
            }
            class_ids::RENDERABLE_SPLINE => {
                if self.param(modifier, "SymmetricalOrRectangular").is_some_and(|p| p.int() != 0) {
                    return Err("a rectangular section is not built yet".into());
                }
                // Its own settings, whatever the shape's say (settings-2027's RenderOverShape).
                let thickness = number("thickness", 1.0);
                let sides = self.param(modifier, "sides").map_or(12, |p| p.int().max(3) as usize);
                let angle = number("angle", 0.0).to_radians();
                shapes::tube(&shape.splines, shape.interpolation, thickness, sides, angle)
            }
            _ => return Err(format!("{} on a shape is not evaluated yet", entry.name)),
        };
        Ok(Mesh { kind: crate::scene::GeometryKind::Shape, source: base, geometry, edges: Vec::new() })
    }

    /// The shape a Sweep carries. Its block's entry 3 is the built-in section chosen, from 0, and that
    /// section is the modifier's reference 2 above it (it keeps Angle, the default, at 2 as well);
    /// with `CustomShape` on, the scene shape it picked is reference 1, a node. Evidence: sweep-2027.
    fn sweep_section(&self, modifier: usize) -> Option<open_formats_geometry::shapes::Shape> {
        let block = self.param_block(self.reference(modifier, 0)?)?;
        if self.param(modifier, "CustomShape").is_some_and(|p| p.int() != 0)
            && let Some(picked) = self.reference(modifier, 1)
        {
            let object = self.nodes().into_iter().find(|n| n.index == picked).and_then(|n| self.base_object(&n)).unwrap_or(picked);
            return self.shape(object);
        }
        let choice = block.iter().find(|p| p.index == 3).map_or(0, |p| p.int()).max(0) as u32;
        // A section never opened in the panel is not in the file yet: it has its default sizes.
        self.reference(modifier, choice + 2).and_then(|r| self.shape(r)).or_else(|| open_formats_geometry::shapes::sweep::built_in(choice as usize))
    }

    /// The edges selected in the Editable Poly under a modifier: bit 0 of the flags word each edge's record
    /// starts with in `0x010a` (chamfer-2027's SelOne, SelTwo, SelCorner). Found by the node holding the modifier.
    fn selected_edges(&self, modifier: usize) -> Result<Vec<[u32; 2]>, String> {
        let nodes: Vec<Node> = self.nodes().into_iter().filter(|n| self.modifiers(n).contains(&modifier)).collect();
        let [node] = nodes.as_slice() else { return Err("Selected Edges on an instanced Chamfer is not read yet".into()) };
        if self.modifiers(node).last() != Some(&modifier) {
            return Err("Selected Edges with a modifier under the Chamfer is not read yet".into());
        }
        let found = self.base_object(node).and_then(|base| {
            let data = self.object(base)?.child(0x08fe)?.child(0x010a)?.data(self.bytes())?;
            let values: Vec<u32> = data.as_chunks::<4>().0.iter().map(|&b| u32::from_le_bytes(b)).collect();
            let count = *values.first()? as usize;
            Some(values.get(1..1 + count * 3)?.chunks(3).filter(|r| r[0] & 1 != 0).map(|r| [r[1], r[2]]).collect())
        });
        found.ok_or_else(|| "Selected Edges on what is not an Editable Poly is not read yet".to_string())
    }

    /// A Boolean modifier's operands: its block's own references are one block per operand, the first the
    /// object itself; each holds in entry 5 the operand node's name and in entry 8 its operation, in the order
    /// MAXScript's AppendOperand names them. Evidence: boolean-2027.
    fn read_boolean(&self, modifier: usize) -> Result<Vec<(String, open_formats_geometry::boolean::OperandOperation)>, String> {
        use open_formats_geometry::boolean::OperandOperation as Op;
        let top = self.reference(modifier, 0).ok_or("no parameter block")?;
        let mut out = Vec::new();
        for (_, block) in self.references(top) {
            let Some(params) = self.param_block(block) else { continue };
            let Some(name) = params.iter().find(|p| p.index == 5).and_then(|p| string_of(&p.value)) else { continue };
            let operation = match params.iter().find(|p| p.index == 8).map_or(0, Param::int) {
                0 => Op::Union,
                1 => Op::Intersect,
                2 => Op::Subtract,
                3 => Op::Merge,
                4 => Op::Attach,
                5 => Op::Insert,
                7 => Op::Split,
                other => return Err(format!("operation {other} of a Boolean is not built yet")),
            };
            out.push((name, operation));
        }
        Ok(out)
    }

    /// Whether `node`'s Booleans lead, through their operands, to the node named `target`, or round in a circle.
    fn booleans_reach(&self, node: &Node, target: &str, nodes: &[Node], seen: &mut Vec<usize>) -> bool {
        if node.name == target || seen.contains(&node.index) {
            return true;
        }
        seen.push(node.index);
        let reached = self.modifiers(node).into_iter().filter(|&m| self.class_of(m).is_some_and(|c| c.class_id == class_ids::BOOLEAN)).any(|m| {
            self.read_boolean(m).is_ok_and(|operands| {
                operands
                    .iter()
                    .any(|(name, _)| nodes.iter().filter(|n| n.name == *name && n.index != node.index).any(|n| self.booleans_reach(n, target, nodes, seen)))
            })
        });
        seen.pop();
        reached
    }

    /// Runs a Boolean's operands on `mesh`: each named node's evaluated mesh, brought into this object's space.
    fn run_boolean(&self, node: &Node, mesh: &mut Mesh, operands: &[(String, open_formats_geometry::boolean::OperandOperation)]) -> Result<(), String> {
        use open_formats_geometry::boolean::{placed, with_operand};
        use open_formats_geometry::poly::Poly;
        let nodes = self.nodes();
        let here = self.object_matrix(node).ok_or("its place is not read")?;
        let back = invert(here).ok_or("its place cannot be undone")?;
        let mut poly = Poly::with_edges(mesh.geometry.clone(), mesh.edges.clone());
        for (name, operation) in operands {
            // The file names its operands, and Max lets two nodes share a name.
            let named: Vec<&Node> = nodes.iter().filter(|n| n.name == *name).collect();
            let [other] = named.as_slice() else {
                return Err(if named.is_empty() { format!("operand {name} is not in the file") } else { format!("more than one node is named {name}") });
            };
            if other.index == node.index {
                return Err(format!("operand {name} is the object itself"));
            }
            if self.booleans_reach(other, &node.name, &nodes, &mut Vec::new()) {
                return Err(format!("operand {name} is built from this object"));
            }
            let run = self.evaluate(other).ok_or_else(|| format!("operand {name} is not read"))?;
            let there = self.object_matrix(other).ok_or_else(|| format!("operand {name}'s place is not read"))?;
            let m = then(there, back);
            let elements = [m[0][0], m[0][1], m[0][2], 0.0, m[1][0], m[1][1], m[1][2], 0.0, m[2][0], m[2][1], m[2][2], 0.0, m[3][0], m[3][1], m[3][2], 1.0];
            let operand = placed(&run.mesh.geometry, &elements)?;
            poly = with_operand(&poly, &operand, *operation)?;
        }
        mesh.geometry = poly.mesh;
        mesh.edges = poly.edges;
        Ok(())
    }

    /// An Array modifier's settings (array-2027), and the object its spline is when it has one (a node of
    /// the parameter block's references: the file keeps the picked spline there). Refused: what Max draws
    /// from its own random sequence, its Surface and Phyllotaxis types, and the settings not worked out.
    fn read_array(&self, modifier: usize) -> Result<(open_formats_geometry::modifier::array::Array, Option<usize>), String> {
        use open_formats_geometry::modifier::array::{Array, ArrayType, SplineDistribution, Spread};
        let number = |name: &str| self.param(modifier, name).map(|p| p.float());
        let whole = |name: &str| self.param(modifier, name).map(|p| p.int());
        let f = |name: &str, default: f32| number(name).unwrap_or(default);
        let i = |name: &str, default: i32| whole(name).unwrap_or(default);
        let on = |name: &str| i(name, 0) != 0;
        let kind = match i("type", 0) {
            0 => ArrayType::Grid,
            1 => ArrayType::Radial,
            2 => ArrayType::Spline,
            3 => return Err("Array over a surface is not built yet".into()),
            _ => return Err("Array's Phyllotaxis is not built yet".into()),
        };
        let random = [
            "randomizationPositionX",
            "randomizationPositionY",
            "randomizationPositionZ",
            "randomizationRotationX",
            "randomizationRotationY",
            "randomizationRotationZ",
            "randomizationScaleX",
            "randomizationScaleY",
            "randomizationScaleZ",
            "remove",
            "splineVariation",
        ];
        if let Some(name) = random.iter().find(|n| f(n, 0.0) != 0.0) {
            return Err(format!("Array's {name} draws from Max's own random sequence, not matched"));
        }
        if f("applyto", 100.0) != 100.0 {
            return Err("Array's Apply To draws from Max's own random sequence, not matched".into());
        }
        for name in ["byElement", "packElements", "staggerRows", "staggerRings", "equidistantRings"] {
            if on(name) {
                return Err(format!("Array's {name} is not built yet"));
            }
        }
        for name in ["axialOffset", "radialOffset", "ringOffset", "radialPhase", "ringPhase"] {
            if f(name, 0.0) != 0.0 {
                return Err(format!("Array's {name} is not built yet"));
            }
        }
        if i("uvMethod", 0) != 0 || i("matIDMethod", 0) != 0 || i("matIDFrom", 1) != 1 || i("matIDTo", 1) != 1 {
            return Err("Array's material ids and UVs are not built yet".into());
        }
        let world = [f("worldRotationX", 0.0), f("worldRotationY", 0.0), f("worldRotationZ", 0.0)];
        let position = [f("posx", 0.0), f("posy", 0.0), f("posz", 0.0)];
        if kind != ArrayType::Grid && (f("strength", 100.0) != 100.0 || world != [0.0; 3]) {
            return Err("Array's Strength and World Rotation are worked out on a grid only".into());
        }
        if kind == ArrayType::Radial && position != [0.0; 3] {
            return Err("Array's Position on a radial array is not worked out".into());
        }
        let grid_distribution = i("distributionMethod", 1);
        if kind == ArrayType::Grid && grid_distribution > 1 {
            return Err(format!("Array's distribution {grid_distribution} is not worked out"));
        }
        let (scale_method, position_method, rotation_method) = match kind {
            ArrayType::Grid => ("gridScaleMethod", "gridPositionMethod", "gridLocalRotationMethod"),
            ArrayType::Radial => ("radialScaleMethod", "gridPositionMethod", "radialLocalRotationMethod"),
            ArrayType::Spline => ("splineScaleMethod", "splinePositionMethod", "splineLocalRotationMethod"),
        };
        let spread = |name: &str| match i(name, 0) {
            0 => Ok(Spread::Uniform),
            1 => Ok(Spread::Incremental),
            2 => Ok(Spread::Alternate),
            other => Err(format!("Array's {name} {other} is not worked out")),
        };
        let spline_distribution = match i("splineDistributionMethod", 0) {
            0 => SplineDistribution::Evenly,
            1 => SplineDistribution::Spacing,
            2 => SplineDistribution::Fill,
            3 => SplineDistribution::Knots,
            other => return Err(format!("Array's spline distribution {other} is not worked out")),
        };
        // The block's node parameters take its reference slots in order (array-2027: six slots, the picked spline at
        // 0): Reference Spline, then the spline's surface, the look-at object, the surface reference, the cull object and
        // Phyllotaxis's spline.
        let block = self.reference(modifier, 0);
        let nodes = self.nodes();
        let picked_at = |slot: u32| block.and_then(|b| self.reference(b, slot)).filter(|r| nodes.iter().any(|n| n.index == *r));
        let spline = picked_at(0);
        if kind == ArrayType::Spline && (1..=4).any(|slot| picked_at(slot).is_some()) {
            return Err("Array's spline with another picked object (surface, look-at, cull) is not built yet".into());
        }
        let deg = |name: &str, default: f32| f(name, default).to_radians();
        let array = Array {
            kind,
            fit: grid_distribution == 0,
            counts: ["countX", "countY", "countZ"].map(|n| i(n, 1).max(1) as usize),
            offsets: [f("offsetX", 1.0), f("offsetY", 1.0), f("offsetZ", 1.0)],
            spacings: [f("spacingX", 0.0), f("spacingY", 0.0), f("spacingZ", 0.0)],
            sizes: [f("width", 1.0), f("length", 1.0), f("height", 1.0)],
            center: on("center"),
            strength: f("strength", 100.0) / 100.0,
            world_rotation: world.map(f32::to_radians),
            radial_axis: i("radialAxis", 2).clamp(0, 2) as usize,
            radial_count: i("radialCount", 5).max(1) as usize,
            radius: f("arrayRadius", 0.0),
            angles: on("useStartEndAngle").then(|| (deg("startAngle", 0.0), deg("endAngle", 360.0))),
            orientation: f("orientation", 100.0) / 100.0,
            rings: i("rings", 1).max(1) as usize,
            offset_rings: f("offsetRings", 1.0),
            spacing_rings: f("spacingRings", 0.0),
            rows: i("rows", 1).max(1) as usize,
            offset_rows: f("offsetRows", 1.0),
            spacing_rows: f("spacingRows", 0.0),
            spline: None,
            spline_node: None,
            spline_distribution,
            spline_axis: if on("useSplineAxis") { i("splineAxis", 0).clamp(0, 2) as usize } else { 0 },
            flip: on("flip"),
            axial_angle: deg("splineAxialAngle", 0.0),
            percent: f("splinePercentAmount", 0.0) / 100.0,
            extend: i("splinePercentType", 1) == 0,
            scale: [f("scaleX", 100.0) / 100.0, f("scaleY", 100.0) / 100.0, f("scaleZ", 100.0) / 100.0],
            scale_spread: spread(scale_method)?,
            position,
            position_spread: if kind == ArrayType::Radial { Spread::Uniform } else { spread(position_method)? },
            rotation: [deg("localRotationX", 0.0), deg("localRotationY", 0.0), deg("localRotationZ", 0.0)],
            rotation_spread: spread(rotation_method)?,
            seed: 0,
            jitter_position: [0.0; 3],
            jitter_rotation: [0.0; 3],
            jitter_scale: [0.0; 3],
            remove: 0.0,
        };
        Ok((array, spline))
    }

    /// Runs a Boolean or a Conform read from `node`'s stack ([`StackEntry::operated`]) on `mesh`, in `node`'s object
    /// space: what an editor does with the operand or target nodes' meshes.
    /// `weights` is the selection from below, one per vertex, which a Conform moves points by.
    pub fn apply_operated(&self, node: &Node, mesh: &mut Mesh, operated: &Operated, weights: Option<&[f32]>) -> Result<(), String> {
        match operated {
            Operated::Boolean(operands) => self.run_boolean(node, mesh, operands),
            Operated::Conform(settings, names) => {
                let nodes = self.nodes();
                let mut targets = Vec::new();
                for name in names {
                    let named: Vec<&Node> = nodes.iter().filter(|n| n.name == *name).collect();
                    let [one] = named.as_slice() else {
                        return Err(if named.is_empty() { format!("target {name} is not in the file") } else { format!("more than one node is named {name}") });
                    };
                    targets.push(one.index);
                }
                self.run_conform(node, mesh, settings, &targets, weights).map(|_| ())
            }
        }
    }

    /// Max's Conform modifier (2024 on; conform-2027): a ParamBlock2 at reference 0 (0 Method, 4 Strength as percent,
    /// 5 Offset, 8 Move Misses To Closest, 18 Adopt Normal, 30 Axis Sign, 36 Use Distance), its targets the block's
    /// references from slot 1 (slot 0 is the look-at helper). Along Axis is read; the rest refused.
    fn read_conform(&self, modifier: usize) -> Result<(open_formats_geometry::modifier::conform::ConformSettings, Vec<usize>), String> {
        use open_formats_geometry::modifier::conform::ConformSettings;
        let block = self.reference(modifier, 0).ok_or("no parameter block")?;
        let params = self.param_block(block).ok_or("no parameter block")?;
        let i = |id: u16, default: i32| params.iter().find(|p| p.index == id).map_or(default, Param::int);
        let f = |id: u16, default: f32| params.iter().find(|p| p.index == id).map_or(default, Param::float);
        match i(0, 0) {
            1 => {}
            0 => return Err("Conform's Along Vertex Normals carries the points that miss by a rule not worked out".into()),
            other => return Err(format!("Conform's method {other} is not built yet")),
        }
        if i(8, 0) != 0 {
            return Err("Conform's Move Misses To Closest is not checked against Max yet".into());
        }
        if i(36, 0) != 0 || f(18, 0.0) != 0.0 {
            return Err("Conform's Use Distance and Adopt Normal are not built yet".into());
        }
        let nodes = self.nodes();
        // Each target is a block of its own (Targets is a table of ParamBlock2s) referencing its node.
        let is_node = |r: usize| nodes.iter().any(|n| n.index == r);
        if self.reference(block, 0).is_some_and(is_node) {
            return Err("Conform with a look-at helper is not built yet".into());
        }
        if i(15, 0) != 0 {
            return Err("Conform's Apply To Whole Object is not built yet".into());
        }
        let targets: Vec<usize> = self
            .references(block)
            .into_iter()
            .filter(|&(slot, _)| slot >= 1)
            .flat_map(|(_, r)| if is_node(r) { vec![r] } else { self.references(r).into_iter().map(|(_, n)| n).filter(|&n| is_node(n)).collect() })
            .collect();
        let settings = ConformSettings { strength: f(4, 100.0) / 100.0, offset: f(5, 0.0), ..ConformSettings::along_axis(i(30, 0) != 0) };
        Ok((settings, targets))
    }

    /// A Conform run on `mesh`: each target node's evaluated mesh brought into this object's space.
    fn run_conform(
        &self,
        node: &Node,
        mesh: &mut Mesh,
        settings: &open_formats_geometry::modifier::conform::ConformSettings,
        targets: &[usize],
        weights: Option<&[f32]>,
    ) -> Result<usize, String> {
        use open_formats_geometry::boolean::placed;
        use open_formats_geometry::modifier::conform::{Placed, conform_on, surface_of};
        let nodes = self.nodes();
        let here = self.object_matrix(node).ok_or("its place is not read")?;
        let back = invert(here).ok_or("its place cannot be undone")?;
        let mut meshes = Vec::new();
        for &index in targets {
            let other = nodes.iter().find(|n| n.index == index).ok_or("a target is not a node in the file")?;
            if other.index == node.index {
                return Err("a target is the object itself".into());
            }
            let run = self.evaluate(other).ok_or_else(|| format!("target {} is not read", other.name))?;
            let there = self.object_matrix(other).ok_or_else(|| format!("target {}'s place is not read", other.name))?;
            let m = then(there, back);
            let elements = [m[0][0], m[0][1], m[0][2], 0.0, m[1][0], m[1][1], m[1][2], 0.0, m[2][0], m[2][1], m[2][2], 0.0, m[3][0], m[3][1], m[3][2], 1.0];
            meshes.push(placed(&run.mesh.geometry, &elements)?);
        }
        let Some(surface) = surface_of(&meshes) else { return Ok(0) };
        // A selection from below moves each point by its weight (Max's Apply To Whole Object is refused when on).
        Ok(conform_on(&mut mesh.geometry, Placed { surface: &surface, matrix: None }, None, weights, settings))
    }

    /// Path Deform (object space; path-deform-2027): an old ParamBlock at reference 0 (0 Percent as a share,
    /// 1 Stretch, 2 Rotation and 3 Twist in radians, 4 the axis, 5 Flip), the path's node at 1, the gizmo at 2.
    /// The path is taken in its own space: Max lays it at the pivot whatever its place.
    fn read_path_deform(&self, modifier: usize) -> Result<open_formats_geometry::modifier::path_deform::PathDeform, String> {
        let params = self.param_block(self.reference(modifier, 0).ok_or("no parameter block")?).ok_or("no parameter block")?;
        let gizmo = self.reference(modifier, 2).and_then(|r| self.transform(r)).map_or(IDENTITY, |g| prs_matrix(&g));
        if gizmo.iter().flatten().zip(IDENTITY.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-5) {
            return Err("Path Deform with its gizmo moved is not built yet".into());
        }
        let nodes = self.nodes();
        let picked = self.reference(modifier, 1).and_then(|r| nodes.iter().find(|n| n.index == r));
        let path = picked.and_then(|n| self.shape_through_stack(n));
        let path_node = picked.map(|n| n.name.clone());
        Ok(open_formats_geometry::modifier::path_deform::PathDeform {
            path,
            path_node,
            percent: float(&params, 0).unwrap_or(0.0),
            stretch: float(&params, 1).unwrap_or(1.0),
            rotation: float(&params, 2).unwrap_or(0.0),
            twist: float(&params, 3).unwrap_or(0.0),
            axis: int(&params, 4).unwrap_or(2).clamp(0, 2) as usize,
            flip: int(&params, 5).unwrap_or(0) != 0,
        })
    }

    /// An Array with its spline (the node `spline`, through its own stack) brought into this object's space.
    fn array_with_spline(
        &self,
        node: &Node,
        mut array: open_formats_geometry::modifier::array::Array,
        spline: Option<usize>,
    ) -> Result<open_formats_geometry::modifier::array::Array, String> {
        if let Some(index) = spline {
            let nodes = self.nodes();
            let other = nodes.iter().find(|n| n.index == index).ok_or("its spline is not a node in the file")?;
            let mut shape = self.shape_through_stack(other).ok_or("its spline's shape is not read")?;
            let here = self.object_matrix(node).ok_or("its place is not read")?;
            let back = invert(here).ok_or("its place cannot be undone")?;
            let there = self.object_matrix(other).ok_or("its spline's place is not read")?;
            let m = then(there, back);
            let move_point = |p: [f32; 3]| [0, 1, 2].map(|k| p[0] * m[0][k] + p[1] * m[1][k] + p[2] * m[2][k] + m[3][k]);
            for knot in shape.splines.iter_mut().flat_map(|s| s.knots.iter_mut()) {
                knot.point = move_point(knot.point);
                knot.in_handle = move_point(knot.in_handle);
                knot.out_handle = move_point(knot.out_handle);
            }
            array.spline = Some(shape);
            array.spline_node = Some(other.name.clone());
        }
        Ok(array)
    }

    /// The stack's `0x2500` mod contexts, one per modifier, top first.
    fn mod_contexts(&self, stack: usize) -> Vec<&Chunk> {
        let Some(chunk) = self.object(stack) else { return Vec::new() };
        chunk.children().iter().filter(|c| c.id == MOD_CONTEXT).collect()
    }

    /// A mod context as the modifier runs in it: its frame (`0x2510`, object to context) and its
    /// box in that frame (`0x2511`), as stored; an empty box (min 1e30, max -1e30) is none. Applied
    /// over a sub-object selection the frame is centred on the selection (selection-2027: moved
    /// −32.5 along Z, the box ±7.5). A modifier holding it is evaluated in that frame, its gizmo as
    /// the file keeps it.
    fn mod_context(&self, context: Option<&Chunk>) -> Option<ModContext> {
        let context = context?;
        let bounds = context.child(MOD_CONTEXT_BOX).and_then(|c| c.data(self.bytes())).and_then(|data| {
            let v: Vec<f32> = data.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect();
            (v.len() >= 6 && v[0] <= v[3]).then(|| ([v[0], v[1], v[2]], [v[3], v[4], v[5]]))
        });
        Some(ModContext { frame: self.context_frame(context).unwrap_or(IDENTITY), bounds })
    }

    /// A mod context's frame, object space into the context's (`0x2510`: twelve floats, rows for
    /// x, y, z, then the move).
    fn context_frame(&self, context: &Chunk) -> Option<[[f32; 3]; 4]> {
        let data = context.child(MOD_CONTEXT_FRAME)?.data(self.bytes())?;
        let v: Vec<f32> = data.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect();
        (v.len() >= 12).then(|| [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]], [v[9], v[10], v[11]]])
    }

    /// The selection an Edit Poly passes up: its level (`0x0100`: 1 vertex, 2 edge, 3 border, 4
    /// face, 5 element; 0 object, which passes none), what its local data has selected there, and
    /// Soft Selection from its parameter block (5 on, 6 by edge distance, 7 the distance, 9
    /// falloff, 10 pinch, 11 bubble).
    fn passed_selection(&self, modifier: usize, local: &Chunk) -> Option<SelectionSpec> {
        let level = self.object(modifier)?.child(0x0100)?.data(self.bytes())?.get(..4).map(|d| u32::from_le_bytes(d.try_into().unwrap()))?;
        let level = match level {
            1 => SubLevel::Vertex,
            2 => SubLevel::Edge,
            3 => SubLevel::Border,
            4 => SubLevel::Polygon,
            5 => SubLevel::Element,
            _ => return None,
        };
        let [vertices, edges, faces] = edit_poly::current_selection(local, self.bytes());
        let picked = match level {
            SubLevel::Vertex => vertices,
            SubLevel::Edge | SubLevel::Border => edges,
            SubLevel::Polygon | SubLevel::Element => faces,
        };
        let soft = self.reference(modifier, 0).and_then(|r| self.param_block(r)).and_then(|params| {
            (int(&params, 5).unwrap_or(0) != 0).then(|| Soft {
                falloff: float(&params, 9).unwrap_or(20.0),
                pinch: float(&params, 10).unwrap_or(0.0),
                bubble: float(&params, 11).unwrap_or(0.0),
                edge_distance: (int(&params, 6).unwrap_or(0) != 0).then(|| int(&params, 7).unwrap_or(1).max(1) as usize),
            })
        });
        let picked: Vec<u32> = picked.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| i as u32).collect();
        Some(SelectionSpec { level, picked, soft })
    }

    /// Reads one modifier: its settings, Edit Poly's operations, or a note on what it leaves out.
    fn read_modifier(&self, modifier: usize, context: Option<&Chunk>) -> Result<Stage, String> {
        let entry = self.class_of(modifier).ok_or("unknown class")?;
        if entry.super_class_id != MODIFIER_SUPER_CLASS {
            return Err("not an object-space modifier".into());
        }
        if let Some((_, note)) = GEOMETRY_UNCHANGED.iter().find(|(id, _)| *id == entry.class_id) {
            return Ok(Stage::Unchanged(format!("geometry unchanged; {note}")));
        }
        match entry.class_id {
            class_ids::EDIT_POLY => {
                let local = context.and_then(|c| c.child(edit_poly::LOCAL_DATA)).ok_or("no local data")?;
                Ok(Stage::EditPoly(edit_poly::operations(local, self.bytes()), self.passed_selection(modifier, local)))
            }
            class_ids::BEND => {
                let params = self.param_block(self.reference(modifier, 2).ok_or("no parameter block")?).ok_or("no parameter block")?;
                let center = self.reference(modifier, 1).and_then(|c| self.position_xyz(c)).unwrap_or([0.0; 3]);
                let gizmo = self.gizmo(modifier);
                let limit = (int(&params, 3).unwrap_or(0) != 0).then(|| (float(&params, 4).unwrap_or(0.0), float(&params, 5).unwrap_or(0.0)));
                let bend = Bend {
                    limit,
                    angle: float(&params, 0).ok_or("no angle")?.to_radians(),
                    direction: float(&params, 1).unwrap_or(0.0).to_radians(),
                    axis: int(&params, 2).unwrap_or(2).clamp(0, 2) as usize,
                    center,
                    extent: None,
                    gizmo,
                    context: self.mod_context(context),
                };
                Ok(Stage::Modifier(Modifier::Bend(bend)))
            }
            class_ids::TURBOSMOOTH => {
                let params = self.param_block(self.reference(modifier, 0).ok_or("no parameter block")?).ok_or("no parameter block")?;
                let iterations = int(&params, 0).unwrap_or(1).max(0) as usize;
                Ok(Stage::Modifier(Modifier::Smooth(Smooth { iterations, meshsmooth: false })))
            }
            // MeshSmooth's NURMS method (subdivMethod 2, the default) with its default strength and
            // smoothness is Catmull–Clark, as TurboSmooth is (meshsmooth-2027: Max's 26 vertices).
            class_ids::MESHSMOOTH => {
                let params = self.param_block(self.reference(modifier, 0).ok_or("no parameter block")?).ok_or("no parameter block")?;
                if int(&params, 9).unwrap_or(2) != 2 {
                    return Err("only the NURMS method is evaluated".into());
                }
                if float(&params, 2).is_some_and(|s| s < 1.0) {
                    return Err("smoothness below 1 is not evaluated yet".into());
                }
                let iterations = int(&params, 4).unwrap_or(1).max(0) as usize;
                Ok(Stage::Modifier(Modifier::Smooth(Smooth { iterations, meshsmooth: true })))
            }
            class_ids::SYMMETRY => {
                let params = self.param_block(self.reference(modifier, 0).ok_or("no parameter block")?).ok_or("no parameter block")?;
                // SymmetryFormat 0 is planar; radial symmetry is not evaluated.
                if int(&params, 5).unwrap_or(0) != 0 {
                    return Err("radial symmetry is not evaluated yet".into());
                }
                let axis = int(&params, 0).unwrap_or(0).clamp(0, 2) as usize;
                // Entry 4 is `flip` (symmetry-2027's MirroredFlip sets it, and keeps the −X side).
                let flip = int(&params, 4).is_some_and(|f| f != 0);
                let threshold = float(&params, 3).unwrap_or(0.01);
                // The mirror gizmo is a Position/Rotation/Scale the modifier references; its
                // position moves the plane. A turned gizmo is not evaluated.
                let gizmo = self.references(modifier).into_iter().find_map(|(_, r)| self.transform(r));
                if gizmo.is_some_and(|g| g.rotation.iter().any(|a| a.abs() > 1e-6)) {
                    return Err("a turned mirror gizmo is not evaluated yet".into());
                }
                let offset = gizmo.map_or(0.0, |g| g.position[axis]);
                Ok(Stage::Modifier(Modifier::Symmetry(Symmetry { axis, flip, threshold, offset })))
            }
            class_ids::MIRROR => {
                // An older ParamBlock at reference 1: 0 axis (X, Y, Z, XY, YZ, ZX), 1 copy, 2
                // offset. Reference 0 is the gizmo, whose position is the mirror's centre.
                let params = self.param_block(self.reference(modifier, 1).ok_or("no parameter block")?).ok_or("no parameter block")?;
                let axes = match int(&params, 0).unwrap_or(0) {
                    0 => [true, false, false],
                    1 => [false, true, false],
                    2 => [false, false, true],
                    3 => [true, true, false],
                    4 => [false, true, true],
                    _ => [true, false, true],
                };
                let copy = int(&params, 1).is_some_and(|c| c != 0);
                let offset = float(&params, 2).unwrap_or(0.0);
                let gizmo = self.reference(modifier, 0).and_then(|r| self.transform(r));
                if gizmo.is_some_and(|g| g.rotation.iter().any(|a| a.abs() > 1e-6)) {
                    return Err("a turned mirror gizmo is not evaluated yet".into());
                }
                // The gizmo sits in the mod context's frame: over a sub-object selection, centred on
                // the selection (selection-2027's SelMirror mirrors about z 32.5, its selection's
                // middle, not the pivot).
                let center = gizmo.map_or([0.0; 3], |g| g.position);
                Ok(Stage::Modifier(Modifier::Mirror(Mirror { axes, center, offset, copy, context: self.mod_context(context) })))
            }
            class_ids::CAP_HOLES => Ok(Stage::Modifier(Modifier::CapHoles)),
            class_ids::BOOLEAN => self.read_boolean(modifier).map(Stage::Boolean),
            class_ids::CONFORM => self.read_conform(modifier).map(|(settings, targets)| Stage::Conform(settings, targets)),
            class_ids::PATH_DEFORM => self.read_path_deform(modifier).map(|m| Stage::Modifier(Modifier::PathDeform(Box::new(m)))),
            class_ids::ARRAY => self.read_array(modifier).map(|(array, spline)| Stage::Array(Box::new(array), spline)),
            class_ids::SPHERIFY => {
                let extent = self.fitted_box(context, "Spherify")?;
                Ok(Stage::Modifier(Modifier::Spherify { percent: self.param(modifier, "percent").map_or(100.0, |p| p.float()), extent }))
            }
            class_ids::STRETCH => {
                let moved = self.gizmo(modifier) != IDENTITY || self.reference(modifier, 1).and_then(|c| self.position_xyz(c)).is_some_and(|c| c != [0.0; 3]);
                if moved {
                    return Err("Stretch with its gizmo or centre moved is not evaluated yet".into());
                }
                let number = |name: &str| self.param(modifier, name).map_or(0.0, |p| p.float());
                Ok(Stage::Modifier(Modifier::Stretch {
                    stretch: number("Stretch"),
                    amplify: number("Amplify"),
                    axis: self.param(modifier, "axis").map_or(2, |p| p.int().clamp(0, 2) as usize),
                    limit: self.param(modifier, "limit").is_some_and(|p| p.int() != 0).then(|| (number("from"), number("to"))),
                    extent: self.fitted_box(context, "Stretch")?,
                }))
            }
            class_ids::RELAX => Ok(Stage::Modifier(Modifier::Relax {
                value: self.param(modifier, "value").map_or(0.5, |p| p.float()),
                iterations: self.param(modifier, "iterations").map_or(1, |p| p.int().max(0) as usize),
                boundary: self.param(modifier, "Boundary").is_some_and(|p| p.int() != 0),
            })),
            class_ids::MATERIAL => {
                Ok(Stage::Modifier(Modifier::Material { id: self.param(modifier, "materialID").map_or(0, |p| (p.int() - 1).max(0) as u16) }))
            }
            class_ids::NORMAL => {
                if self.param(modifier, "unify").is_some_and(|p| p.int() != 0) {
                    return Err("Normal's Unify is not built yet".into());
                }
                Ok(Stage::Modifier(Modifier::Normal { flip: self.param(modifier, "flip").is_some_and(|p| p.int() != 0) }))
            }
            class_ids::SMOOTH => Ok(Stage::Modifier(Modifier::AutoSmooth {
                auto: self.param(modifier, "autosmooth").is_some_and(|p| p.int() != 0),
                threshold: self.param(modifier, "threshold").map_or(30f32.to_radians(), |p| p.float()),
                groups: self.param(modifier, "smoothingBits").map_or(0, |p| p.int() as u32),
            })),
            class_ids::DELETE_MESH => Ok(Stage::Modifier(Modifier::DeleteMesh)),
            class_ids::VERTEX_WELD => Ok(Stage::Modifier(Modifier::VertexWeld { threshold: self.param(modifier, "threshold").map_or(0.001, |p| p.float()) })),
            class_ids::NOISE => {
                let number = |name: &str, default: f32| self.param(modifier, name).map_or(default, |p| p.float());
                if self.param(modifier, "animate").is_some_and(|p| p.int() != 0) {
                    return Err("an animated Noise is not evaluated yet: its phase moves through the lattice by a rule not worked out".into());
                }
                // Its strength is entry 8 of the block at reference 2, three floats (noise-2027).
                let block = self.reference(modifier, 2).and_then(|b| self.param_block(b)).unwrap_or_default();
                let strength = block.iter().find(|p| p.index == 8).and_then(|p| Some([p.f32_at(0)?, p.f32_at(1)?, p.f32_at(2)?])).unwrap_or([0.0; 3]);
                Ok(Stage::Modifier(Modifier::Noise(Noise {
                    seed: self.param(modifier, "seed").map_or(0, |p| p.int()),
                    scale: number("scale", 100.0).max(1e-4),
                    fractal: self.param(modifier, "fractal").is_some_and(|p| p.int() != 0),
                    roughness: number("roughness", 0.0),
                    iterations: number("iterations", 6.0),
                    strength,
                    center: self.reference(modifier, 1).and_then(|c| self.position_xyz(c)).unwrap_or([0.0; 3]),
                    gizmo: self.gizmo(modifier),
                })))
            }
            class_ids::CHAMFER => {
                let number = |name: &str, default: f32| self.param(modifier, name).map_or(default, |p| p.float());
                let on = |name: &str, default: bool| self.param(modifier, name).map_or(default, |p| p.int() != 0);
                let int = |name: &str, default: i32| self.param(modifier, name).map_or(default, |p| p.int());
                // Min Angle and Max Angle pick edges with Limit Effect on or off (measured in 3dsmaxbatch, 2026-12-13); Limit
                // Effect itself holds the amount back (`Chamfer::run_noted`).
                let angles = (
                    on("useminangle", true).then(|| number("minangle", 20.0).to_radians()),
                    on("usemaxangle", false).then(|| number("maxangle", 90.0).to_radians()),
                );
                let limit = (angles.0.is_some() || angles.1.is_some()).then_some(angles);
                let limit_effect = on("limiteffect", false);
                // "Selected Edges": what the Editable Poly holds selected, passed up or not.
                let edges = if int("selectionoption", 0) == 1 { Some(self.selected_edges(modifier)?) } else { None };
                // What would change the geometry is refused; what only changes smoothing or ids is said on the result.
                let mitering = int("miteringType", 1).clamp(0, 4) as usize;
                let segments = int("segments", 1).max(1) as usize;
                let refused = if on("addinset", false) {
                    Some("Inset")
                } else if mitering == 4 && segments > 1 {
                    Some("Tri past one segment")
                } else if number("depth", 0.5) < 0.0 {
                    Some("a negative depth")
                } else if int("selectionoption", 0) > 1 {
                    Some("its Selection option")
                } else if on("invert", false) {
                    Some("Invert")
                } else if (int("chamfertype", 0) != 0 && mitering != 4) || int("amountType", 0) != 0 || int("depthType", 0) != 0 {
                    // Tri mitering sets Chamfer Type 1 itself (chamfer-2027's M4 cases).
                    Some("its Chamfer, Amount or Depth Type")
                } else if number("radiusBias", 0.0).abs() > 1e-4 || on("useConstantOffset", false) || (number("miterEndBias", 0.5) - 0.5).abs() > 1e-4 {
                    Some("its Radius Bias, Constant Offset or Miter End Bias")
                } else {
                    None
                };
                if let Some(what) = refused {
                    return Err(format!("{what} on a Chamfer is not built yet"));
                }
                let unbuilt = (int("materialoption", 0) != 0 || int("smoothingoption", 0) != 0 || int("SmoothType", 0) != 0)
                    .then_some("its Material, Smoothing or Smooth Type option is not built: the polygons are Max's, their ids or smoothing are not");
                Ok(Stage::Modifier(Modifier::Chamfer(Chamfer {
                    poly_curve: false,
                    // An integer in the file (read as a float it was 7e-45 for 5, so every Set ID came out as 1: review, 2026-12-10).
                    material: on("setmaterial", false).then(|| int("materialID", 1).max(1) as u16 - 1),
                    unbuilt,
                    edges,
                    amount: number("amount", 1.0),
                    segments,
                    mitering,
                    depth: number("depth", 0.5),
                    open: on("openchamfer", false),
                    limit,
                    limit_effect,
                    smooth: on("smooth", true).then(|| number("smooththreshold", 30.0).to_radians()),
                    amounts: None,
                    smart: false,
                    kept: None,
                })))
            }
            class_ids::PUSH => {
                // ParamBlock2 at reference 0; entry 0 is the push value.
                let params = self.param_block(self.reference(modifier, 0).ok_or("no parameter block")?).ok_or("no parameter block")?;
                Ok(Stage::Modifier(Modifier::Push(Push { amount: float(&params, 0).unwrap_or(0.0) })))
            }
            class_ids::XFORM => {
                // Reference 0 is the gizmo (a Position/Rotation/Scale), 1 the centre (a Position
                // XYZ). Fitted on deformers-2027 (gizmo moved, turned 30° and scaled, centre moved):
                // a point p goes to (p + centre) · S · R + position, with the gizmo's values as stored.
                let gizmo = self.reference(modifier, 0).and_then(|r| self.transform(r)).ok_or("no gizmo")?;
                let center = self.reference(modifier, 1).and_then(|r| self.position_xyz(r)).unwrap_or([0.0; 3]);
                let mut m = prs_matrix(&gizmo);
                let moved = [0, 1, 2].map(|j| center[0] * m[0][j] + center[1] * m[1][j] + center[2] * m[2][j]);
                m[3] = [0, 1, 2].map(|j| m[3][j] + moved[j]);
                // In the mod context's frame (selection-2027's SelXform turns its selection about the
                // selection's middle).
                Ok(Stage::Modifier(Modifier::Xform(Xform { matrix: m, context: self.mod_context(context) })))
            }
            class_ids::FFD_2 | class_ids::FFD_3 | class_ids::FFD_4 => {
                let n = match entry.class_id {
                    class_ids::FFD_2 => 2,
                    class_ids::FFD_3 => 3,
                    _ => 4,
                };
                let lattice = self.reference(modifier, 0).and_then(|r| self.transform(r));
                if lattice.is_some_and(|t| t.position.iter().chain(&t.rotation).any(|v| v.abs() > 1e-6) || t.scale.iter().any(|s| (s - 1.0).abs() > 1e-6)) {
                    return Err("a moved lattice is not evaluated yet".into());
                }
                let points = self.ffd_points(modifier, n * n * n).ok_or("no control points")?;
                // ParamBlock2 at reference 1: entry 2 is "deform", 0 only inside the lattice.
                let all = self.reference(modifier, 1).and_then(|r| self.param_block(r)).is_some_and(|p| int(&p, 2).is_some_and(|d| d != 0));
                Ok(Stage::Modifier(Modifier::Ffd(Ffd { size: n, points, extent: None, all, context: self.mod_context(context) })))
            }
            // FFD(box) keeps its size in chunk `0x0300` (three u32s, x, y, z) and its points x fastest, but runs them
            // through a spline with Tension and Continuity (25 each by default) that moves vertices even with the lattice
            // unmoved (ffd-box-2027); not worked out.
            class_ids::FFD_BOX => Err("FFD(box) runs its points through a tension and continuity spline not worked out yet".into()),
            class_ids::SHELL => {
                let params = self.param_block(self.reference(modifier, 0).ok_or("no parameter block")?).ok_or("no parameter block")?;
                let (inner, outer) = (float(&params, 0).unwrap_or(0.0), float(&params, 1).unwrap_or(1.0));
                let segments = int(&params, 12).unwrap_or(1).clamp(1, 100) as usize;
                Ok(Stage::Modifier(Modifier::Shell(Shell { inner, outer, segments })))
            }
            // Unwrap UVW keeps its map in the local data: `0x0860` a count and 24 bytes a vertex (u, v, w, then three
            // it doesn't need), `0x0870` a count and per face its corner count n, n map vertices, three words,
            // then n mesh vertices. Its chunk `0x0260` is the channel, 0 for channel 1 (unwrap-2027).
            class_ids::UNWRAP => {
                let local = context.and_then(|c| c.child(0x2512)).ok_or("no local data")?;
                let data = |id: u16| local.child(id).and_then(|c| c.data(self.bytes()));
                let word = |d: &[u8], at: usize| d.get(at..at + 4).map(|w| u32::from_le_bytes(w.try_into().unwrap()));
                let points = data(0x0860).ok_or("no map vertices")?;
                let count = word(points, 0).ok_or("no map vertices")? as usize;
                let coords: Vec<[f32; 2]> = points
                    .get(4..4 + count.saturating_mul(24).min(points.len()))
                    .ok_or("short map vertices")?
                    .as_chunks::<24>()
                    .0
                    .iter()
                    .map(|p| [f32::from_le_bytes(p[..4].try_into().unwrap()), f32::from_le_bytes(p[4..8].try_into().unwrap())])
                    .collect();
                let records = data(0x0870).ok_or("no map faces")?;
                let total = word(records, 0).ok_or("no map faces")? as usize;
                // A face takes at least 16 bytes, however large the count says.
                let room = total.min(records.len() / 16);
                let (mut faces, mut vertices, mut at) = (Vec::with_capacity(room), Vec::with_capacity(room), 4);
                for _ in 0..total {
                    let n = word(records, at).ok_or("short map faces")? as usize;
                    let list = |from: usize| (0..n).map(|k| word(records, from + k * 4).ok_or("short map faces")).collect::<Result<Vec<u32>, &str>>();
                    faces.push(list(at + 4)?);
                    vertices.push(list(at + 4 + n * 4 + 12)?);
                    at += 4 + n * 8 + 12;
                }
                let stored = self.object(modifier).and_then(|c| c.child(0x0260)).and_then(|c| c.data(self.bytes())).and_then(|d| word(d, 0)).unwrap_or(0);
                Ok(Stage::Modifier(Modifier::Unwrap(Unwrap { channel: stored.max(1) as u16, coords, faces, vertices: Some(vertices) })))
            }
            // Ripple and Wave: the older ParamBlock at reference 2, 0 and 1 the amplitudes, 2 the wave length,
            // 3 the phase, 4 the decay; the centre at reference 1, as Twist's (waves-2027).
            class_ids::RIPPLE | class_ids::WAVE => {
                let params = self.param_block(self.reference(modifier, 2).ok_or("no parameter block")?).ok_or("no parameter block")?;
                Ok(Stage::Modifier(Modifier::Wave(Wave {
                    ripple: entry.class_id == class_ids::RIPPLE,
                    amplitude1: float(&params, 0).unwrap_or(0.0),
                    amplitude2: float(&params, 1).unwrap_or(0.0),
                    wavelength: float(&params, 2).unwrap_or(50.0),
                    phase: float(&params, 3).unwrap_or(0.0),
                    decay: float(&params, 4).unwrap_or(0.0),
                    center: self.reference(modifier, 1).and_then(|c| self.position_xyz(c)).unwrap_or([0.0; 3]),
                    extent: None,
                    gizmo: self.gizmo(modifier),
                    context: self.mod_context(context),
                })))
            }
            // Twist and Taper keep their values in the older ParamBlock at reference 2 and their
            // centre (a Position XYZ) at reference 1, as Bend does. Twist: 0 angle (degrees),
            // 1 bias, 2 axis, 3 limit on. Taper: 0 amount, 1 curve, 2 primary axis, 3 effect
            // axes (0 the first other axis, 1 the second, 2 both), 4 symmetry, 5 limit on.
            class_ids::TWIST | class_ids::TAPER => {
                let params = self.param_block(self.reference(modifier, 2).ok_or("no parameter block")?).ok_or("no parameter block")?;
                let center = self.reference(modifier, 1).and_then(|c| self.position_xyz(c)).unwrap_or([0.0; 3]);
                let gizmo = self.gizmo(modifier);
                let limited: u16 = if entry.class_id == class_ids::TWIST { 3 } else { 5 };
                let limit =
                    (int(&params, limited).unwrap_or(0) != 0).then(|| (float(&params, limited + 1).unwrap_or(0.0), float(&params, limited + 2).unwrap_or(0.0)));
                if entry.class_id == class_ids::TWIST {
                    let twist = Twist {
                        limit,
                        angle: float(&params, 0).ok_or("no angle")?.to_radians(),
                        bias: float(&params, 1).unwrap_or(0.0),
                        axis: int(&params, 2).unwrap_or(2).clamp(0, 2) as usize,
                        center,
                        extent: None,
                        gizmo,
                        context: self.mod_context(context),
                    };
                    Ok(Stage::Modifier(Modifier::Twist(twist)))
                } else {
                    let effect = match int(&params, 3).unwrap_or(2) {
                        0 => TaperEffect::First,
                        1 => TaperEffect::Second,
                        _ => TaperEffect::Both,
                    };
                    let taper = Taper {
                        limit,
                        amount: float(&params, 0).unwrap_or(0.0),
                        curve: float(&params, 1).unwrap_or(0.0),
                        axis: int(&params, 2).unwrap_or(2).clamp(0, 2) as usize,
                        effect,
                        symmetric: int(&params, 4).unwrap_or(0) != 0,
                        center,
                        extent: None,
                        gizmo,
                        context: self.mod_context(context),
                    };
                    Ok(Stage::Modifier(Modifier::Taper(taper)))
                }
            }
            class_ids::UVW_MAP => {
                let params = self.param_block(self.reference(modifier, 1).ok_or("no parameter block")?).ok_or("no parameter block")?;
                // A gizmo controller places the gizmo in object space. Max keeps it turned half
                // round Z from the mapping's own axes: a carton's box map, fitted by Max, has
                // its gizmo at the box's centre turned 180°, and maps exactly as the unplaced
                // default. Points are taken into the gizmo's space through its inverse, then turned
                // the half turn back; one Max animates is not rebuilt.
                let gizmo = match self.reference(modifier, 0) {
                    Some(controller) => match self.transform(controller).and_then(|t| invert(t.matrix())) {
                        // Object space into the context's frame first (identity unless applied
                        // over a sub-object selection).
                        Some(inverse) => {
                            Some(then(context.and_then(|c| self.context_frame(c)).unwrap_or(IDENTITY), inverse.map(|row| [-row[0], -row[1], row[2]])))
                        }
                        None => {
                            return Ok(Stage::Unchanged("geometry unchanged; its UVs are not rebuilt yet (a gizmo that is not a constant transform)".into()));
                        }
                    },
                    None => None,
                };
                // Entries 0 the mapping, 1 and 2 the U and V tiling, 9 length, 10 width, 11
                // height, 12 the axis (2, Z, by default).
                let mapping = match int(&params, 0).unwrap_or(0) {
                    0 => Mapping::Planar,
                    1 => Mapping::Cylindrical,
                    2 => Mapping::Spherical,
                    4 => Mapping::Box,
                    _ => return Ok(Stage::Unchanged("geometry unchanged; this mapping type is not built yet".into())),
                };
                if int(&params, 12).unwrap_or(2) != 2 {
                    return Ok(Stage::Unchanged("geometry unchanged; mapping along X or Y is not built yet".into()));
                }
                let size = [float(&params, 10).unwrap_or(1.0), float(&params, 9).unwrap_or(1.0), float(&params, 11).unwrap_or(1.0)];
                let tile = [float(&params, 1).unwrap_or(1.0), float(&params, 2).unwrap_or(1.0)];
                // Entry 13 is the map channel it writes (1 by default).
                let channel = int(&params, 13).unwrap_or(1).clamp(1, 99) as u16;
                Ok(Stage::Modifier(Modifier::UvwMap(UvwMap { mapping, size: Some(size), tile, channel, gizmo })))
            }
            _ => Err("not evaluated yet".into()),
        }
    }
}

/// A Position/Rotation/Scale's matrix: rows for x, y and z (Euler XYZ, then scaled), then the
/// position, for a point as a row vector.
fn prs_matrix(t: &crate::scene::Transform) -> [[f32; 3]; 4] {
    let [rx, ry, rz] = t.rotation;
    let (sx, cx, sy, cy, sz, cz) = (rx.sin(), rx.cos(), ry.sin(), ry.cos(), rz.sin(), rz.cos());
    let x = [[1.0, 0.0, 0.0], [0.0, cx, sx], [0.0, -sx, cx]];
    let y = [[cy, 0.0, -sy], [0.0, 1.0, 0.0], [sy, 0.0, cy]];
    let z = [[cz, sz, 0.0], [-sz, cz, 0.0], [0.0, 0.0, 1.0]];
    let mul = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum::<f32>()));
    let r = mul(mul(x, y), z);
    [r[0].map(|v| v * t.scale[0]), r[1].map(|v| v * t.scale[1]), r[2].map(|v| v * t.scale[2]), t.position]
}

impl Scene {
    /// The gizmo of a modifier built as Bend, Twist and Taper are (Max's SimpleMod): a
    /// Position/Rotation/Scale at reference 0 placing it in object space, as XForm's is read.
    fn gizmo(&self, modifier: usize) -> [[f32; 3]; 4] {
        self.reference(modifier, 0).and_then(|r| self.transform(r)).map_or(IDENTITY, |g| prs_matrix(&g))
    }

    /// An FFD's control points, in lattice units, x slowest and z fastest: `0x0200` holds them
    /// (`count` points of three `f32`s; a real FFD 4x4x4 keeps its moved points there), and a point
    /// that was animated has a Bezier Point3 in the controller container at reference 2 instead,
    /// whose value (`0x7127` → `0x2501`) wins.
    fn ffd_points(&self, modifier: usize, count: usize) -> Option<Vec<[f32; 3]>> {
        let data = self.object(modifier)?.child(0x0200)?.data(self.bytes())?;
        let mut points: Vec<[f32; 3]> =
            data.as_chunks::<12>().0.iter().map(|b| [0, 1, 2].map(|k| f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap()))).collect();
        if points.len() != count {
            return None;
        }
        if let Some(container) = self.reference(modifier, 2) {
            for (k, point) in points.iter_mut().enumerate() {
                let value = self
                    .reference(container, k as u32)
                    .and_then(|c| {
                        let o = self.object(c)?;
                        o.child(0x7127).and_then(|v| v.child(0x2501)).or_else(|| o.child(0x2501))?.data(self.bytes())
                    })
                    .filter(|d| d.len() >= 12);
                if let Some(d) = value {
                    *point = [0, 1, 2].map(|j| f32::from_le_bytes(d[j * 4..j * 4 + 4].try_into().unwrap()));
                }
            }
        }
        Some(points)
    }
}

/// A string entry: its length in bytes, then UTF-16.
fn string_of(value: &[u8]) -> Option<String> {
    let length = u32::from_le_bytes(value.get(..4)?.try_into().ok()?);
    if length == u32::MAX || length == 0 {
        return None;
    }
    let units: Vec<u16> = value.get(4..4 + length as usize)?.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|&u| u != 0).collect();
    String::from_utf16(&units).ok()
}

fn float(params: &[Param], index: u16) -> Option<f32> {
    params.iter().find(|p| p.index == index).map(Param::float)
}

fn int(params: &[Param], index: u16) -> Option<i32> {
    params.iter().find(|p| p.index == index).map(Param::int)
}
