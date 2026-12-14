//! WebAssembly bindings for `open-formats-geometry`: run modifiers on a polygon mesh (built from
//! three.js's triangles, or a `.max` stack's base handed over as bytes) and get back what a
//! renderer draws. `packages/three-modifiers` wraps it.

mod noise;
mod sdf;

use open_formats_geometry::poly::Poly;
use open_formats_geometry::selection::SubSelection;
use open_formats_geometry::shapes::Shape;
use open_formats_geometry::stack::{ShapeStep, apply_shape_step, apply_step};
use open_formats_geometry::{MapChannel, Mesh, RenderBuffers, Shading};
use serde_json::Value;
use wasm_bindgen::prelude::*;

/// What a renderer draws: positions (x y z), normals, UVs (u v; empty without), further map
/// channels, triangles sorted by material id and their runs, and polygon borders (pairs).
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(message: &str);
}

/// The last panic, as its message and place ("no entry found for key, chamfer.rs:755"), until [`take_panic`] reads it.
static LAST_PANIC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Runs when the module loads: a panic is reported to the console with its message and place,
/// rather than reaching JavaScript as a bare "unreachable", and kept for [`take_panic`]. The instance should still be
/// dropped after one: Rust state may be left half-changed.
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| {
        console_error(&format!("open-formats panicked: {info}"));
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic".into());
        let place = info.location().map(|l| format!(", {}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or(l.file()), l.line())).unwrap_or_default();
        if let Ok(mut last) = LAST_PANIC.lock() {
            *last = Some(format!("{message}{place}"));
        }
    }));
}

/// The last panic's message and place, once (cleared on reading): what a call that trapped with "unreachable" died of
/// (2026-12-13: a Chamfer's panic reached its panel as "unreachable", the message only in the console).
#[wasm_bindgen(js_name = takePanic)]
pub fn take_panic() -> Option<String> {
    LAST_PANIC.lock().ok().and_then(|mut last| last.take())
}

#[wasm_bindgen]
pub struct Evaluated {
    positions: Vec<f32>,
    normals: Vec<f32>,
    uvs: Vec<f32>,
    channel_numbers: Vec<u32>,
    channel_uvs: Vec<f32>,
    triangles: Vec<u32>,
    edges: Vec<u32>,
    groups: Vec<u32>,
    polygons: usize,
}

impl Evaluated {
    fn new(buffers: RenderBuffers, polygons: usize) -> Self {
        Evaluated {
            positions: buffers.positions,
            normals: buffers.normals,
            uvs: buffers.uvs.unwrap_or_default(),
            channel_numbers: buffers.channels.iter().map(|(n, _)| u32::from(*n)).collect(),
            channel_uvs: buffers.channels.into_iter().flat_map(|(_, uvs)| uvs).collect(),
            triangles: buffers.triangles,
            edges: buffers.edges,
            groups: buffers.groups.into_iter().flatten().collect(),
            polygons,
        }
    }
}

