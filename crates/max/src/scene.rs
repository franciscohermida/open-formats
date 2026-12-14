//! The scene graph: nodes, how objects reference each other, transforms, and the geometry of
//! Editable Poly and Editable Mesh. Every chunk read here was found from files Max saved.

use crate::chunk::{self, Chunk};
use crate::directory::{ClassEntry, utf16};
use crate::{MaxFile, Result};

/// ClassIDs this module recognises, as MAXScript's `.classID` gives them.
pub mod class_ids {
    pub const NODE: (u32, u32) = (0x0000_0001, 0);
    pub const ROOT_NODE: (u32, u32) = (0x0000_0002, 0);
    pub const PRS: (u32, u32) = (0x0000_2005, 0);
    pub const LOOK_AT: (u32, u32) = (0x0000_2006, 0);
    pub const POSITION_XYZ: (u32, u32) = (0x118f_7e02, 0xffee_238a);
    pub const EULER_XYZ: (u32, u32) = (0x0000_2012, 0);
    pub const BEZIER_FLOAT: (u32, u32) = (0x0000_2007, 0);
    pub const BEZIER_SCALE: (u32, u32) = (0x0000_2010, 0);
    pub const TCB_POSITION: (u32, u32) = (0x0044_2312, 0);
    pub const TCB_ROTATION: (u32, u32) = (0x0044_2313, 0);
    pub const TCB_SCALE: (u32, u32) = (0x0044_2315, 0);
    /// Scale as three floats, like Position XYZ (Dinning Set 06).
    pub const SCALE_XYZ: (u32, u32) = (0x118f_7c01, 0xfeee_238b);
    pub const EDITABLE_POLY: (u32, u32) = (0x1bf8_338d, 0x192f_6098);
    pub const EDITABLE_MESH: (u32, u32) = (0xe44f_10b3, 0);
}

/// The `Scene` stream, parsed, with its classes.
pub struct Scene {
    bytes: Vec<u8>,
    objects: Vec<Chunk>,
    classes: Vec<ClassEntry>,
}

/// Position, Euler rotation (radians, XYZ order) and scale, as a node's controllers hold them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    /// The axes the scale is along, as a quaternion (x, y, z, w; Max's sense of turning). Identity
    /// unless the object was scaled after being turned in some other frame.
    pub scale_axis: [f32; 4],
}

impl Transform {
    /// The transform as a matrix: three rows for the local x, y and z axes, then the position, for
    /// a point as a row vector (as Max multiplies them). The scale acts along its own axes,
    /// `Q⁻¹ S Q` for the scale axis Q, then the rotation, then the position. Checked node by node
    /// against Max on a scene of 179 nodes.
    pub fn matrix(&self) -> [[f32; 3]; 4] {
        let [rx, ry, rz] = self.rotation;
        let (sx, cx, sy, cy, sz, cz) = (rx.sin(), rx.cos(), ry.sin(), ry.cos(), rz.sin(), rz.cos());
        let x = [[1.0, 0.0, 0.0], [0.0, cx, sx], [0.0, -sx, cx]];
        let y = [[cy, 0.0, -sy], [0.0, 1.0, 0.0], [sy, 0.0, cy]];
        let z = [[cz, sz, 0.0], [-sz, cz, 0.0], [0.0, 0.0, 1.0]];
        let rotation = mul3(mul3(x, y), z);
        let q = quaternion_rows(self.scale_axis);
        let qt = [0, 1, 2].map(|i| [0, 1, 2].map(|j| q[j][i]));
        let s = [[self.scale[0], 0.0, 0.0], [0.0, self.scale[1], 0.0], [0.0, 0.0, self.scale[2]]];
        let m = mul3(mul3(mul3(qt, s), q), rotation);
        [m[0], m[1], m[2], self.position]
    }
}

