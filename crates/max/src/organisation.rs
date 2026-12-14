//! How a scene is organised: its layers, each node's display and render settings, groups, and
//! named selection sets. Every value here was found by building a scene in Max where nodes and
//! layers each differ from a plain one in one setting and reading which bytes changed.
//!
//! The values are each node's and layer's own. Whether a setting follows the layer is in
//! [`ByLayer`]; [`Scene::resolved`] combines them the way Max shows them.

use crate::scene::{Node, Scene};

pub mod class_ids {
    pub const LAYER: (u32, u32) = (0x7e98_58fe, 0x1dba_1df0);
    pub const LAYER_MANAGER: (u32, u32) = (0x0d73_74fc, 0x51ff_028e);
    pub const NAMED_SELECTION_SET: (u32, u32) = (0x0000_8d51, 0);
}

// On a node.
const NODE_PARENT: u16 = 0x0960;
const NODE_WIRE_COLOR: u16 = 0x0974;
const NODE_HIDDEN: u16 = 0x0975;
const NODE_FROZEN: u16 = 0x0976;
const NODE_BOX_MODE: u16 = 0x0977;
const NODE_RENDER_FLAGS: u16 = 0x099c;
const NODE_BY_LAYER: u16 = 0x0a28;
/// The node's reference slot that holds its layer.
const LAYER_SLOT: u32 = 6;

// The second `u32` of `0x0960`, after the parent.
const GROUP_HEAD: u32 = 0x40;
const OPEN_GROUP_HEAD: u32 = 0x80;
const GROUP_MEMBER: u32 = 0x100;
const OPEN_GROUP_MEMBER: u32 = 0x200;
const SEE_THROUGH: u32 = 0x4000_0000;

// `0x099c` on a node and `0x1050` on a layer.
const RENDERABLE: u32 = 0x8000;
const CAST_SHADOWS: u32 = 0x0200;
const RECEIVE_SHADOWS: u32 = 0x0400;
/// Set when the node is hidden from the camera (Max's "Visible to Camera" off).
const CAMERA_OFF: u32 = 0x1000_0000;
/// Set when the node is hidden from reflections and refractions.
const REFLECTIONS_OFF: u32 = 0x2000_0000;

// `0x0a28`, two `u32`s: the settings that follow the layer, one bit each. Display, Render and
// Color "By Layer" each set a group of bits; each of these is the whole group Max sets.
const DISPLAY_BY_LAYER: [u32; 2] = [0xf9f8_0000, 0x0003_0000];
const RENDER_BY_LAYER: [u32; 2] = [0, 0x3040_c600];
const COLOR_BY_LAYER: [u32; 2] = [0, 0x0200_0000];

// On a layer.
const LAYER_NAME: u16 = 0x1010;
const LAYER_FLAGS: u16 = 0x1020;
const LAYER_WIRE_COLOR: u16 = 0x1030;
const LAYER_RENDER_FLAGS: u16 = 0x1050;
const LAYER_PARENT: u16 = 0x10b0;
const LAYER_HIDDEN: u32 = 0x0010_0000;
const LAYER_FROZEN: u32 = 0x0020_0000;

// On the layer manager.
const CURRENT_LAYER: u16 = 0x1900;

// On a named selection set.
const SELECTION_SET_NAME: u16 = 0x0110;

/// What a node or layer is for the renderer: Max's Object Properties > Rendering Control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Render {
    pub renderable: bool,
    pub visible_to_camera: bool,
    /// Visible to reflection and refraction.
    pub visible_to_reflections: bool,
    pub cast_shadows: bool,
    pub receive_shadows: bool,
}

impl Render {
    fn from_bits(bits: u32) -> Self {
        Render {
            renderable: bits & RENDERABLE != 0,
            visible_to_camera: bits & CAMERA_OFF == 0,
            visible_to_reflections: bits & REFLECTIONS_OFF == 0,
            cast_shadows: bits & CAST_SHADOWS != 0,
            receive_shadows: bits & RECEIVE_SHADOWS != 0,
        }
    }
}

