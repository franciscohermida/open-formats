//! Parametric objects rebuilt from their parameters. A `.max` file stores a Box as its length,
//! width and height, not as vertices, so drawing one means building it the way 3ds Max does.
//!
//! Parameters come from the object's ParamBlock2 (reference slot 0). Each `0x100e` entry holds a
//! `u16` parameter index, a `u16` type, flags, and the value at byte 15. The index follows the
//! order MAXScript's `showClass "<class>.*"` lists the class's properties (typein ones aside).

pub use open_formats_geometry::primitives::Primitive;

use crate::scene::{GeometryKind, Mesh, Scene};

pub mod class_ids {
    pub const BOX: (u32, u32) = (0x10, 0);
    pub const SPHERE: (u32, u32) = (0x11, 0);
    pub const CYLINDER: (u32, u32) = (0x12, 0);
    pub const PLANE: (u32, u32) = (0x081f_1dfc, 0x7756_6f65);
    pub const CONE: (u32, u32) = (0xa86c_23dd, 0);
    pub const TUBE: (u32, u32) = (0x7b21, 0);
    pub const TORUS: (u32, u32) = (0x0000_0020, 0);
    pub const PYRAMID: (u32, u32) = (0x76bf_318a, 0x4bf3_7b10);
    pub const GEOSPHERE: (u32, u32) = (0x0000_0000, 0x7f9e);
    pub const PARAM_BLOCK2: (u32, u32) = (0x82, 0);
    pub const PARAM_BLOCK: (u32, u32) = (0x8, 0);
}

const PARAM_ENTRY: u16 = 0x100e;
/// The same entry as files from older V-Ray (a VRayPhysicalCamera, for one) write it, laid
/// out alike: id, type, flags, the value from byte 15.
const PARAM_ENTRY_OLDER: u16 = 0x000e;
const OLD_PARAM_ENTRY: u16 = 0x0002;
const OLD_PARAM_INDEX: u16 = 0x0003;
const VALUE_AT: usize = 15;

/// One parameter's value: the bytes from offset 15 of its entry. Floats, world units and angles
/// read as `f32`; integers and booleans as `i32`; colours (type 23) as four `f32`s. Texture-map
/// entries (type 15) carry no value: the map is a reference of the block.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub index: u16,
    pub kind: u16,
    pub value: Vec<u8>,
}

/// The type bit that makes a ParamBlock2 entry a table of its base type.
const TABLE: u16 = 0x800;

impl Param {
    pub fn float(&self) -> f32 {
        self.f32_at(0).unwrap_or(0.0)
    }
    pub fn int(&self) -> i32 {
        self.value.get(0..4).map_or(0, |b| i32::from_le_bytes(b.try_into().expect("4 bytes")))
    }
    /// A colour entry's red, green, blue and alpha, 0 to 1. Type 23 (Physical Material's colours)
    /// holds four floats; type 2 (V-Ray's) holds three, and alpha is 1.
    pub fn color(&self) -> Option<[f32; 4]> {
        Some([self.f32_at(0)?, self.f32_at(1)?, self.f32_at(2)?, self.f32_at(3).filter(|_| self.kind != 2).unwrap_or(1.0)])
    }
    /// Whether the entry is a table (a ParamBlock2 "Tab" parameter): its type has bit `0x800`.
    pub fn is_table(&self) -> bool {
        self.kind & TABLE != 0
    }

    /// A table's length: its value starts with a `u32` count.
    pub fn table_len(&self) -> usize {
        if !self.is_table() {
            return 0;
        }
        self.value.get(0..4).map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize)
    }

    /// A table of 4-byte items (integers, booleans, references) as `i32`s. Each item is a flag
    /// byte (`0x40` in every file seen) and the value.
    pub fn table_ints(&self) -> Vec<i32> {
        let count = self.table_len();
        let items = self.value.get(4..).unwrap_or_default();
        items.as_chunks::<5>().0.iter().take(count).map(|item| i32::from_le_bytes([item[1], item[2], item[3], item[4]])).collect()
    }

    /// A table of strings: each item is a flag byte, a `u32` length in bytes, then UTF-16 text
    /// ending in a 0 (*guess* from empty names: no non-empty sample yet). `None` for an item that
    /// does not parse.
    pub fn table_strings(&self) -> Vec<Option<String>> {
        let count = self.table_len();
        let mut out = Vec::with_capacity(count);
        let mut at = 4;
        for _ in 0..count {
            let Some(len) = self.value.get(at + 1..at + 5).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize) else { break };
            let text = self.value.get(at + 5..at + 5 + len);
            out.push(text.map(|t| crate::directory::utf16(t).trim_end_matches('\0').to_string()).filter(|t| !t.is_empty()));
            at += 5 + len;
        }
        out
    }

    pub(crate) fn f32_at(&self, i: usize) -> Option<f32> {
        self.value.get(i * 4..i * 4 + 4).map(|b| f32::from_le_bytes(b.try_into().expect("4 bytes")))
    }
}