fn mul3(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

/// A Max quaternion (x, y, z, w) as rotation rows. Max's quaternions turn the other way from the
/// usual convention, so the standard quaternion matrix, read as rows, is Max's rotation.
fn quaternion_rows([x, y, z, w]: [f32; 4]) -> [[f32; 3]; 3] {
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// Where a node's geometry sits relative to the node (its pivot offset).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectOffset {
    pub position: [f32; 3],
    /// Quaternion x, y, z, w.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Object number in `Scene`.
    pub index: usize,
    pub name: String,
    /// Object number of the parent node; the root node for top-level nodes.
    pub parent: Option<usize>,
    pub transform: Option<Transform>,
    pub object_offset: ObjectOffset,
    /// Object number of what the node shows (reference slot 1).
    pub object: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeometryKind {
    EditablePoly,
    EditableMesh,
    /// Rebuilt from parameters: "Box", "Sphere", "Cylinder".
    Primitive(&'static str),
    /// A renderable spline's mesh.
    Shape,
}

/// A mesh read from a scene object: the geometry, what it was read as, and from which object.
/// It derefs to [`open_formats_geometry::Mesh`], so its positions, polygons, UVs and the rest are
/// read and changed directly.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub kind: GeometryKind,
    /// Object number the geometry was read from.
    pub source: usize,
    pub geometry: open_formats_geometry::Mesh,
    /// Max's own numbering of the edges, when known (an Editable Poly stores it; a Plane's is
    /// rebuilt): what Edit Poly's edge selections count. Empty when not known.
    pub edges: Vec<[u32; 2]>,
}

impl Mesh {
    pub fn new(kind: GeometryKind, source: usize, positions: Vec<[f32; 3]>, polygons: Vec<Vec<u32>>) -> Self {
        Self { kind, source, geometry: open_formats_geometry::Mesh::new(positions, polygons), edges: Vec::new() }
    }
}

impl std::ops::Deref for Mesh {
    type Target = open_formats_geometry::Mesh;
    fn deref(&self) -> &Self::Target {
        &self.geometry
    }
}

impl std::ops::DerefMut for Mesh {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.geometry
    }
}

pub use open_formats_geometry::{MapChannel, RenderBuffers};

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length > 0.0 { v.map(|c| c / length) } else { v }
}

/// Euler XYZ angles (Max's order: X, then Y, then Z) of a rotation given as its rows, the local
/// axes in world space. With R = Rx Ry Rz for row vectors, R[0][2] = -sin y,
/// R[1][2] / R[2][2] = tan x and R[0][1] / R[0][0] = tan z.
fn euler_xyz(r: [[f32; 3]; 3]) -> [f32; 3] {
    let y = (-r[0][2]).clamp(-1.0, 1.0).asin();
    if r[0][2].abs() < 0.999_999 {
        [r[1][2].atan2(r[2][2]), y, r[0][1].atan2(r[0][0])]
    } else {
        // Looking straight along X: only x - z (or x + z) is defined; put it all in x.
        [(-r[2][1]).atan2(r[1][1]), y, 0.0]
    }
}

/// A transform as rows x, y, z and the position, for a point as a row vector.
pub type Matrix = [[f32; 3]; 4];

/// How many parents up a node's world matrix is followed before giving up (a loop).
const MAX_PARENT_DEPTH: usize = 64;

/// `a` then `b`.
fn compose(a: Matrix, b: Matrix) -> Matrix {
    let mut out = [[0.0; 3]; 4];
    for i in 0..4 {
        for j in 0..3 {
            out[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum::<f32>() + if i == 3 { b[3][j] } else { 0.0 };
        }
    }
    out
}

fn apply(m: Matrix, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|j| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j])
}

/// The inverse of an affine transform, or `None` when it flattens space.
fn invert(m: Matrix) -> Option<Matrix> {
    let [a, b, c] = [m[0], m[1], m[2]];
    let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    if det.abs() < 1e-12 {
        return None;
    }
    let r = [
        [(b[1] * c[2] - b[2] * c[1]) / det, (a[2] * c[1] - a[1] * c[2]) / det, (a[1] * b[2] - a[2] * b[1]) / det],
        [(b[2] * c[0] - b[0] * c[2]) / det, (a[0] * c[2] - a[2] * c[0]) / det, (a[2] * b[0] - a[0] * b[2]) / det],
        [(b[0] * c[1] - b[1] * c[0]) / det, (a[1] * c[0] - a[0] * c[1]) / det, (a[0] * b[1] - a[1] * b[0]) / det],
    ];
    let t = m[3];
    let position = [0, 1, 2].map(|j| -(t[0] * r[0][j] + t[1] * r[1][j] + t[2] * r[2][j]));
    Some([r[0], r[1], r[2], position])
}