impl Default for Render {
    fn default() -> Self {
        Render { renderable: true, visible_to_camera: true, visible_to_reflections: true, cast_shadows: true, receive_shadows: true }
    }
}

/// Which of a node's settings follow its layer (Object Properties' "By Layer" buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ByLayer {
    pub display: bool,
    pub render: bool,
    pub color: bool,
}

/// A node's place in a group. Max's group is a Dummy node, the head, with the members as its
/// children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The group's own node. `open` when its members can be picked one by one.
    Head { open: bool },
    /// A node inside a group, as the group's child. A group inside another is both: it is read as
    /// a head, and its parent is the outer group.
    Member { open: bool },
}

/// A node's organisation, as stored on the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Display {
    /// Object number of the node's layer.
    pub layer: Option<usize>,
    pub hidden: bool,
    pub frozen: bool,
    /// Max's wire colour, 0 to 255.
    pub wire_color: [u8; 3],
    /// X-Ray (See-Through).
    pub see_through: bool,
    /// Display as Box.
    pub box_mode: bool,
    pub render: Render,
    pub by_layer: ByLayer,
    pub group: Option<Group>,
}

/// One layer of the scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// Object number in `Scene`.
    pub index: usize,
    pub name: String,
    /// Object number of the parent layer.
    pub parent: Option<usize>,
    pub hidden: bool,
    pub frozen: bool,
    pub wire_color: [u8; 3],
    pub render: Render,
}

/// A named selection set: its name and its nodes' object numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSet {
    pub name: String,
    pub nodes: Vec<usize>,
}

/// What Max shows for a node once its layer is taken into account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved {
    /// Hidden itself, or on a hidden layer (or one inside a hidden layer).
    pub hidden: bool,
    pub frozen: bool,
    pub wire_color: [u8; 3],
    pub render: Render,
}

fn u32s(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.as_chunks::<4>().0.iter().map(|&b| u32::from_le_bytes(b))
}

fn rgb(bytes: &[u8]) -> Option<[u8; 3]> {
    Some([*bytes.first()?, *bytes.get(1)?, *bytes.get(2)?])
}