#[wasm_bindgen]
impl Evaluated {
    #[wasm_bindgen(getter)]
    pub fn positions(&self) -> Vec<f32> {
        self.positions.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn normals(&self) -> Vec<f32> {
        self.normals.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn uvs(&self) -> Vec<f32> {
        self.uvs.clone()
    }
    /// The map channels from 2 up, in order.
    #[wasm_bindgen(getter)]
    pub fn channel_numbers(&self) -> Vec<u32> {
        self.channel_numbers.clone()
    }
    /// Their u v per vertex, one channel after another.
    #[wasm_bindgen(getter)]
    pub fn channel_uvs(&self) -> Vec<f32> {
        self.channel_uvs.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn triangles(&self) -> Vec<u32> {
        self.triangles.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn edges(&self) -> Vec<u32> {
        self.edges.clone()
    }
    /// Runs of `triangles` by material id: first index, index count, material id, repeated.
    #[wasm_bindgen(getter)]
    pub fn groups(&self) -> Vec<u32> {
        self.groups.clone()
    }
    /// How many polygons the result has, before triangulation.
    #[wasm_bindgen(getter)]
    pub fn polygons(&self) -> usize {
        self.polygons
    }
}

/// A polygon mesh held in WebAssembly memory, one level of a modifier stack. Applying a modifier
/// makes a new one and leaves this one as it was, so an editor can keep every level and run the
/// stack again from the one that changed.
#[wasm_bindgen]
pub struct PolyMesh {
    mesh: Mesh,
    /// Max's numbering of the edges, which Editable Poly's edge selections count; empty until an
    /// edit needs it, then walked from the polygons.
    edges: Vec<[u32; 2]>,
    note: Option<String>,
    /// Shaded by smoothing groups, as 3ds Max shades it (a polygon in none is flat), rather than by
    /// angle: true for a mesh from a `.max` file.
    groups: bool,
    /// The sub-object selection passed up from this level, if any.
    selection: Option<SubSelection>,
    /// While the level is still a shape, the shape: a mesh only when it renders as tubes.
    shape: Option<Shape>,
}

#[wasm_bindgen]
impl PolyMesh {
    /// A triangle mesh as three.js has it; `uvs` and `indices` may be empty. Coplanar triangle
    /// pairs are taken as the quads they were made from, and vertices at the same position are
    /// joined, so subdivision sees one surface.
    #[wasm_bindgen(js_name = fromTriangles)]
    pub fn from_triangles(positions: &[f32], uvs: &[f32], indices: &[u32]) -> Result<PolyMesh, JsError> {
        Self::from_marked_triangles(positions, uvs, indices, &[], &[]).map(|(mesh, _)| mesh)
    }

    /// As [`Self::from_triangles`], with more per-vertex values carried as map channels (as `evaluate` takes them).
    #[wasm_bindgen(js_name = fromTrianglesCarrying)]
    pub fn from_triangles_carrying(positions: &[f32], uvs: &[f32], indices: &[u32], carried_numbers: &[u32], carried: &[f32]) -> Result<PolyMesh, JsError> {
        let channels = carried_channels(positions.len() / 3, carried_numbers, carried);
        Self::from_marked_triangles(positions, uvs, indices, &[], &channels).map(|(mesh, _)| mesh)
    }

    /// As [`Self::from_triangles`], with a mark per triangle (each polygon's mark comes back) and more per-vertex map
    /// channels, two numbers a vertex each, by number.
    fn from_marked_triangles(
        positions: &[f32],
        uvs: &[f32],
        indices: &[u32],
        marks: &[bool],
        channels: &[(u16, Vec<[f32; 2]>)],
    ) -> Result<(PolyMesh, Vec<bool>), JsError> {
        let points: Vec<[f32; 3]> = positions.as_chunks::<3>().0.to_vec();
        let triangles: Vec<[u32; 3]> = if indices.is_empty() {
            (0..points.len() as u32 / 3).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect()
        } else {
            indices.as_chunks::<3>().0.to_vec()
        };
        if triangles.iter().flatten().any(|&i| i as usize >= points.len()) {
            return Err(JsError::new("an index points past the last vertex"));
        }
        // Two triangles are one quad only where their shared corners are alike in everything they carry: a pair split
        // at a UV seam or a colour edge stays two triangles, or one side's values there would be lost.
        let uv_of = |i: u32| (uvs.len() == points.len() * 2).then(|| [uvs[i as usize * 2], uvs[i as usize * 2 + 1]]);
        let alike = |i: u32, j: u32| {
            i == j || (points[i as usize] == points[j as usize] && uv_of(i) == uv_of(j) && channels.iter().all(|(_, c)| c.get(i as usize) == c.get(j as usize)))
        };
        let (polygons, picked) = quads_from_marked_pairs(&points, &triangles, marks, alike);
        let mut mesh = Mesh::new(points, polygons);
        if uvs.len() == mesh.positions.len() * 2 {
            mesh.uvs = Some(MapChannel { coords: uvs.as_chunks::<2>().0.to_vec(), faces: mesh.polygons.clone() });
        }
        for (number, coords) in channels {
            if coords.len() == mesh.positions.len() {
                mesh.channels.push((*number, MapChannel { coords: coords.clone(), faces: mesh.polygons.clone() }));
            }
        }
        // Seams three.js leaves open by a rounding error are closed: a millionth of the shape's size.
        let (low, high) = mesh.bounds();
        let size = (0..3).map(|k| high[k] - low[k]).fold(0.0f32, f32::max);
        mesh.weld_within(size * 1e-6);
        Ok((PolyMesh { mesh, edges: Vec::new(), note: None, groups: false, selection: None, shape: None }, picked))
    }

    /// A mesh handed over whole as bytes (a `.max` stack's base, from `packages/max`, or what
    /// [`to_bytes`](Self::to_bytes) wrote), with its edge numbering when the bytes carry one.
    #[wasm_bindgen(js_name = fromBytes)]
    pub fn from_bytes(bytes: &[u8]) -> Result<PolyMesh, JsError> {
        let poly = Poly::from_bytes(bytes).map_err(|e| JsError::new(&e))?;
        Ok(PolyMesh { mesh: poly.mesh, edges: poly.edges, note: None, groups: true, selection: None, shape: None })
    }

    /// A 3ds Max primitive built as Max builds it, from settings as JSON (`{ "type": "box",
    /// "length": 25, … }`; see `Primitive::from_json`). Shaded by its smoothing groups, as Max
    /// shades it.
    pub fn primitive(settings: &str) -> Result<PolyMesh, JsError> {
        let value: serde_json::Value = serde_json::from_str(settings)?;
        let primitive = open_formats_geometry::primitives::Primitive::from_json(&value).map_err(|e| JsError::new(&e))?;
        let mesh = primitive.build();
        let edges = primitive.edges(&mesh.polygons);
        Ok(PolyMesh { mesh, edges, note: None, groups: true, selection: None, shape: None })
    }

    /// A level that is a shape, from its splines as JSON (`Shape::from_json`).
    #[wasm_bindgen(js_name = fromShape)]
    pub fn from_shape(shape: &str) -> Result<PolyMesh, JsError> {
        let value: Value = serde_json::from_str(shape)?;
        let shape = Shape::from_json(&value).map_err(|e| JsError::new(&e))?;
        Ok(PolyMesh::of_shape(shape, None))
    }

    /// This level's shape as JSON, while it is still one.
    #[wasm_bindgen(js_name = shapeJson)]
    pub fn shape_json(&self) -> Option<String> {
        self.shape.as_ref().map(|s| s.to_json().to_string())
    }

    /// Edit Poly's Create Shape from Selection: edges as a shape (JSON), one spline per chain, a loop closed. `pairs`:
    /// vertex pairs, flat (`a0 b0 a1 b1 …`); none takes the edges this level passes up (a Boolean's seam with
    /// `selectSeam`). `smooth`: Max's Smooth knots, else Linear.
    #[wasm_bindgen(js_name = shapeFromEdges)]
    pub fn shape_from_edges(&self, pairs: &[u32], smooth: bool) -> Result<String, JsError> {
        use open_formats_geometry::selection::SubLevel;
        let edges: Vec<[u32; 2]> = if pairs.is_empty() {
            let poly = self.poly();
            match &self.selection {
                Some(s) if matches!(s.level, SubLevel::Edge | SubLevel::Border) => {
                    s.indices.iter().filter_map(|&e| poly.edges.get(e as usize).copied()).collect()
                }
                _ => return Err(JsError::new("no edges given, and no edge selection passed up here")),
            }
        } else {
            pairs.as_chunks::<2>().0.to_vec()
        };
        let shape = open_formats_geometry::shapes::from_edges::shape_from_edges(&self.mesh, &edges, smooth);
        Ok(shape.to_json().to_string())
    }

    /// This level's shape as line segments, pairs of points (x y z), stepped: what a viewport draws.
    #[wasm_bindgen(js_name = shapeLines)]
    pub fn shape_lines(&self) -> Vec<f32> {
        self.shape.as_ref().map(shape_segments).unwrap_or_default()
    }

    /// The mesh as bytes, with its edges in Max's numbering.
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> Vec<u8> {
        self.poly().to_bytes()
    }

    /// The edges in Max's numbering, as pairs of vertices: what Editable Poly's edge selections
    /// count. Each edit appends the edges it makes and drops the ones it removes, as Max does.
    pub fn edges(&self) -> Vec<u32> {
        self.poly().edges.into_iter().flatten().collect()
    }

    /// A new mesh: this one with one Editable Poly operation applied, given as JSON (`{ "op":
    /// "extrude", "level": "polygon", "selection": [4, 5], "type": "group", "height": 5 }`;
    /// [`poly_operations`] lists them). This one is left as it was.
    pub fn edit(&self, request: &str) -> Result<PolyEdit, JsError> {
        let value: Value = serde_json::from_str(request).map_err(|e| JsError::new(&format!("request: {e}")))?;
        let mut poly = self.poly();
        let edited = poly.edit(&value).map_err(|e| JsError::new(&e))?;
        let mesh = PolyMesh { mesh: poly.mesh, edges: poly.edges, note: None, groups: self.groups, selection: None, shape: None };
        Ok(PolyEdit {
            mesh: Some(mesh),
            level: edited.level,
            selection: edited.selection,
            checked: edited.checked,
            detached: edited.detached.map(|p| p.to_bytes()),
        })
    }

    fn poly(&self) -> Poly {
        if self.edges.is_empty() { Poly::new(self.mesh.clone()) } else { Poly::with_edges(self.mesh.clone(), self.edges.clone()) }
    }

    /// A new mesh: this one with `modifier` (JSON, as `packages/three-modifiers` types it) applied.
    pub fn apply(&self, modifier: &str) -> Result<PolyMesh, JsError> {
        let value: Value = serde_json::from_str(modifier).map_err(|e| JsError::new(&format!("modifier: {e}")))?;
        if let Some(shape) = &self.shape {
            return Ok(match apply_shape_step(shape, &value).map_err(|e| JsError::new(&e))? {
                ShapeStep::Shape(next) => PolyMesh::of_shape(next, None),
                ShapeStep::Mesh(step) => {
                    PolyMesh { mesh: step.poly.mesh, edges: step.poly.edges, note: step.note, groups: true, selection: step.selection, shape: None }
                }
            });
        }
        // The selection from below and the edge numbering pass up as `apply_step` decides: kept by
        // a modifier that leaves the polygons alone, replaced by an Edit Poly or a Poly Select.
        let step = apply_step(&self.poly(), self.selection.as_ref(), &value).map_err(|e| JsError::new(&e))?;
        Ok(PolyMesh { mesh: step.poly.mesh, edges: step.poly.edges, note: step.note, groups: self.groups, selection: step.selection, shape: None })
    }

    /// A new mesh: this one laid onto `targets` by a Conform modifier (`settings` its JSON); `before`, the same
    /// objects as they stood earlier, for Rigid. Each set is placed by its matrix (16 numbers taking it into this
    /// mesh's space; empty for none), so one set made ready serves however its object moves. A selection from
    /// below moves each point by its weight, and passes up unless Facing or Step changed the polygons. The note
    /// counts the points that met nothing.
    #[wasm_bindgen(js_name = conformed)]
    pub fn conformed(
        &self,
        settings: &str,
        targets: &ConformTargets,
        targets_matrix: &[f32],
        before: &ConformTargets,
        before_matrix: &[f32],
    ) -> Result<PolyMesh, JsError> {
        use open_formats_geometry::modifier::conform::Placed;
        use open_formats_geometry::modifier::conform::{ConformSettings, SPEC, conform_on};
        let placing = |m: &[f32]| -> Option<[f32; 16]> { m.try_into().ok() };
        use open_formats_geometry::modifier::params::Settings;
        let value: Value = serde_json::from_str(settings).map_err(|e| JsError::new(&format!("conform: {e}")))?;
        let settings = ConformSettings::from_json(&Settings { value: &value, spec: &SPEC });
        let mut mesh = self.mesh.clone();
        let weights = self.selection.as_ref().map(|s| s.weights.as_slice());
        let missed = match targets.surface() {
            Some(surface) => conform_on(
                &mut mesh,
                Placed { surface, matrix: placing(targets_matrix) },
                before.surface().map(|s| Placed { surface: s, matrix: placing(before_matrix) }),
                weights,
                &settings,
            ),
            None => mesh.positions.len(),
        };
        let same = mesh.polygons == self.mesh.polygons;
        let note = (missed > 0).then(|| format!("{missed} of {} points met no target and stayed", mesh.positions.len()));
        let (edges, selection) = if same { (self.edges.clone(), self.selection.clone()) } else { (Vec::new(), None) };
        Ok(PolyMesh { mesh, edges, note, groups: self.groups, selection, shape: None })
    }

    /// The same mesh, as a level of its own, with `note` as its note.
    pub fn copy(&self, note: Option<String>) -> PolyMesh {
        PolyMesh { mesh: self.mesh.clone(), edges: self.edges.clone(), note, groups: self.groups, selection: self.selection.clone(), shape: self.shape.clone() }
    }

    /// A new mesh: this one with one operand of a Boolean modifier applied. `operation` is
    /// `union`, `subtract`, `intersect` or `attach`; `matrix` (16 numbers, column by column, as
    /// three.js keeps `elements`) takes the operand into this mesh's object space. Both must be
    /// closed surfaces, except to attach. The result is numbered anew; a sub-object selection from
    /// below does not pass it.
    #[wasm_bindgen(js_name = withOperand)]
    pub fn with_operand(&self, operation: &str, operand: &PolyMesh, matrix: &[f32]) -> Result<PolyMesh, JsError> {
        use open_formats_geometry::boolean;
        let operation = boolean::OperandOperation::from_name(operation).map_err(|e| JsError::new(&e))?;
        let placed = boolean::placed(&operand.mesh, matrix).map_err(|e| JsError::new(&e))?;
        let poly = boolean::with_operand(&self.poly(), &placed, operation).map_err(|e| JsError::new(&e))?;
        let note = self.selection.as_ref().map(|_| "the sub-object selection does not pass through it".to_string());
        Ok(PolyMesh { mesh: poly.mesh, edges: poly.edges, note, groups: self.groups, selection: None, shape: None })
    }

    /// [`with_operand`](Self::with_operand) as a Boolean modifier runs it for an editor: the result passes up the seam
    /// (the edges where the operands' surfaces meet) as an edge selection, for a Chamfer above to take, as Max's
    /// Boolean does. `carry`: this mesh is the previous operand's result, and its selection the seam so far (false for
    /// the first operand: a selection from below is not part of the seam). `clean` joins each input polygon's pieces
    /// again and dissolves points on straight runs, as Blender's exact Boolean does before a Bevel.
    #[wasm_bindgen(js_name = withOperandSeam)]
    pub fn with_operand_seam(&self, operation: &str, operand: &PolyMesh, matrix: &[f32], clean: bool, carry: bool) -> Result<PolyMesh, JsError> {
        use open_formats_geometry::boolean;
        use open_formats_geometry::selection::SubLevel;
        let operation = boolean::OperandOperation::from_name(operation).map_err(|e| JsError::new(&e))?;
        let placed = boolean::placed(&operand.mesh, matrix).map_err(|e| JsError::new(&e))?;
        let poly = self.poly();
        // The seam so far, as segments: the previous result's edge selection.
        let seam: Vec<boolean::SeamSegment> = match (&self.selection, carry) {
            (Some(s), true) if s.level == SubLevel::Edge => {
                let edges = if poly.edges.is_empty() { Poly::new(poly.mesh.clone()).edges } else { poly.edges.clone() };
                s.indices
                    .iter()
                    .filter_map(|&e| edges.get(e as usize))
                    .map(|&[a, b]| [self.mesh.positions[a as usize], self.mesh.positions[b as usize]])
                    .collect()
            }
            _ => Vec::new(),
        };
        let (result, pairs, _) = boolean::with_operand_seam(&poly, &placed, operation, clean, &seam).map_err(|e| JsError::new(&e))?;
        let index: std::collections::HashMap<(u32, u32), u32> = result.edges.iter().enumerate().map(|(i, &[a, b])| ((a.min(b), a.max(b)), i as u32)).collect();
        let picked: Vec<u32> = pairs.iter().filter_map(|&[a, b]| index.get(&(a.min(b), a.max(b))).copied()).collect();
        let selection = Some(SubSelection::new(&result, SubLevel::Edge, &picked, None));
        let note = (!carry && self.selection.is_some()).then(|| "the sub-object selection from below does not pass through it".to_string());
        Ok(PolyMesh { mesh: result.mesh, edges: result.edges, note, groups: self.groups, selection, shape: None })
    }

    /// Sets the sub-object selection this mesh passes up (a stack's base, an Editable Poly's own
    /// picks), as JSON: `{ level, vertex?, edge?, polygon?, soft? }`; `null` or no level for none.
    #[wasm_bindgen(js_name = setSelection)]
    pub fn set_selection(&mut self, spec: &str) -> Result<(), JsError> {
        let value: Value = serde_json::from_str(spec).map_err(|e| JsError::new(&format!("selection: {e}")))?;
        let poly = self.poly();
        self.selection = SubSelection::from_json(&poly, &value).map_err(|e| JsError::new(&e))?;
        Ok(())
    }

    /// The level of the selection this mesh passes up, or `undefined` at object level.
    #[wasm_bindgen(js_name = selectionLevel)]
    pub fn selection_level(&self) -> Option<String> {
        self.selection.as_ref().map(|s| s.level.name().to_string())
    }

    /// What it picks at its level (border: the whole borders' edges; element: the whole elements'
    /// polygons).
    #[wasm_bindgen(js_name = selectionIndices)]
    pub fn selection_indices(&self) -> Vec<u32> {
        self.selection.as_ref().map(|s| s.indices.clone()).unwrap_or_default()
    }

    /// Its weight per vertex: 1 where picked, soft selection's falloff around, 0 elsewhere.
    #[wasm_bindgen(js_name = selectionWeights)]
    pub fn selection_weights(&self) -> Vec<f32> {
        self.selection.as_ref().map(|s| s.weights.clone()).unwrap_or_default()
    }

    /// The mod context 3ds Max gives a modifier added on top of this mesh, as JSON
    /// (`{ "frame": [x, y, z, move], "box": [min, max] | null }`): centred on the selection it
    /// passes up, or the whole mesh's box when it passes none.
    #[wasm_bindgen(js_name = modContext)]
    pub fn mod_context(&self) -> String {
        let c = open_formats_geometry::modifier::ModContext::added_over(&self.mesh, self.selection.as_ref());
        serde_json::json!({ "frame": c.frame, "box": c.bounds.map(|(min, max)| [min, max]) }).to_string()
    }

    /// What the modifier that made this mesh is known to do differently from 3ds Max, if anything.
    #[wasm_bindgen(getter)]
    pub fn note(&self) -> Option<String> {
        self.note.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn polygons(&self) -> usize {
        self.mesh.polygons.len()
    }

    #[wasm_bindgen(getter)]
    pub fn vertices(&self) -> usize {
        self.mesh.positions.len()
    }

    /// What a renderer draws. A mesh from a `.max` file is shaded by its smoothing groups, as Max
    /// shades it; one from triangles, smoothly across edges whose faces meet at less than
    /// `smoothing` degrees.
    pub fn buffers(&self, smoothing: f32) -> Evaluated {
        let shading = if self.groups { Shading::SmoothingGroups } else { Shading::Angle(smoothing.to_radians()) };
        Evaluated::new(self.mesh.render_buffers_with(shading), self.mesh.polygons.len())
    }
}

impl PolyMesh {
    /// A level holding a shape: its tubes when it renders, else no mesh.
    fn of_shape(shape: Shape, note: Option<String>) -> PolyMesh {
        let mesh = match shape.render {
            Some(r) => open_formats_geometry::shapes::tube(&shape.splines, shape.interpolation, r.thickness, r.sides, r.angle),
            None => Mesh::new(Vec::new(), Vec::new()),
        };
        PolyMesh { mesh, edges: Vec::new(), note, groups: true, selection: None, shape: Some(shape) }
    }
}

fn shape_segments(shape: &Shape) -> Vec<f32> {
    let mut out = Vec::new();
    for spline in &shape.splines {
        let points = spline.points(shape.interpolation);
        let count = points.len();
        let edges = if spline.closed { count } else { count.saturating_sub(1) };
        for k in 0..edges {
            out.extend_from_slice(&points[k]);
            out.extend_from_slice(&points[(k + 1) % count]);
        }
    }
    out
}

/// A parametric shape's splines as JSON, from its settings as JSON (`{ "type": "star", … }`).
#[wasm_bindgen(js_name = shapeFromSettings)]
pub fn shape_from_settings(settings: &str) -> Result<String, JsError> {
    let value: Value = serde_json::from_str(settings)?;
    Ok(Shape::parametric(&value).map_err(|e| JsError::new(&e))?.to_json().to_string())
}

/// One Editable Spline operation on a shape given as JSON. Returns JSON:
/// `{ shape, boolean?, note?, detached? }`. The shape given is left as it was.
#[wasm_bindgen(js_name = editSpline)]
pub fn edit_spline(shape: &str, request: &str) -> Result<String, JsError> {
    let shape: Value = serde_json::from_str(shape)?;
    let request: Value = serde_json::from_str(request).map_err(|e| JsError::new(&format!("request: {e}")))?;
    let mut shape = Shape::from_json(&shape).map_err(|e| JsError::new(&e))?;
    let edited = shape.edit(&request).map_err(|e| JsError::new(&e))?;
    let mut out = serde_json::json!({ "shape": shape.to_json() });
    if let Some(used) = edited.boolean {
        out["boolean"] = Value::from(used);
    }
    if let Some(note) = edited.note {
        out["note"] = Value::from(note);
    }
    if let Some(gone) = edited.detached {
        out["detached"] = gone.to_json();
    }
    Ok(out.to_string())
}

/// Where each point (x, y, z in turn) lands on a target surface (its positions, and its triangles' corners three at a
/// time; none for a triangle soup): along `along` when it has three numbers, else at the nearest point, within `reach`.
/// Ten numbers a point: the triangle, its three corner weights, the landing point, the surface's normal facing where
/// the point came from; the triangle is -1 where it lands nowhere.
#[wasm_bindgen]
pub struct ConformSurface(open_formats_geometry::conform::Surface);

#[wasm_bindgen]
impl ConformSurface {
    /// A target surface ready for `landings`: its positions, and its triangles' corners three at a time (none for a
    /// triangle soup). Built once, used for as many pieces as lie on it.
    #[wasm_bindgen(constructor)]
    pub fn new(target: &[f32], indices: &[u32]) -> ConformSurface {
        Self::surface(target, indices, open_formats_geometry::conform::Split::Median)
    }

    /// As `new`, its tree split by surface area: two to three times as long to build, up to twice as fast to search
    /// on an uneven scene; worth it for a target many points land on.
    #[wasm_bindgen(js_name = withSah)]
    pub fn with_sah(target: &[f32], indices: &[u32]) -> ConformSurface {
        Self::surface(target, indices, open_formats_geometry::conform::Split::Sah)
    }

    /// As [`conform_landings`], on this surface.
    pub fn landings(&self, points: &[f32], along: &[f32], reach: f32) -> Vec<f32> {
        landings_on(&self.0, points, along, reach)
    }
}

impl ConformSurface {
    fn surface(target: &[f32], indices: &[u32], split: open_formats_geometry::conform::Split) -> ConformSurface {
        let positions: Vec<[f32; 3]> = target.as_chunks::<3>().0.to_vec();
        let triangles: Vec<[u32; 3]> = if indices.is_empty() {
            (0..positions.len() as u32 / 3).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect()
        } else {
            indices.as_chunks::<3>().0.to_vec()
        };
        ConformSurface(open_formats_geometry::conform::Surface::with_split(positions, triangles, split))
    }
}

#[wasm_bindgen(js_name = conformLandings)]
pub fn conform_landings(points: &[f32], target: &[f32], indices: &[u32], along: &[f32], reach: f32) -> Vec<f32> {
    // Built for this one call: the tree quicker to build.
    landings_on(&ConformSurface::surface(target, indices, open_formats_geometry::conform::Split::Median).0, points, along, reach)
}

fn landings_on(surface: &open_formats_geometry::conform::Surface, points: &[f32], along: &[f32], reach: f32) -> Vec<f32> {
    use open_formats_geometry::conform::land;
    let direction = (along.len() == 3).then(|| [along[0], along[1], along[2]]);
    let landed = land(points.as_chunks::<3>().0, surface, direction, reach);
    let mut out = Vec::with_capacity(landed.len() * 10);
    for landing in landed {
        match landing {
            Some(l) => {
                out.push(l.triangle as f32);
                out.extend(l.weights);
                out.extend(l.point);
                out.extend(l.normal);
            }
            None => out.extend([-1.0; 10]),
        }
    }
    out
}

/// A shape's splines stepped into points, as JSON: `[{ closed, points: [x, y, z, …] }]`.
#[wasm_bindgen(js_name = shapePoints)]
pub fn shape_points(shape: &str) -> Result<String, JsError> {
    let value: Value = serde_json::from_str(shape)?;
    let shape = Shape::from_json(&value).map_err(|e| JsError::new(&e))?;
    let list: Vec<Value> = shape
        .splines
        .iter()
        .map(|s| serde_json::json!({ "closed": s.closed, "points": s.points(shape.interpolation).into_iter().flatten().collect::<Vec<f32>>() }))
        .collect();
    Ok(Value::Array(list).to_string())
}

/// What [`PolyMesh::edit`] made: the new mesh, the level the operation worked at and what is
/// selected there (usually what Max leaves selected: the polygons an Extrude made, the edges a
/// Cap closed), and whether the operation is checked against 3ds Max's own result.
#[wasm_bindgen]
pub struct PolyEdit {
    mesh: Option<PolyMesh>,
    level: String,
    selection: Vec<u32>,
    checked: bool,
    detached: Option<Vec<u8>>,
}

#[wasm_bindgen]
impl PolyEdit {
    /// The new mesh; taken once.
    #[wasm_bindgen(js_name = takeMesh)]
    pub fn take_mesh(&mut self) -> Option<PolyMesh> {
        self.mesh.take()
    }
    #[wasm_bindgen(getter)]
    pub fn level(&self) -> String {
        self.level.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn selection(&self) -> Vec<u32> {
        self.selection.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn checked(&self) -> bool {
        self.checked
    }
    /// What Detach took away, as mesh bytes with its edges; empty for every other operation.
    #[wasm_bindgen(getter)]
    pub fn detached(&self) -> Vec<u8> {
        self.detached.clone().unwrap_or_default()
    }
}

/// The Editable Poly operations [`PolyMesh::edit`] takes, as JSON: `[{ "op": "extrude",
/// "levels": ["polygon"], "checked": true }, …]`.
#[wasm_bindgen(js_name = polyOperations)]
pub fn poly_operations() -> String {
    let list: Vec<Value> = open_formats_geometry::poly::OPERATIONS
        .iter()
        .map(|(op, levels, checked)| serde_json::json!({ "op": op, "levels": levels, "checked": checked }))
        .collect();
    Value::Array(list).to_string()
}

/// Carried per-vertex values as map channels: `numbers` names each, `values` has two numbers a vertex for each in turn.
fn carried_channels(vertices: usize, numbers: &[u32], values: &[f32]) -> Vec<(u16, Vec<[f32; 2]>)> {
    let per = vertices * 2;
    numbers.iter().enumerate().filter_map(|(k, &n)| Some((u16::try_from(n).ok()?, values.get(k * per..(k + 1) * per)?.as_chunks::<2>().0.to_vec()))).collect()
}

/// Runs `stack` (JSON: an array of modifiers, bottom first) on a triangle mesh, as
/// [`PolyMesh::from_triangles`] reads it. `smoothing` is the angle in degrees below which faces
/// are shaded smoothly into each other.
/// `carried` holds more per-vertex values to carry through the stack as map channels: `carried_numbers` names each
/// channel, and `carried` has two numbers a vertex for each in turn. They come out among the evaluated channels.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    positions: &[f32],
    uvs: &[f32],
    indices: &[u32],
    faces: &[u8],
    carried_numbers: &[u32],
    carried: &[f32],
    stack: &str,
    smoothing: f32,
) -> Result<Evaluated, JsError> {
    let marks: Vec<bool> = faces.iter().map(|&f| f != 0).collect();
    let channels = carried_channels(positions.len() / 3, carried_numbers, carried);
    let (made, picked) = PolyMesh::from_marked_triangles(positions, uvs, indices, &marks, &channels)?;
    let mesh = made.mesh;
    // The edge numbering and the sub-object selection, carried from step to step as
    // `PolyMesh::apply` carries them.
    let mut poly = Poly::new(mesh);
    // Triangles marked in `faces` are a selection at polygon level, as a Poly Select would pass up.
    let mut selection: Option<SubSelection> = None;
    if picked.iter().any(|&p| p) {
        let chosen: Vec<usize> = (0..picked.len()).filter(|&f| picked[f]).collect();
        selection =
            SubSelection::from_json(&poly, &serde_json::json!({ "level": "polygon", "polygon": chosen })).map_err(|e| JsError::new(&format!("faces: {e}")))?;
    }
    let stack: Value = serde_json::from_str(stack).map_err(|e| JsError::new(&format!("stack: {e}")))?;
    for (k, value) in stack.as_array().ok_or_else(|| JsError::new("stack: expected an array"))?.iter().enumerate() {
        let step = apply_step(&poly, selection.as_ref(), value).map_err(|e| JsError::new(&format!("modifier {k}: {e}")))?;
        poly = if step.poly.edges.is_empty() { Poly::new(step.poly.mesh) } else { step.poly };
        selection = step.selection;
    }
    let mesh = poly.mesh;
    Ok(Evaluated::new(mesh.render_buffers_with(Shading::Angle(smoothing.to_radians())), mesh.polygons.len()))
}

/// Triangles in order, with each pair of neighbours that shares an edge and lies in one plane taken back as the quad it
/// was made from (three.js builds its boxes, planes and cylinders that way), unless `marks` (one per triangle, empty for
/// none) mark them differently; and each polygon's mark. A quad keeps the first triangle's winding: (r, a, s, b) for triangles (r, a, b)
/// and (b, a, s).
fn quads_from_marked_pairs(points: &[[f32; 3]], triangles: &[[u32; 3]], marks: &[bool], same: impl Fn(u32, u32) -> bool) -> (Vec<Vec<u32>>, Vec<bool>) {
    let mark = |t: usize| marks.get(t).copied().unwrap_or(false);
    let mut picked = Vec::with_capacity(triangles.len());
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 0.0 { n.map(|c| c / l) } else { n }
    };
    let mut out = Vec::with_capacity(triangles.len());
    let mut k = 0;
    while k < triangles.len() {
        let t = triangles[k];
        if let Some(&next) = triangles.get(k + 1) {
            let (n1, n2) = (normal(&t), normal(&next));
            if mark(k) == mark(k + 1) && n1[0] * n2[0] + n1[1] * n2[1] + n1[2] * n2[2] > 0.9999 {
                // Find an edge a→b of `t` that `next` runs as b→a.
                let quad = (0..3).find_map(|e| {
                    let (a, b, r) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
                    (0..3).find_map(|f| {
                        let (p, q, s) = (next[f], next[(f + 1) % 3], next[(f + 2) % 3]);
                        (same(p, b) && same(q, a)).then_some(vec![r, a, s, b])
                    })
                });
                if let Some(quad) = quad {
                    out.push(quad);
                    picked.push(mark(k));
                    k += 2;
                    continue;
                }
            }
        }
        out.push(t.to_vec());
        picked.push(mark(k));
        k += 1;
    }
    (out, picked)
}

/// Simplifies a triangle mesh (`open_formats_geometry::simplify`): `attributes` has `stride` numbers a vertex, already
/// scaled by how much each matters, the vertex normal at `normal_column` when it is not negative; `groups` gives each triangle's group (or is empty). Comes back as one list: the error's bits (relative to the mesh's largest extent),
/// the number of triangles left, their corners (three each, over the input's vertices), then which input triangle
/// each was.
#[wasm_bindgen(js_name = simplifyTriangles)]
#[allow(clippy::too_many_arguments)]
pub fn simplify_triangles(
    positions: &[f32],
    attributes: &[f32],
    stride: u32,
    indices: &[u32],
    target_triangles: u32,
    target_error: f32,
    groups: &[u32],
    lock_border: bool,
    normal_column: i32,
) -> Vec<u32> {
    use open_formats_geometry::simplify::{SimplifyOptions, simplify};
    let triangles: Vec<[u32; 3]> = if indices.is_empty() {
        (0..(positions.len() / 9) as u32).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect()
    } else {
        indices.as_chunks::<3>().0.to_vec()
    };
    let options =
        SimplifyOptions { target_triangles: target_triangles as usize, target_error, lock_border, normal_column: usize::try_from(normal_column).ok() };
    let out = simplify(positions.as_chunks::<3>().0, attributes, stride as usize, &triangles, groups, &options);
    let mut list = Vec::with_capacity(2 + out.indices.len() * 4);
    list.push(out.error.to_bits());
    list.push(out.indices.len() as u32);
    list.extend(out.indices.iter().flatten());
    list.extend(&out.kept);
    list
}

/// A Conform modifier's targets, each brought into the conformed object's space, as one surface made ready on its
/// first use and kept: a set of targets many pieces are laid on is searched without building it again.
#[wasm_bindgen]
#[derive(Default)]
pub struct ConformTargets {
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    surface: std::cell::OnceCell<open_formats_geometry::conform::Surface>,
    /// Its tree split by surface area (`useSah`).
    sah: bool,
}

#[wasm_bindgen]
impl ConformTargets {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ConformTargets {
        ConformTargets::default()
    }

    /// Splits the tree by surface area from here on: slower to build, faster to search (see `ConformSurface.withSah`).
    #[wasm_bindgen(js_name = useSah)]
    pub fn use_sah(&mut self) {
        self.sah = true;
        self.surface = std::cell::OnceCell::new();
    }

    /// Adds `mesh`, `matrix` (16 numbers, as three.js keeps `elements`) taking it into the object's space.
    pub fn add(&mut self, mesh: &PolyMesh, matrix: &[f32]) -> Result<(), JsError> {
        let placed = open_formats_geometry::boolean::placed(&mesh.mesh, matrix).map_err(|e| JsError::new(&e))?;
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(&placed.positions);
        self.triangles.extend(placed.triangles().as_chunks::<3>().0.iter().map(|t| t.map(|i| i + base)));
        self.surface = std::cell::OnceCell::new();
        Ok(())
    }

    /// Adds triangles as three.js keeps them (`indices` empty for a soup), `matrix` taking them into the object's space.
    #[wasm_bindgen(js_name = addTriangles)]
    pub fn add_triangles(&mut self, positions: &[f32], indices: &[u32], matrix: &[f32]) -> Result<(), JsError> {
        let m: [f32; 16] = matrix.try_into().map_err(|_| JsError::new("a target's matrix has 16 numbers"))?;
        let base = self.positions.len() as u32;
        self.positions.extend(
            positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|&[x, y, z]| [m[0] * x + m[4] * y + m[8] * z + m[12], m[1] * x + m[5] * y + m[9] * z + m[13], m[2] * x + m[6] * y + m[10] * z + m[14]]),
        );
        let count = positions.len() as u32 / 3;
        if indices.is_empty() {
            self.triangles.extend((0..count / 3).map(|t| [base + 3 * t, base + 3 * t + 1, base + 3 * t + 2]));
        } else {
            self.triangles.extend(indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| i + base)));
        }
        self.surface = std::cell::OnceCell::new();
        Ok(())
    }

    /// Adds every target of `other`, `matrix` (16 numbers; empty for none) taking them into this set's space.
    pub fn merge(&mut self, other: &ConformTargets, matrix: &[f32]) {
        let base = self.positions.len() as u32;
        match <[f32; 16]>::try_from(matrix) {
            Ok(m) => {
                self.positions.extend(other.positions.iter().map(|&[x, y, z]| {
                    [m[0] * x + m[4] * y + m[8] * z + m[12], m[1] * x + m[5] * y + m[9] * z + m[13], m[2] * x + m[6] * y + m[10] * z + m[14]]
                }))
            }
            Err(_) => self.positions.extend_from_slice(&other.positions),
        }
        self.triangles.extend(other.triangles.iter().map(|t| t.map(|i| i + base)));
        self.surface = std::cell::OnceCell::new();
    }
}

impl ConformTargets {
    fn surface(&self) -> Option<&open_formats_geometry::conform::Surface> {
        if self.triangles.is_empty() {
            return None;
        }
        let split = if self.sah { open_formats_geometry::conform::Split::Sah } else { open_formats_geometry::conform::Split::Median };
        Some(self.surface.get_or_init(|| open_formats_geometry::conform::Surface::with_split(self.positions.clone(), self.triangles.clone(), split)))
    }
}