/// How many modifier stacks deep a node's object may nest before we stop following it.
const MAX_STACK_DEPTH: usize = 32;
const REFS_DENSE: u16 = 0x2034;
/// The System Unit Setup, on the scene's own object.
const SYSTEM_UNIT: u16 = 0x8520;
const MODIFIER_STACK: u16 = 0x2032;
const NAME: u16 = 0x4001;
const REFS_SPARSE: u16 = 0x2035;
const NODE_PARENT: u16 = 0x0960;
const NODE_NAME: u16 = 0x0962;
const NODE_OFFSET_POSITION: u16 = 0x096a;
const NODE_OFFSET_ROTATION: u16 = 0x096b;
const NODE_OFFSET_SCALE: u16 = 0x096c;
const BEZIER_VALUE_CONTAINER: u16 = 0x7127;
const BEZIER_FLOAT_VALUE: u16 = 0x2501;
const BEZIER_SCALE_VALUE: u16 = 0x2505;
const TCB_POSITION_VALUE: u16 = 0x2503;
const TCB_ROTATION_VALUE: u16 = 0x2504;
const MESH_CONTAINER: u16 = 0x08fe;
const POLY_VERTICES: u16 = 0x0100;
const POLY_FACES: u16 = 0x011a;
const POLY_EDGES: u16 = 0x010a;
const MESH_VERTICES: u16 = 0x0914;
const MESH_FACES: u16 = 0x0912;
const POLY_MAP_CHANNEL: u16 = 0x0124;
const POLY_MAP_COORDS: u16 = 0x0128;
const POLY_MAP_FACES: u16 = 0x012b;
const MESH_MAP_CHANNEL: u16 = 0x2398;
const MESH_MAP_COORDS: u16 = 0x2394;
const MESH_MAP_FACES: u16 = 0x2396;

impl MaxFile {
    pub fn scene(&self) -> Result<Scene> {
        let bytes = self.stream("/Scene").map(|s| s.bytes.clone()).unwrap_or_default();
        let objects = chunk::parse(&bytes)?.into_iter().next().map(|root| root.children().to_vec()).unwrap_or_default();
        Ok(Scene { bytes, objects, classes: self.class_directory()? })
    }
}

impl Scene {
    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// An object's chunk id: its class's index in the class directory, or a special id such as
    /// `0x2032` for a modifier stack.
    pub fn chunk_id(&self, index: usize) -> Option<u16> {
        self.objects.get(index).map(|o| o.id)
    }

    pub fn class_of(&self, index: usize) -> Option<&ClassEntry> {
        self.objects.get(index).and_then(|o| self.classes.get(o.id as usize))
    }

    /// The name of a material or texture map: chunk `0x4001`, UTF-16, one level down (under
    /// `0x0100` in a Physical Material, `0x4000` in a Bitmap).
    pub fn name_of(&self, index: usize) -> Option<String> {
        let object = self.objects.get(index)?;
        object.children().iter().find_map(|c| c.child(NAME).and_then(|n| n.data(&self.bytes))).map(utf16)
    }