/// A layer's name: one byte a character in Max 2027's files (*guess*: UTF-8, as only ASCII
/// names have been seen), or UTF-16 when every second byte is zero.
fn layer_name(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes.iter().skip(1).step_by(2).all(|&b| b == 0) {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

impl Scene {
    fn chunk_data(&self, index: usize, id: u16) -> Option<&[u8]> {
        self.object(index)?.child(id)?.data(self.bytes())
    }

    fn has_chunk(&self, index: usize, id: u16) -> bool {
        self.object(index).is_some_and(|o| o.child(id).is_some())
    }

    fn of_class(&self, index: usize, class_id: (u32, u32)) -> bool {
        self.class_of(index).is_some_and(|c| c.class_id == class_id)
    }

    /// A node's layer, display and render settings, and place in a group.
    pub fn display(&self, node: &Node) -> Display {
        let index = node.index;
        let flags = self.chunk_data(index, NODE_PARENT).and_then(|d| u32s(d).nth(1)).unwrap_or(0);
        let words: Vec<u32> = self.chunk_data(index, NODE_BY_LAYER).map(|d| u32s(d).collect()).unwrap_or_default();
        let follows = |mask: [u32; 2]| (0..2).any(|k| mask[k] != 0 && words.get(k).is_some_and(|w| w & mask[k] == mask[k]));
        let group = if flags & GROUP_HEAD != 0 {
            Some(Group::Head { open: flags & OPEN_GROUP_HEAD != 0 })
        } else if flags & GROUP_MEMBER != 0 {
            Some(Group::Member { open: flags & OPEN_GROUP_MEMBER != 0 })
        } else {
            None
        };
        Display {
            layer: self.reference(index, LAYER_SLOT).filter(|&l| self.of_class(l, class_ids::LAYER)),
            hidden: self.has_chunk(index, NODE_HIDDEN),
            frozen: self.has_chunk(index, NODE_FROZEN),
            wire_color: self.chunk_data(index, NODE_WIRE_COLOR).and_then(rgb).unwrap_or([0; 3]),
            see_through: flags & SEE_THROUGH != 0,
            box_mode: self.has_chunk(index, NODE_BOX_MODE),
            render: self.chunk_data(index, NODE_RENDER_FLAGS).and_then(|d| u32s(d).next()).map(Render::from_bits).unwrap_or_default(),
            by_layer: ByLayer { display: follows(DISPLAY_BY_LAYER), render: follows(RENDER_BY_LAYER), color: follows(COLOR_BY_LAYER) },
            group,
        }
    }

    /// One layer, when `index` is a layer.
    pub fn layer(&self, index: usize) -> Option<Layer> {
        if !self.of_class(index, class_ids::LAYER) {
            return None;
        }
        let flags = self.chunk_data(index, LAYER_FLAGS).and_then(|d| u32s(d).next()).unwrap_or(0);
        Some(Layer {
            index,
            name: self.chunk_data(index, LAYER_NAME).map(layer_name).unwrap_or_default(),
            parent: self.chunk_data(index, LAYER_PARENT).and_then(|d| u32s(d).next()).map(|p| p as usize).filter(|&p| self.of_class(p, class_ids::LAYER)),
            hidden: flags & LAYER_HIDDEN != 0,
            frozen: flags & LAYER_FROZEN != 0,
            wire_color: self.chunk_data(index, LAYER_WIRE_COLOR).and_then(rgb).unwrap_or([0; 3]),
            render: self.chunk_data(index, LAYER_RENDER_FLAGS).and_then(|d| u32s(d).next()).map(Render::from_bits).unwrap_or_default(),
        })
    }

    fn layer_manager(&self) -> Option<usize> {
        (0..self.object_count()).find(|&i| self.of_class(i, class_ids::LAYER_MANAGER))
    }

    /// The scene's layers in the Layer Explorer's order (the layer manager's references), the
    /// default layer "0" first.
    pub fn layers(&self) -> Vec<Layer> {
        match self.layer_manager() {
            Some(manager) => self.references(manager).into_iter().filter_map(|(_, l)| self.layer(l)).collect(),
            None => (0..self.object_count()).filter_map(|i| self.layer(i)).collect(),
        }
    }

    /// The layer new objects go on.
    pub fn current_layer(&self) -> Option<usize> {
        let manager = self.layer_manager()?;
        self.chunk_data(manager, CURRENT_LAYER).and_then(|d| u32s(d).next()).map(|l| l as usize).filter(|&l| self.of_class(l, class_ids::LAYER))
    }

    /// The named selection sets, in the order Max lists them.
    pub fn selection_sets(&self) -> Vec<SelectionSet> {
        (0..self.object_count())
            .filter(|&i| self.of_class(i, class_ids::NAMED_SELECTION_SET))
            .map(|i| SelectionSet {
                name: self.chunk_data(i, SELECTION_SET_NAME).map(crate::directory::utf16).unwrap_or_default(),
                nodes: self.references(i).into_iter().map(|(_, n)| n).collect(),
            })
            .collect()
    }

    /// A node's settings as Max shows them: a hidden or frozen layer, or one inside such a layer,
    /// hides or freezes its nodes whatever their own settings; the wire colour and render settings
    /// are the layer's when the node follows the layer for them.
    pub fn resolved(&self, node: &Node) -> Resolved {
        let display = self.display(node);
        let mut layers = Vec::new();
        let mut next = display.layer;
        while let Some(l) = next.and_then(|l| self.layer(l)) {
            if layers.len() > 64 || layers.iter().any(|x: &Layer| x.index == l.index) {
                break;
            }
            next = l.parent;
            layers.push(l);
        }
        let own = layers.first();
        Resolved {
            hidden: display.hidden || layers.iter().any(|l| l.hidden),
            frozen: display.frozen || layers.iter().any(|l| l.frozen),
            wire_color: match own {
                Some(l) if display.by_layer.color => l.wire_color,
                _ => display.wire_color,
            },
            render: match own {
                Some(l) if display.by_layer.render => l.render,
                _ => display.render,
            },
        }
    }
}
