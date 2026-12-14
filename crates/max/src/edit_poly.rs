//! Edit Poly: the modifier keeps no result, only the operations it was given, in order, each with
//! the selection it acted on. Its geometry is rebuilt by replaying them on the mesh below it.
//! Evidence: operation ids from Max 2027, one operation per probe scene.

use open_formats_geometry::poly::{Bounds, Level, Numbering, Poly, Spread};

use crate::chunk::Chunk;
use crate::scene::Mesh;

/// The local data of an Edit Poly in its mod context (`0x2500` → `0x2512`).
pub const LOCAL_DATA: u16 = 0x2512;
const OPERATION_ID: u16 = 0x0230;
const OPERATION_DATA: u16 = 0x0234;
const OPERATION_LOCAL: u16 = 0x0238;
const OPERATION_BODY: u16 = 0x0600;
const OPERATION_SELECTION: u16 = 0x0400;
const OPERATION_PARAM: u16 = 0x0410;
const BIT_ARRAY: u16 = 0x2700;
const OFFSET_COUNT: u16 = 0x12c3;
const OFFSETS: u16 = 0x12c4;

/// Operation ids, as Edit Poly saves them (`ep_op_*` in Max's numbering).
pub mod ops {
    pub const DELETE_VERTEX: u32 = 10;
    pub const DELETE_FACE: u32 = 11;
    pub const FLIP_FACE: u32 = 30;
    pub const TRANSFORM: u32 = 53;
    pub const DELETE_EDGE: u32 = 54;
    pub const CLONE_VERTEX: u32 = 63;
    pub const CLONE_EDGE: u32 = 64;
    pub const CLONE_FACE: u32 = 65;
    pub const CONNECT_VERTICES: u32 = 44;
    pub const CONNECT_EDGES: u32 = 43;
    pub const EXTRUDE_VERTEX: u32 = 39;
    pub const EXTRUDE_EDGE: u32 = 40;
    pub const REMOVE_EDGE: u32 = 50;
    pub const FLIP_ELEMENT: u32 = 31;
    pub const AUTO_SMOOTH: u32 = 68;
    pub const SET_SMOOTHING: u32 = 69;
    pub const SET_MATERIAL: u32 = 70;
    pub const CAP: u32 = 9;
    pub const BEVEL: u32 = 32;
    pub const INSET: u32 = 38;
    pub const EXTRUDE_FACE: u32 = 41;
    pub const OUTLINE: u32 = 51;
    pub const CHAMFER_EDGE: u32 = 34;
    pub const WELD_VERTEX: u32 = 22;
    pub const TARGET_WELD_VERTEX: u32 = 59;
    pub const REMOVE_VERTEX: u32 = 49;
    pub const COLLAPSE_VERTEX: u32 = 16;
    pub const COLLAPSE_EDGE: u32 = 17;
    pub const COLLAPSE_FACE: u32 = 18;
    pub const INSERT_VERTEX_EDGE: u32 = 66;
    pub const INSERT_VERTEX_FACE: u32 = 67;
    pub const MAKE_PLANAR: u32 = 25;
    pub const MAKE_PLANAR_X: u32 = 76;
    pub const MAKE_PLANAR_Y: u32 = 77;
    pub const MAKE_PLANAR_Z: u32 = 78;
    pub const TESSELLATE: u32 = 28;
    pub const BRIDGE_BORDER: u32 = 74;
    pub const BRIDGE_POLYGON: u32 = 75;
    pub const BRIDGE_EDGE: u32 = 82;
    pub const MESH_SMOOTH: u32 = 27;
}