    pub fn object(&self, index: usize) -> Option<&Chunk> {
        self.objects.get(index)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn is(&self, index: usize, class_id: (u32, u32)) -> bool {
        self.class_of(index).is_some_and(|c| c.class_id == class_id)
    }

    fn data(&self, index: usize, id: u16) -> Option<&[u8]> {
        self.objects.get(index)?.child(id)?.data(&self.bytes)
    }

    /// An object's references as (slot, object number). `0x2034` lists every slot in order, with
    /// `ffffffff` for an empty one; `0x2035` starts with a `u32` and then lists (slot, object)
    /// pairs.
    pub fn references(&self, index: usize) -> Vec<(u32, usize)> {
        if let Some(dense) = self.data(index, REFS_DENSE) {
            return u32s(dense).enumerate().filter(|&(_, r)| r != u32::MAX).map(|(slot, r)| (slot as u32, r as usize)).collect();
        }
        if let Some(sparse) = self.data(index, REFS_SPARSE) {
            let values: Vec<u32> = u32s(sparse).collect();
            return values.get(1..).unwrap_or_default().as_chunks::<2>().0.iter().map(|&[slot, object]| (slot, object as usize)).collect();
        }
        Vec::new()
    }

    pub fn reference(&self, index: usize, slot: u32) -> Option<usize> {
        self.references(index).into_iter().find(|&(s, _)| s == slot).map(|(_, r)| r)
    }

    pub fn nodes(&self) -> Vec<Node> {
        (0..self.objects.len()).filter(|&i| self.is(i, class_ids::NODE)).filter_map(|i| self.node(i)).collect()
    }

    /// A node's parent node, or `None` at the top of the scene.
    fn parent_of(&self, index: usize) -> Option<usize> {
        let parent = self.data(index, NODE_PARENT).and_then(|d| u32s(d).next()).map(|p| p as usize)?;
        (!self.is(parent, class_ids::ROOT_NODE)).then_some(parent)
    }

    /// Object space to world: the node's object offset, then its world matrix.
    pub fn object_matrix(&self, node: &Node) -> Option<[[f32; 3]; 4]> {
        let world = self.world_matrix(node.index)?;
        let o = &node.object_offset;
        let q = quaternion_rows(o.rotation);
        let local = [q[0].map(|c| c * o.scale[0]), q[1].map(|c| c * o.scale[1]), q[2].map(|c| c * o.scale[2]), o.position];
        let row = |r: [f32; 3]| [0, 1, 2].map(|k| r[0] * world[0][k] + r[1] * world[1][k] + r[2] * world[2][k]);
        let t = row(local[3]);
        Some([row(local[0]), row(local[1]), row(local[2]), [t[0] + world[3][0], t[1] + world[3][1], t[2] + world[3][2]]])
    }

    /// A node's world matrix (rows x, y, z, position, for row vectors): its transform under its
    /// parents'. `None` when one of them cannot be evaluated.
    pub fn world_matrix(&self, index: usize) -> Option<Matrix> {
        self.world_matrix_at(index, 0)
    }

    fn world_matrix_at(&self, index: usize, depth: usize) -> Option<Matrix> {
        if depth > MAX_PARENT_DEPTH {
            return None;
        }
        let parent = self.parent_of(index);
        let local = self.transform_in(self.reference(index, 0)?, parent, depth)?.matrix();
        match parent {
            Some(p) => Some(compose(local, self.world_matrix_at(p, depth + 1)?)),
            None => Some(local),
        }
    }

    pub fn node(&self, index: usize) -> Option<Node> {
        let parent = self.parent_of(index);
        let floats = |id| self.data(index, id).map(|d| f32s(d).collect::<Vec<_>>()).unwrap_or_default();
        let (p, r, s) = (floats(NODE_OFFSET_POSITION), floats(NODE_OFFSET_ROTATION), floats(NODE_OFFSET_SCALE));
        Some(Node {
            index,
            name: utf16(self.data(index, NODE_NAME)?),
            parent,
            transform: self.reference(index, 0).and_then(|c| self.transform_in(c, parent, 0)),
            object_offset: ObjectOffset {
                position: array(&p).unwrap_or([0.0; 3]),
                rotation: array(&r).unwrap_or([0.0, 0.0, 0.0, 1.0]),
                scale: array(&s).unwrap_or([1.0; 3]),
            },
            object: self.reference(index, 1),
        })
    }

    /// Evaluates a node's transform controller: a Position/Rotation/Scale whose parts are Position
    /// XYZ, Euler XYZ and Bezier Scale holding constant values, or a Look At aimed at a target
    /// node. Animated or other controllers give `None`.
    pub fn transform(&self, controller: usize) -> Option<Transform> {
        self.transform_in(controller, None, 0)
    }

    /// As [`Scene::transform`], for a controller whose node has the parent `parent` (a Look At
    /// aims in its parent's space).
    fn transform_in(&self, controller: usize, parent: Option<usize>, depth: usize) -> Option<Transform> {
        if self.is(controller, class_ids::LOOK_AT) {
            return self.look_at(controller, parent, depth);
        }
        self.prs(controller)
    }

    fn prs(&self, controller: usize) -> Option<Transform> {
        if !self.is(controller, class_ids::PRS) {
            return None;
        }
        let position = self.reference(controller, 0).and_then(|p| self.position_xyz(p).or_else(|| self.tcb_position(p)))?;
        let rotation = self.reference(controller, 1).and_then(|r| self.xyz(r, class_ids::EULER_XYZ).or_else(|| self.tcb_rotation(r)))?;
        let (scale, scale_axis) =
            self.reference(controller, 2).and_then(|s| self.scale_value(s).or_else(|| self.xyz(s, class_ids::SCALE_XYZ).map(|v| (v, [0.0, 0.0, 0.0, 1.0]))))?;
        Some(Transform { position, rotation, scale, scale_axis })
    }

    /// A Look At controller, as targeted cameras and lights have. References: 0 the target node,
    /// 1 the position, 2 the roll (a Bezier Float, radians), 3 the scale. The aim is in world
    /// space: the node's -Z axis points at the target's world position and its Y axis stays as near
    /// world Z as it can (aimed straight up or down, X is world X). The node's transform is that
    /// orientation relative to its parent. Checked against Max for the default axis setting
    /// (`0x0100` = 2): lights-cameras-2027, and AI30's IES lights, aimed down from tilted parents.
    fn look_at(&self, controller: usize, parent: Option<usize>, depth: usize) -> Option<Transform> {
        let target = self.reference(controller, 0)?;
        let aim = self.world_matrix_at(target, depth + 1)?[3];
        let position = self.reference(controller, 1).and_then(|p| self.position_xyz(p))?;
        let parent_world = match parent {
            Some(p) => Some(self.world_matrix_at(p, depth + 1)?),
            None => None,
        };
        let from = parent_world.map_or(position, |m| apply(m, position));
        let roll = self.reference(controller, 2).and_then(|r| self.bezier_float(r)).unwrap_or(0.0);
        let (scale, scale_axis) = self.reference(controller, 3).and_then(|s| self.scale_value(s)).unwrap_or(([1.0; 3], [0.0, 0.0, 0.0, 1.0]));
        let z = normalize3([from[0] - aim[0], from[1] - aim[1], from[2] - aim[2]]);
        let mut x = cross([0.0, 0.0, 1.0], z);
        if x.iter().map(|c| c * c).sum::<f32>() < 1e-12 {
            x = [1.0, 0.0, 0.0];
        }
        let x = normalize3(x);
        let y = cross(z, x);
        // Roll turns the X and Y axes about Z.
        let (sr, cr) = roll.sin_cos();
        let (x, y) = ([0, 1, 2].map(|k| x[k] * cr + y[k] * sr), [0, 1, 2].map(|k| y[k] * cr - x[k] * sr));
        // Relative to the parent: the world axes under the inverse of the parent's turn.
        let rows = match parent_world.and_then(invert) {
            Some(inverse) => {
                let local = |v: [f32; 3]| normalize3([0, 1, 2].map(|j| v[0] * inverse[0][j] + v[1] * inverse[1][j] + v[2] * inverse[2][j]));
                [local(x), local(y), local(z)]
            }
            None => [x, y, z],
        };
        Some(Transform { position, rotation: euler_xyz(rows), scale, scale_axis })
    }

    /// A Position XYZ controller's constant value.
    pub fn position_xyz(&self, controller: usize) -> Option<[f32; 3]> {
        self.xyz(controller, class_ids::POSITION_XYZ)
    }

    /// A controller of the given class whose three references are Bezier Floats, read as x y z.
    fn xyz(&self, controller: usize, class_id: (u32, u32)) -> Option<[f32; 3]> {
        if !self.is(controller, class_id) {
            return None;
        }
        // An axis whose value cannot be read leaves the whole controller unread, rather than at 0.
        let mut out = [0.0; 3];
        for (axis, value) in out.iter_mut().enumerate() {
            *value = match self.reference(controller, axis as u32) {
                Some(f) => self.bezier_float(f)?,
                None => 0.0,
            };
        }
        Some(out)
    }

    /// A Bezier Float's constant value, an `f32`: under `0x7127` as `0x2501` in current files, or
    /// `0x2501` straight under the controller in older ones (without it, 95 of an older scene's
    /// 179 nodes sat at the origin unturned).
    pub(crate) fn bezier_float(&self, index: usize) -> Option<f32> {
        if !self.is(index, class_ids::BEZIER_FLOAT) {
            return None;
        }
        let object = &self.objects[index];
        let value =
            object.child(BEZIER_VALUE_CONTAINER).and_then(|c| c.child(BEZIER_FLOAT_VALUE)).or_else(|| object.child(BEZIER_FLOAT_VALUE))?.data(&self.bytes)?;
        f32s(value).next()
    }

    /// A Bezier Scale's constant value: `0x2505`, the scale then the scale axis as a quaternion.
    /// A Bezier or TCB Scale's constant value: `0x2505`, the scale then the scale axis as a
    /// quaternion (x, y, z, w).
    fn scale_value(&self, index: usize) -> Option<([f32; 3], [f32; 4])> {
        if !self.is(index, class_ids::BEZIER_SCALE) && !self.is(index, class_ids::TCB_SCALE) {
            return None;
        }
        let v: Vec<f32> = f32s(self.data(index, BEZIER_SCALE_VALUE)?).collect();
        let scale = array(&v)?;
        let axis = v.get(3..7).and_then(array::<4>).filter(|q| q.iter().map(|c| c * c).sum::<f32>() > 0.5).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        Some((scale, axis))
    }

    /// A TCB Position's constant value: `0x2503`, three `f32`s (AI35's curtains).
    fn tcb_position(&self, index: usize) -> Option<[f32; 3]> {
        if !self.is(index, class_ids::TCB_POSITION) {
            return None;
        }
        array(&f32s(self.data(index, TCB_POSITION_VALUE)?).collect::<Vec<_>>())
    }

    /// A TCB Rotation's constant value: `0x2504`, a quaternion (x, y, z, w), as Euler XYZ.
    fn tcb_rotation(&self, index: usize) -> Option<[f32; 3]> {
        if !self.is(index, class_ids::TCB_ROTATION) {
            return None;
        }
        let q: [f32; 4] = array(&f32s(self.data(index, TCB_ROTATION_VALUE)?).collect::<Vec<_>>())?;
        Some(euler_xyz(quaternion_rows(q)))
    }

    /// A modifier stack: an object whose chunk id is `0x2032` rather than a class index. It
    /// references its modifiers from the top of the stack down, then the base object in its last
    /// slot. Returns the modifiers (top first) and the base object.
    pub fn modifier_stack(&self, index: usize) -> Option<(Vec<usize>, usize)> {
        if self.objects.get(index)?.id != MODIFIER_STACK {
            return None;
        }
        let mut refs = self.references(index);
        refs.sort_by_key(|&(slot, _)| slot);
        let (_, base) = refs.pop()?;
        Some((refs.into_iter().map(|(_, r)| r).collect(), base))
    }

    /// What a node shows, before modifiers: its object, or the base of its modifier stack. A stack's
    /// base can be another stack (a reference clone adds its own modifiers over the shared ones);
    /// this follows them down.
    pub fn base_object(&self, node: &Node) -> Option<usize> {
        let mut object = node.object?;
        for _ in 0..MAX_STACK_DEPTH {
            match self.modifier_stack(object) {
                Some((_, base)) => object = base,
                None => return Some(object),
            }
        }
        None
    }

    /// The node's modifiers, top of the stack first, through nested stacks, each with the modifier
    /// stack that holds it. Empty without a stack.
    pub fn stacked_modifiers(&self, node: &Node) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let Some(mut object) = node.object else { return out };
        for _ in 0..MAX_STACK_DEPTH {
            let Some((modifiers, base)) = self.modifier_stack(object) else { break };
            out.extend(modifiers.into_iter().map(|m| (m, object)));
            object = base;
        }
        out
    }