impl Scene {
    /// The constant parameters of a ParamBlock2 object, or of the older ParamBlock (see
    /// `old_param_block`). Entries whose value is animated (a controller instead of a value) are
    /// not told apart yet.
    pub fn param_block(&self, index: usize) -> Option<Vec<Param>> {
        let class = self.class_of(index)?.class_id;
        if class == class_ids::PARAM_BLOCK {
            return self.old_param_block(index);
        }
        if class != class_ids::PARAM_BLOCK2 {
            return None;
        }
        let chunk = self.object(index)?;
        Some(
            chunk
                .children()
                .iter()
                .filter(|c| c.id == PARAM_ENTRY || c.id == PARAM_ENTRY_OLDER)
                .filter_map(|c| {
                    let body = c.data(self.bytes())?;
                    Some(Param {
                        index: u16::from_le_bytes(body.get(0..2)?.try_into().ok()?),
                        kind: u16::from_le_bytes(body.get(2..4)?.try_into().ok()?),
                        value: body.get(VALUE_AT..).unwrap_or_default().to_vec(),
                    })
                })
                .collect(),
        )
    }

    /// The older ParamBlock (ClassID `(0x8, 0)`), kept by Omni and spot lights, the standard
    /// cameras, and Taper, Twist and UVW Map. Each entry is a `0x0002` container holding its index
    /// (`0x0003`, a `u32`) and its value: `0x0100` a float, `0x0101` an integer, `0x0102` a colour
    /// (three floats), `0x0103` a point (three floats), `0x0104` a boolean. A `0x0004` chunk marks
    /// an animatable entry; when its value chunk is `0x02xx` and empty, the value lives in a
    /// controller, the block's reference at the entry's index (*guess*: the slots seen line up),
    /// and a Bezier Float's constant is read from it. Entries come back with ParamBlock2's type
    /// numbers: 0 float, 1 integer, 2 colour or point, 4 boolean.
    fn old_param_block(&self, index: usize) -> Option<Vec<Param>> {
        let chunk = self.object(index)?;
        let mut out = Vec::new();
        for entry in chunk.children().iter().filter(|c| c.id == OLD_PARAM_ENTRY) {
            let Some(at) = entry.child(OLD_PARAM_INDEX).and_then(|c| c.data(self.bytes())).and_then(|d| d.get(0..4)) else { continue };
            let at = u32::from_le_bytes(at.try_into().expect("4 bytes"));
            let Some(value) = entry.children().iter().find(|c| c.id & 0xff00 == 0x0100 || c.id & 0xff00 == 0x0200) else { continue };
            let kind = match value.id & 0xff {
                0 => 0,
                1 => 1,
                2 | 3 => 2,
                4 => 4,
                _ => continue,
            };
            let bytes = match value.data(self.bytes()) {
                Some(bytes) if !bytes.is_empty() => bytes.to_vec(),
                // In a controller: only constant floats are read for now.
                _ => match self.reference(index, at).and_then(|c| self.bezier_float(c)) {
                    Some(v) if kind == 0 => v.to_le_bytes().to_vec(),
                    _ => continue,
                },
            };
            out.push(Param { index: at as u16, kind, value: bytes });
        }
        Some(out)
    }

    /// Builds a Box, Sphere, Cylinder or Plane from its parameters, the way Max builds it
    /// ([`open_formats_geometry::primitives`]).
    pub fn primitive(&self, index: usize) -> Option<Mesh> {
        let settings = self.primitive_settings(index)?;
        let name = settings.class();
        let geometry = settings.build();
        let edges = settings.edges(&geometry.polygons);
        Some(Mesh { kind: GeometryKind::Primitive(name), source: index, geometry, edges })
    }