/// Edit Poly operations by id, for the reason given when one is not replayed.
fn name(id: u32) -> &'static str {
    match id {
        9 => "Cap",
        10 => "Delete vertex",
        11 => "Delete face",
        12 => "Detach vertex",
        13 => "Detach face",
        14 => "Split edges",
        15 => "Break vertex",
        16 => "Collapse vertex",
        17 => "Collapse edge",
        18 => "Collapse face",
        20 => "Slice",
        21 => "Slice selected faces",
        22 => "Weld vertex",
        23 => "Weld edge",
        25 => "Make planar",
        26 => "Remove isolated vertices",
        27 => "MeshSmooth",
        28 => "Tessellate",
        29 => "Retriangulate",
        30 => "Flip face",
        31 => "Flip element",
        32 => "Bevel",
        33 => "Chamfer vertex",
        34 => "Chamfer edge",
        38 => "Inset",
        39 => "Extrude vertex",
        40 => "Extrude edge",
        41 => "Extrude face",
        43 => "Connect edges",
        44 => "Connect vertices",
        45 => "Hinge from edge",
        48 => "Remove isolated map vertices",
        49 => "Remove vertex",
        50 => "Remove edge",
        51 => "Outline",
        53 => "Move, rotate or scale",
        54 => "Delete edge",
        35 => "Cut",
        58 => "Attach",
        59 => "Target weld vertex",
        61 => "Edit triangulation",
        64 => "Clone edge",
        70 => "Set material id",
        66 => "Insert vertex in edge",
        67 => "Insert vertex in face",
        74 => "Bridge border",
        75 => "Bridge polygon",
        76 => "Make planar in X",
        77 => "Make planar in Y",
        78 => "Make planar in Z",
        79 => "Turn edge",
        80 => "Relax",
        82 => "Bridge edge",
        _ => "an operation not identified yet",
    }
}

/// One recorded operation.
#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    pub id: u32,
    /// What it acted on, one flag per vertex, edge or face as the operation reads it; `None` for
    /// operations that keep their own data instead (a move keeps an offset per vertex).
    pub selection: Option<Vec<bool>>,
    /// Its settings, as (parameter id, value) pairs.
    pub params: Vec<(u32, u32)>,
    /// For a move, rotate or scale: how far each vertex moved, in the object's space.
    pub offsets: Option<Vec<[f32; 3]>>,
    /// Its own data's other chunks (in `0x0600` and the local data `0x0238`), as (chunk id,
    /// bytes): the vertices a Target Weld joins, the edge and place an inserted vertex goes.
    pub local: Vec<(u16, Vec<u8>)>,
}

/// The operations recorded in an Edit Poly's local data, in the order they were made: each is an
/// id (`0x0230`), its data (`0x0234` → `0x0600`, holding its selection `0x0400` and settings
/// `0x0410`) and, for some, local data of their own (`0x0238`).
pub fn operations(local: &Chunk, bytes: &[u8]) -> Vec<Operation> {
    let children = local.children();
    let mut out: Vec<Operation> = Vec::new();
    for chunk in children {
        match chunk.id {
            OPERATION_ID => {
                let id = chunk.data(bytes).and_then(|d| d.get(..4)).map_or(0, |d| u32::from_le_bytes(d.try_into().unwrap()));
                out.push(Operation { id, selection: None, params: Vec::new(), offsets: None, local: Vec::new() });
            }
            OPERATION_DATA => {
                let (Some(op), Some(body)) = (out.last_mut(), chunk.child(OPERATION_BODY)) else { continue };
                for c in body.children() {
                    match c.id {
                        OPERATION_SELECTION => op.selection = c.child(BIT_ARRAY).and_then(|b| bits(b.data(bytes)?)),
                        OPERATION_PARAM => {
                            if let Some(d) = c.data(bytes).filter(|d| d.len() >= 8) {
                                op.params.push((u32::from_le_bytes(d[..4].try_into().unwrap()), u32::from_le_bytes(d[4..8].try_into().unwrap())));
                            }
                        }
                        // Settings kept outside the parameters (a Slice's plane).
                        other => op.local.extend(c.data(bytes).map(|d| (other, d.to_vec()))),
                    }
                }
            }
            OPERATION_LOCAL => {
                let Some(op) = out.last_mut() else { continue };
                op.local.extend(chunk.children().iter().filter_map(|c| Some((c.id, c.data(bytes)?.to_vec()))));
                let count =
                    chunk.child(OFFSET_COUNT).and_then(|c| c.data(bytes)).and_then(|d| d.get(..4)).map(|d| u32::from_le_bytes(d.try_into().unwrap()) as usize);
                let offsets = chunk.child(OFFSETS).and_then(|c| c.data(bytes)).map(|d| {
                    d.as_chunks::<12>().0.iter().map(|v| [0, 1, 2].map(|k| f32::from_le_bytes(v[k * 4..k * 4 + 4].try_into().unwrap()))).collect::<Vec<_>>()
                });
                if let (Some(count), Some(offsets)) = (count, offsets)
                    && offsets.len() == count
                {
                    op.offsets = Some(offsets);
                }
            }
            _ => {}
        }
    }
    out
}