    /// The node's modifiers, top of the stack first. Empty without a stack.
    pub fn modifiers(&self, node: &Node) -> Vec<usize> {
        self.stacked_modifiers(node).into_iter().map(|(m, _)| m).collect()
    }

    /// The geometry a node shows, without its modifiers: editable geometry as stored, or a
    /// primitive rebuilt from its parameters.
    pub fn node_mesh(&self, node: &Node) -> Option<Mesh> {
        let base = self.base_object(node)?;
        self.mesh(base).or_else(|| self.primitive(base)).or_else(|| self.renderable_shape(base))
    }

    /// A shape set to render as a mesh: its splines as tubes.
    fn renderable_shape(&self, index: usize) -> Option<Mesh> {
        let shape = self.shape(index)?;
        let render = shape.render?;
        let tube = open_formats_geometry::shapes::tube(&shape.splines, shape.interpolation, render.thickness, render.sides, render.angle);
        Some(Mesh { kind: GeometryKind::Shape, source: index, geometry: tube, edges: Vec::new() })
    }

    /// Reads an Editable Poly or Editable Mesh object's geometry.
    pub fn mesh(&self, index: usize) -> Option<Mesh> {
        let container = self.objects.get(index)?.child(MESH_CONTAINER)?;
        let data = |id| container.child(id).and_then(|c| c.data(&self.bytes));
        if self.is(index, class_ids::EDITABLE_POLY) {
            let positions = read_poly_vertices(data(POLY_VERTICES)?)?;
            let faces = read_poly_faces(data(POLY_FACES)?)?;
            let mut mesh = Mesh::new(GeometryKind::EditablePoly, index, positions, faces.polygons);
            let polygons = mesh.polygons.clone();
            self.read_maps(&mut mesh, container, POLY_MAP_CHANNEL, POLY_MAP_COORDS, POLY_MAP_FACES, |body| read_poly_map_faces(body, &polygons));
            mesh.edges = data(POLY_EDGES).and_then(read_poly_edges).unwrap_or_default();
            mesh.materials = faces.materials;
            mesh.smoothing = faces.smoothing;
            mesh.diagonals = faces.diagonals;
            return Some(mesh);
        }
        if self.is(index, class_ids::EDITABLE_MESH) {
            let positions = read_mesh_vertices(data(MESH_VERTICES)?)?;
            let faces = read_mesh_faces(data(MESH_FACES)?)?;
            let mut mesh = Mesh::new(GeometryKind::EditableMesh, index, positions, faces.polygons);
            self.read_maps(&mut mesh, container, MESH_MAP_CHANNEL, MESH_MAP_COORDS, MESH_MAP_FACES, read_mesh_map_faces);
            mesh.materials = faces.materials;
            mesh.smoothing = faces.smoothing;
            return Some(mesh);
        }
        None
    }