    /// A Box's, Sphere's, Cylinder's or Plane's settings, read from its parameter block. Box: 0
    /// length, 1 width, 2 height, 3 width segments, 4 length segments, 5 height segments, 6
    /// mapCoords. Sphere: 0 radius, 1 segments, 6 mapCoords. Cylinder: 0 radius, 1 height, 2 height
    /// segments, 4 sides, 9 mapCoords. Plane: 0 length, 1 width, 2 width segments, 3 length
    /// segments. A missing count takes MAXScript's default.
    pub fn primitive_settings(&self, index: usize) -> Option<Primitive> {
        let entry = self.class_of(index)?;
        // ClassIDs are unique only within a superclass: the Bend modifier is (0x10, 0) too.
        if entry.super_class_id != GEOMETRY_SUPER_CLASS {
            return None;
        }
        let params = self.param_block(self.reference(index, 0)?)?;
        let float = |i: u16| params.iter().find(|p| p.index == i).map(Param::float);
        let int = |i: u16, default: i32| params.iter().find(|p| p.index == i).map_or(default, Param::int).max(0) as usize;
        let on = |i: u16| params.iter().find(|p| p.index == i).is_some_and(|p| p.int() == 1);
        // The newer classes by their property names (param_names.rs).
        let named = |name: &str| self.param(index, name).map(|p| p.float());
        let count = |name: &str, default: i32| self.param(index, name).map_or(default, |p| p.int()).max(0) as usize;
        Some(match entry.class_id {
            class_ids::BOX => Primitive::Box {
                length: float(0)?,
                width: float(1)?,
                height: float(2)?,
                width_segs: int(3, 1),
                length_segs: int(4, 1),
                height_segs: int(5, 1),
                map_coords: on(6),
            },
            class_ids::SPHERE => Primitive::Sphere {
                radius: float(0)?,
                segs: int(1, 16),
                smooth: int(2, 1) != 0,
                map_coords: on(6),
                hemisphere: float(3).unwrap_or(0.0),
                squash: int(4, 0) != 0,
                base_to_pivot: int(5, 0) != 0,
            },
            class_ids::CYLINDER => Primitive::Cylinder {
                radius: float(0)?,
                height: float(1)?,
                height_segs: int(2, 1),
                cap_segs: int(3, 1),
                sides: int(4, 24),
                smooth: int(5, 1) != 0,
                map_coords: on(9),
            },
            class_ids::PLANE => Primitive::Plane { length: float(0)?, width: float(1)?, width_segs: int(2, 4), length_segs: int(3, 4) },
            class_ids::CONE => Primitive::Cone {
                radius1: named("radius1")?,
                radius2: named("radius2")?,
                height: named("height")?,
                height_segs: count("heightsegs", 5),
                cap_segs: count("capsegs", 1),
                sides: count("sides", 24),
                smooth: count("smooth", 1) != 0,
                map_coords: count("mapcoords", 0) != 0,
            },
            class_ids::TUBE => Primitive::Tube {
                radius1: named("radius1")?,
                radius2: named("radius2")?,
                height: named("height")?,
                height_segs: count("heightsegs", 5),
                cap_segs: count("capsegs", 1),
                sides: count("sides", 18),
                smooth: count("smooth", 1) != 0,
                map_coords: count("mapcoords", 0) != 0,
            },
            class_ids::TORUS => Primitive::Torus {
                radius1: named("radius1")?,
                radius2: named("radius2")?,
                rotation: named("tubeRotation").unwrap_or(0.0).to_degrees(),
                twist: named("tubeTwist").unwrap_or(0.0).to_degrees(),
                segs: count("segs", 24),
                sides: count("sides", 12),
                smooth: count("smooth", 2) as u8,
                map_coords: count("mapcoords", 0) != 0,
            },
            class_ids::PYRAMID => Primitive::Pyramid {
                width: named("width")?,
                depth: named("depth")?,
                height: named("height")?,
                width_segs: count("widthsegs", 1),
                depth_segs: count("depthsegs", 1),
                height_segs: count("heightsegs", 1),
                map_coords: count("mapcoords", 0) != 0,
            },
            class_ids::GEOSPHERE => Primitive::GeoSphere {
                radius: named("radius")?,
                segs: count("segs", 4),
                base: count("basetype", 2) as u8,
                smooth: count("smooth", 1) != 0,
                map_coords: count("mapcoords", 0) != 0,
            },
            _ => return None,
        })
    }

    /// What a Box, Sphere, Cylinder or Plane has set that [`primitive`](Self::primitive) does not
    /// build as Max does yet, so its mesh is the object without it: a Sphere's slice
    /// or odd segment count, a Cylinder's cap segments or slice. `None` when the build is Max's.
    pub fn primitive_unsupported(&self, index: usize) -> Option<&'static str> {
        let entry = self.class_of(index)?;
        if entry.super_class_id != GEOMETRY_SUPER_CLASS {
            return None;
        }
        let params = self.param_block(self.reference(index, 0)?)?;
        let value = |i: u16| params.iter().find(|p| p.index == i);
        let set = |i: u16| value(i).is_some_and(|p| p.int() != 0);
        match entry.class_id {
            // Sphere: 1 segments, 3 hemisphere (a fraction, built), 7 slice.
            class_ids::SPHERE if set(7) => Some("a slice"),
            // Cylinder: 3 cap segments, 6 slice.
            class_ids::CYLINDER if set(6) => Some("a slice"),
            class_ids::CONE if self.param(index, "slice").is_some_and(|p| p.int() != 0) => Some("a slice"),
            class_ids::TUBE if self.param(index, "slice").is_some_and(|p| p.int() != 0) => Some("a slice"),
            class_ids::TORUS if self.param(index, "slice").is_some_and(|p| p.int() != 0) => Some("a slice"),
            class_ids::GEOSPHERE if self.param(index, "hemisphere").is_some_and(|p| p.int() != 0) => Some("a hemisphere"),
            _ => None,
        }
    }
}

const GEOMETRY_SUPER_CLASS: u32 = 0x10;