/// What the Edit Poly has selected, as its local data keeps it (`0x0200` vertices, `0x0210` edges,
/// `0x0220` faces, each a bit array; selection-2027): one flag per vertex, edge and face of the
/// mesh its operations leave.
pub fn current_selection(local: &Chunk, bytes: &[u8]) -> [Vec<bool>; 3] {
    [0x0200u16, 0x0210, 0x0220].map(|id| local.child(id).and_then(|c| c.child(BIT_ARRAY)).and_then(|b| bits(b.data(bytes)?)).unwrap_or_default())
}

/// A Max bit array (`0x2700`): a `u32` count, then the bits, lowest first, in as many bytes as
/// they need.
fn bits(data: &[u8]) -> Option<Vec<bool>> {
    let count = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let bytes = data.get(4..4 + count.div_ceil(8))?;
    Some((0..count).map(|i| bytes[i / 8] & (1 << (i % 8)) != 0).collect())
}

/// Replays the operations on `mesh`. Stops at the first one not replayed yet, naming it, and
/// then leaves `mesh` as it was: the modifier is passed over whole, never applied in part.
pub fn replay(mesh: &mut Mesh, operations: &[Operation]) -> Result<bool, String> {
    // Max's own edge numbering when the mesh carries it and it still fits the polygons (a modifier
    // below may have changed them), else the walking order.
    let mut poly = Poly::with_edges(mesh.geometry.clone(), mesh.edges.clone());
    let numbered_by_us = replay_on(&mut poly, operations)?;
    mesh.geometry = poly.mesh;
    mesh.edges = poly.edges;
    Ok(numbered_by_us)
}

/// An Extrude or Bevel's type as Edit Poly stores it: 0 group, 1 local normal, 2 by polygon.
fn spread(kind: u32) -> Spread {
    match kind {
        1 => Spread::LocalNormal,
        2 => Spread::ByPolygon,
        _ => Spread::Group,
    }
}