    /// Every map channel from 1 up of an Editable Poly or Mesh into `mesh` (channel 0, vertex
    /// colours, and the negative ones, illumination and alpha, are left).
    fn read_maps(&self, mesh: &mut Mesh, container: &Chunk, channel_id: u16, coords_id: u16, faces_id: u16, faces: impl Fn(&[u8]) -> Option<Vec<Vec<u32>>>) {
        let numbers: Vec<u32> =
            container.children().iter().filter(|c| c.id == channel_id).filter_map(|c| c.data(&self.bytes).and_then(|d| u32s(d).next())).collect();
        for n in numbers.into_iter().filter(|&n| (1..100).contains(&n)) {
            if let Some(map) = self.map_channel(container, channel_id, coords_id, faces_id, n, &faces) {
                mesh.set_channel(n as u16, map);
            }
        }
    }

    /// One map channel of an Editable Poly or Mesh. Each channel is a run of chunks: its number
    /// (`0x0124` in a poly, `0x2398` in a mesh), then its coordinates (`0x0128` / `0x2394`: a `u32`
    /// count and u, v, w as `f32`s) and its faces (`0x012b` / `0x2396`). Only u and v are kept.
    fn map_channel(
        &self,
        container: &Chunk,
        channel_id: u16,
        coords_id: u16,
        faces_id: u16,
        wanted: u32,
        faces: &impl Fn(&[u8]) -> Option<Vec<Vec<u32>>>,
    ) -> Option<MapChannel> {
        let children = container.children();
        let start = children.iter().position(|c| c.id == channel_id && c.data(&self.bytes).and_then(|d| u32s(d).next()) == Some(wanted))?;
        let mut coords = None;
        let mut map_faces = None;
        for chunk in &children[start + 1..] {
            if chunk.id == channel_id {
                break;
            }
            if chunk.id == coords_id {
                let mut r = Reader::new(chunk.data(&self.bytes)?);
                let count = r.u32()? as usize;
                coords = (0..count)
                    .map(|_| {
                        let uv = [r.f32()?, r.f32()?];
                        r.f32()?;
                        Some(uv)
                    })
                    .collect::<Option<Vec<_>>>();
            } else if chunk.id == faces_id {
                map_faces = faces(chunk.data(&self.bytes)?);
            }
        }
        Some(MapChannel { coords: coords?, faces: map_faces? })
    }
}

/// `0x012b`: per polygon, a `u32` corner count and the map vertex of each corner. No overall
/// count: there is one map face per polygon.
fn read_poly_map_faces(body: &[u8], polygons: &[Vec<u32>]) -> Option<Vec<Vec<u32>>> {
    let mut r = Reader::new(body);
    polygons
        .iter()
        .map(|polygon| {
            let corners = r.u32()? as usize;
            if corners != polygon.len() {
                return None;
            }
            (0..corners).map(|_| r.u32()).collect()
        })
        .collect()
}

/// `0x2396`: a `u32` count, then three `u32` map vertices per triangle.
fn read_mesh_map_faces(body: &[u8]) -> Option<Vec<Vec<u32>>> {
    let mut r = Reader::new(body);
    let count = r.u32()? as usize;
    (0..count).map(|_| Some(vec![r.u32()?, r.u32()?, r.u32()?])).collect()
}

/// `0x0100`: a `u32` count, then per vertex a `u32` (*guess*: flags) and x, y, z as `f32`.
fn read_poly_vertices(body: &[u8]) -> Option<Vec<[f32; 3]>> {
    let mut r = Reader::new(body);
    let count = r.u32()? as usize;
    (0..count)
        .map(|_| {
            r.u32()?;
            Some([r.f32()?, r.f32()?, r.f32()?])
        })
        .collect()
}

/// Faces as read: polygons with their material ids, smoothing groups and diagonals.
struct Faces {
    polygons: Vec<Vec<u32>>,
    materials: Vec<u16>,
    smoothing: Vec<u32>,
    diagonals: Vec<Vec<[u32; 2]>>,
}