fn replay_on(poly: &mut Poly, operations: &[Operation]) -> Result<bool, String> {
    // A chamfer past what the exact forms take numbers its result our way, past what its one-segment form numbers
    // (`Numbering::Anchored`), or all of it; an operation after it selects by Max's numbers, so one reaching past
    // them is refused rather than applied to the wrong items.
    let mut numbered_by_us = false;
    let mut anchor: Option<Bounds> = None;
    let mut ours = false;
    for (k, op) in operations.iter().enumerate() {
        if ours && op.selection.as_ref().is_some_and(|chosen| chosen.iter().any(|on| *on)) {
            return Err("an operation after a chamfer that is numbered our way: not replayed yet".into());
        }
        let beyond = std::cell::Cell::new(false);
        // A selection must be as long as what it selects from, or the mesh has drifted from Max's.
        // An instanced Edit Poly records every operation on every node it is on; where the node had
        // nothing selected, the selection is empty (`0x0400` without a bit array) and the operation
        // changes nothing (Living Set 33: one delete of 918 faces, recorded on seven nodes).
        // When the object below changed after the edit, the counts differ; Max still applies the
        // selection by number, as far as both go (checked: a stored "delete face 2" on a plane
        // later given more segments deletes face 2 of the new plane).
        let param = |id: u32| op.params.iter().find(|p| p.0 == id).map(|p| p.1);
        let float = |id: u32, default: f32| param(id).map_or(default, f32::from_bits);
        let (faces, vertices, edges) = (poly.mesh.polygons.len(), poly.mesh.positions.len(), poly.edges.len());
        let selection = |len: usize| -> Vec<bool> {
            let mut chosen = op.selection.clone().unwrap_or_default();
            chosen.resize(len, false);
            // Which level it counts is told by its length; where two levels have as many, the tighter bound.
            if let Some(b) = anchor {
                let bound = [(faces, b.polygons), (vertices, b.vertices), (edges, b.edges)]
                    .iter()
                    .filter(|(count, _)| *count == len)
                    .map(|(_, b)| *b)
                    .min()
                    .unwrap_or(0);
                if chosen.iter().skip(bound).any(|on| *on) {
                    beyond.set(true);
                }
            }
            chosen
        };
        match op.id {
            ops::DELETE_FACE => {
                // Parameter 26 is "delete isolated vertices"; Edit Poly's default is on.
                poly.delete_faces(&selection(faces), param(26).is_none_or(|v| v != 0));
            }
            ops::DELETE_VERTEX => {
                poly.delete_vertices(&selection(vertices));
            }
            ops::DELETE_EDGE => {
                poly.delete_edges(&selection(edges));
            }
            ops::REMOVE_EDGE => {
                poly.remove_edges_with(&selection(edges), false)?;
            }
            // Extrude vertex: 30 height, 29 width. Extrude edge: 33 height, 34 width.
            ops::EXTRUDE_VERTEX => {
                poly.extrude_vertices(&selection(vertices), float(30, 0.0), float(29, 0.0));
            }
            ops::EXTRUDE_EDGE => {
                poly.extrude_edges(&selection(edges), float(33, 0.0), float(34, 0.0));
            }
            // Connect edges: 31 segments, 91 pinch, 92 slide (whole numbers).
            ops::CONNECT_EDGES => {
                let whole = |id: u32| param(id).map_or(0.0, |v| v as i32 as f32);
                poly.connect_edges(&selection(edges), param(31).unwrap_or(1).clamp(1, 1000) as usize, whole(91), whole(92));
            }
            // Weld vertex: 27 the threshold.
            ops::WELD_VERTEX => {
                poly.weld_vertices(&selection(vertices), float(27, 0.1));
            }
            // Target weld: its own data holds the vertex (0x06c0) and the one it goes onto (0x06c4),
            // each a count then 0-based numbers.
            ops::TARGET_WELD_VERTEX => {
                let vertex =
                    |chunk: u16| op.local.iter().find(|(id, _)| *id == chunk).and_then(|(_, d)| d.get(4..8)).map(|d| u32::from_le_bytes(d.try_into().unwrap()));
                let (Some(from), Some(to)) = (vertex(0x06c0), vertex(0x06c4)) else { return Err("a Target Weld without its vertices".into()) };
                poly.target_weld(from, to)?;
            }
            ops::REMOVE_VERTEX => {
                poly.remove_vertices(&selection(vertices)).map_err(|e| format!("{e}: not replayed yet"))?;
            }
            ops::COLLAPSE_VERTEX => {
                poly.collapse(Level::Vertex, &selection(vertices));
            }
            ops::COLLAPSE_EDGE => {
                poly.collapse(Level::Edge, &selection(edges));
            }
            // Insert vertex in edge: its own data (0x1600) holds a count, then per vertex the edge
            // (0-based) and how far along it.
            ops::INSERT_VERTEX_EDGE => {
                let data = op.local.iter().find(|(id, _)| *id == 0x1600).map(|(_, d)| d.as_slice()).unwrap_or_default();
                let word = |k: usize| data.get(k * 4..k * 4 + 4).map(|d| u32::from_le_bytes(d.try_into().unwrap()));
                for i in 0..word(0).unwrap_or(0) as usize {
                    let (Some(e), Some(t)) = (word(1 + i * 2), word(2 + i * 2)) else { break };
                    poly.insert_vertex_in_edge(e as usize, f32::from_bits(t))?;
                }
            }
            // Insert vertex in face: 0x1610 holds a word (0 seen), the face (0-based), the count of
            // weights, then the weights per corner.
            ops::INSERT_VERTEX_FACE => {
                let data = op.local.iter().find(|(id, _)| *id == 0x1610).map(|(_, d)| d.as_slice()).unwrap_or_default();
                let word = |k: usize| data.get(k * 4..k * 4 + 4).map(|d| u32::from_le_bytes(d.try_into().unwrap()));
                let (Some(f), Some(n)) = (word(1), word(2)) else { return Err("an Insert Vertex without its polygon".into()) };
                let weights: Vec<f32> = (0..n as usize).filter_map(|k| word(3 + k).map(f32::from_bits)).collect();
                poly.insert_vertex_in_face(f as usize, &weights)?;
            }
            // Make planar: Edit Poly records the selection's vertices, whatever the level it was
            // made at (polygons, in poly-ops).
            ops::MAKE_PLANAR | ops::MAKE_PLANAR_X | ops::MAKE_PLANAR_Y | ops::MAKE_PLANAR_Z => {
                let chosen = selection(vertices);
                let used: Vec<u32> = (0..vertices as u32).filter(|&v| chosen[v as usize]).collect();
                let axis = match op.id {
                    ops::MAKE_PLANAR_X => Some([1.0, 0.0, 0.0]),
                    ops::MAKE_PLANAR_Y => Some([0.0, 1.0, 0.0]),
                    ops::MAKE_PLANAR_Z => Some([0.0, 0.0, 1.0]),
                    _ => None,
                };
                poly.make_planar(&used, axis);
            }
            // Tessellate: 19 by face (1) or by edge (0), 20 the tension.
            ops::TESSELLATE => {
                if float(20, 0.0) != 0.0 {
                    return Err("Tessellate with tension: not replayed yet".into());
                }
                poly.tessellate(&selection(faces), param(19).is_some_and(|v| v == 1));
            }
            // Bridge: 64 segments, 65 the smoothing threshold (radians), 66 and 67 the two picked
            // (1-based; 0 when bridging the selection, 70 then 1).
            ops::BRIDGE_POLYGON | ops::BRIDGE_BORDER | ops::BRIDGE_EDGE => {
                let segments = param(64).unwrap_or(1).clamp(1, 1000) as usize;
                let threshold = float(65, std::f32::consts::FRAC_PI_4);
                let picked = |id: u32| param(id).filter(|&v| v > 0).map(|v| v as usize - 1);
                match op.id {
                    ops::BRIDGE_POLYGON => {
                        let (p, q) = match (picked(66), picked(67)) {
                            (Some(p), Some(q)) => (p, q),
                            _ => {
                                let chosen = selection(faces);
                                let two: Vec<usize> = (0..faces).filter(|&f| chosen[f]).collect();
                                let [p, q] = two[..] else { return Err("Bridge polygon without two polygons: not replayed yet".into()) };
                                (p, q)
                            }
                        };
                        poly.bridge_polygons(p, q, segments, threshold)?;
                    }
                    ops::BRIDGE_EDGE => {
                        let (Some(e), Some(f)) = (picked(66), picked(67)) else { return Err("Bridge edge by selection: not replayed yet".into()) };
                        poly.bridge_edges(e, f, segments)?;
                    }
                    _ => {
                        if picked(66).is_some() {
                            return Err("Bridge border by picking: not replayed yet".into());
                        }
                        poly.bridge_borders(&selection(edges), segments, threshold)?;
                    }
                }
            }
            // MeshSmooth: 16 smoothness, 17 and 18 separate by smoothing groups and by materials.
            // Edit Poly records the selection's vertices.
            ops::MESH_SMOOTH => {
                if float(16, 1.0) != 1.0 || param(17).is_some_and(|v| v != 0) || param(18).is_some_and(|v| v != 0) {
                    return Err("MeshSmooth with smoothness below 1 or separated: not replayed yet".into());
                }
                poly.mesh_smooth(&selection(vertices));
            }
            ops::COLLAPSE_FACE => {
                poly.collapse(Level::Face, &selection(faces));
            }
            ops::CONNECT_VERTICES => {
                poly.connect_vertices(&selection(vertices))?;
            }
            // Chamfer edge: 35 amount, 86 segments, 101 open, 108 the type (0 Standard, 1 Quad).
            ops::CHAMFER_EDGE => {
                let segments = param(86).unwrap_or(1).max(1) as usize;
                let (_, exact) = poly
                    .chamfer_any(&selection(edges), float(35, 1.0), segments, param(108).is_some_and(|t| t == 1), param(101).is_some_and(|v| v != 0))
                    .map_err(|e| format!("{e}: not replayed yet"))?;
                match exact {
                    Numbering::Max => {}
                    Numbering::Anchored(b) => {
                        numbered_by_us = true;
                        anchor = Some(anchor.map_or(b, |a| Bounds {
                            vertices: a.vertices.min(b.vertices),
                            edges: a.edges.min(b.edges),
                            polygons: a.polygons.min(b.polygons),
                        }));
                    }
                    Numbering::Ours => {
                        numbered_by_us = true;
                        ours = true;
                    }
                }
            }
            ops::FLIP_ELEMENT => {
                poly.flip_elements(&selection(faces));
            }
            // Parameters 56 the groups to set, 57 those to clear; 55 Auto Smooth's threshold, radians.
            ops::SET_SMOOTHING => {
                poly.set_smoothing(&selection(faces), param(56).unwrap_or(0), param(57).unwrap_or(0));
            }
            ops::AUTO_SMOOTH => {
                poly.auto_smooth(&selection(faces), float(55, 45f32.to_radians()));
            }
            ops::SET_MATERIAL => {
                // Parameter 58 is the id, 0-based (MAXScript's materialIDToSet 6 gives id 7).
                poly.set_material(&selection(faces), param(58).unwrap_or(0) as u16);
            }
            ops::CLONE_FACE => {
                poly.clone_faces(&selection(faces));
            }
            ops::CLONE_VERTEX => {
                poly.clone_vertices(&selection(vertices));
            }
            ops::CLONE_EDGE => {
                poly.clone_edges(&selection(edges));
            }
            ops::CAP => {
                poly.cap(&selection(edges));
            }
            ops::FLIP_FACE => {
                poly.flip_faces(&selection(faces));
            }
            // Extrude face: 36 the type, 37 the height (120, the bias, is not applied).
            ops::EXTRUDE_FACE => {
                poly.extrude_faces(&selection(faces), spread(param(36).unwrap_or(0)), float(37, 0.0));
            }
            // Bevel: 38 the type, 39 the height, 40 the outline.
            ops::BEVEL => {
                poly.bevel_faces(&selection(faces), spread(param(38).unwrap_or(0)), float(39, 0.0), float(40, 0.0));
            }
            // Inset: 41 the type (0 group, 1 by polygon), 42 the amount.
            ops::INSET => {
                poly.inset_faces(&selection(faces), param(41).is_some_and(|t| t == 1), float(42, 0.0));
            }
            // Outline: 43 the amount.
            ops::OUTLINE => {
                poly.outline_faces(&selection(faces), float(43, 0.0));
            }
            ops::TRANSFORM => {
                let offsets = op.offsets.as_ref().ok_or_else(|| format!("{} (operation {}) has no offsets", name(op.id), k + 1))?;
                // Offsets go to vertices by number. When the object below has changed since, the
                // counts differ and Max moves only the vertices both have (checked: a base vertex
                // deleted under a move leaves the later offsets unapplied).
                poly.offset(offsets);
            }
            id => return Err(format!("{} (operation {} of {}, id {id}) is not replayed yet", name(id), k + 1, operations.len())),
        }
        if beyond.get() {
            return Err("an operation after a chamfer selects what its segments numbered our way: not replayed yet".into());
        }
    }
    Ok(numbered_by_us)
}