/// `0x011a`: a `u32` count, then per face a `u32` corner count, the corners as `u32`s, and a
/// `u16` of flags announcing optional fields, in this order:
/// - `0x01`: a `u32` of the face's own flags (`0x04000000` seen on hidden faces);
/// - `0x08`: a `u16` material id;
/// - `0x10`: a `u32` smoothing group;
/// - `0x20`: the face's triangulation, `corners - 3` diagonals of two `u32` corner positions.
///
/// Other flag bits are not known; a face that sets one stops the read rather than misplace every
/// face after it.
fn read_poly_faces(body: &[u8]) -> Option<Faces> {
    let mut r = Reader::new(body);
    let count = r.u32()? as usize;
    let capacity = count.min(body.len() / 8);
    let mut out = Faces {
        polygons: Vec::with_capacity(capacity),
        materials: Vec::with_capacity(capacity),
        smoothing: Vec::with_capacity(capacity),
        diagonals: Vec::with_capacity(capacity),
    };
    for _ in 0..count {
        let corners = r.u32()? as usize;
        if corners > body.len() / 4 {
            return None;
        }
        let face: Option<Vec<u32>> = (0..corners).map(|_| r.u32()).collect();
        out.polygons.push(face?);
        let flags = r.u16()?;
        if flags & !0x39 != 0 {
            return None;
        }
        if flags & 0x01 != 0 {
            r.u32()?;
        }
        out.materials.push(if flags & 0x08 != 0 { r.u16()? } else { 0 });
        out.smoothing.push(if flags & 0x10 != 0 { r.u32()? } else { 0 });
        let mut diagonals = Vec::new();
        if flags & 0x20 != 0 {
            for _ in 0..corners.saturating_sub(3) {
                diagonals.push([r.u32()?, r.u32()?]);
            }
        }
        out.diagonals.push(diagonals);
    }
    Some(out)
}

/// `0x0914`: a `u32` count, then x, y, z as `f32` per vertex.
fn read_mesh_vertices(body: &[u8]) -> Option<Vec<[f32; 3]>> {
    let mut r = Reader::new(body);
    let count = r.u32()? as usize;
    (0..count).map(|_| Some([r.f32()?, r.f32()?, r.f32()?])).collect()
}

/// `0x0912`: a `u32` count, then 20 bytes per triangle: three `u32` corners, a `u32` smoothing
/// group and a `u32` of flags, whose high 16 bits are the material id (*guess* for the low bits:
/// edge visibility). Returns the triangles, their material ids and their smoothing groups.
fn read_mesh_faces(body: &[u8]) -> Option<Faces> {
    let mut r = Reader::new(body);
    let count = r.u32()? as usize;
    let capacity = count.min(body.len() / 20);
    let mut out = Faces {
        polygons: Vec::with_capacity(capacity),
        materials: Vec::with_capacity(capacity),
        smoothing: Vec::with_capacity(capacity),
        diagonals: Vec::new(),
    };
    for _ in 0..count {
        out.polygons.push(vec![r.u32()?, r.u32()?, r.u32()?]);
        out.smoothing.push(r.u32()?);
        out.materials.push((r.u32()? >> 16) as u16);
    }
    Some(out)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let out = self.bytes.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(out)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes)
    }
}

/// An Editable Poly's edges (`0x010a`): a `u32` count, then per edge a `u32` of flags and its two
/// vertices as `u32`s.
fn read_poly_edges(data: &[u8]) -> Option<Vec<[u32; 2]>> {
    let mut values = u32s(data);
    let count = values.next()? as usize;
    let edges: Vec<[u32; 2]> = (0..count).map_while(|_| Some([values.nth(1)?, values.next()?])).collect();
    (edges.len() == count).then_some(edges)
}

fn u32s(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.as_chunks::<4>().0.iter().map(|&b| u32::from_le_bytes(b))
}

fn f32s(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b))
}

fn array<const N: usize>(values: &[f32]) -> Option<[f32; N]> {
    values.get(..N)?.try_into().ok()
}

/// The scene's System Unit Setup: what one unit of the file is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemUnit {
    /// `in`, `ft`, `mi`, `mm`, `cm`, `m` or `km`.
    pub kind: &'static str,
    /// How many of `kind` one unit is (1 unless the setup scales it: 1 unit = 2.5 cm).
    pub scale: f32,
    /// Metres per unit: the two together.
    pub metres: f64,
}

/// The units Max's System Unit Setup offers, in the order the file numbers them, with metres each.
const SYSTEM_UNITS: [(&str, f64); 7] = [("in", 0.0254), ("ft", 0.3048), ("mi", 1609.344), ("mm", 0.001), ("cm", 0.01), ("m", 1.0), ("km", 1000.0)];

impl Scene {
    /// The scene's System Unit Setup, from the `0x8520` chunk of the scene's own object (a `u32` unit, numbered as
    /// [`SYSTEM_UNITS`], then an `f32` scale; units-2027: one box saved under inches, feet, mm, cm, m, km and
    /// 1 unit = 2.5 cm). `None` when the file has none.
    pub fn system_unit(&self) -> Option<SystemUnit> {
        (0..self.object_count()).find_map(|index| {
            let data = self.data(index, SYSTEM_UNIT)?;
            let kind = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?);
            let scale = f32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
            let &(name, metres) = SYSTEM_UNITS.get(kind as usize)?;
            Some(SystemUnit { kind: name, scale, metres: metres * f64::from(scale) })
        })
    }
}
