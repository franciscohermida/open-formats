//! A material as the graph Max holds: every material and texture map under it, each as its own class
//! with its properties by MAXScript name (`properties.rs`, through `param_names.rs`), its slots wired
//! to the other nodes, shared where Max shares them. Not flattened: a Falloff, a Mix or a VRayDirt
//! stays itself, for an editor that keeps Max's and V-Ray's materials as they are (a
//! material catalogue) or writes them back. `MaterialInfo.openpbr` stays the flattened reading.

use std::collections::HashMap;

use crate::assets::Asset;
use crate::param_names::{PARAM_NAMES, SCRIPT_NAMES};
use crate::properties::Value;
use crate::scene::Scene;

/// One material, texture map or placement in a material's graph.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNode {
    /// Object number in `Scene`.
    pub index: usize,
    /// Its class as Max's class directory names it (the interface's name: "Physical Material", "Tiles").
    pub class: String,
    /// Its class as MAXScript names it (`classOf`: "PhysicalMaterial", "Bricks"), when the oracle has met it.
    pub script_class: Option<&'static str>,
    /// Its class id: with `super_class`, what tells classes apart (two may share a name).
    pub class_id: (u32, u32),
    pub super_class: u32,
    pub name: Option<String>,
    /// Its values by MAXScript property name: angles in degrees, percentages as percentages, colours 0
    /// to 1 as the file stores them (MAXScript shows them times 255), choices as the integer Max stores.
    pub params: Vec<(&'static str, Value)>,
    /// Its filled slots (maps and materials) by MAXScript property name (`coatMtl[2]` for a list's
    /// element), as positions in the graph's node list.
    pub maps: Vec<(&'static str, usize)>,
    /// A Bitmap's or VRayBitmap's file: as stored, and where Max found it (empty when missing).
    pub file: Option<(String, String)>,
    /// Its placement, as a node position: a StandardUVGen (tiling, offset, angle, `mapChannel`) for a 2D map, a
    /// StandardXYZGen for a 3D one (Noise, Cellular).
    pub coords: Option<usize>,
    /// Its output settings (a StandardTextureOutput: amount, RGB level and offset, bump amount), as a node position.
    pub output: Option<usize>,
    /// A Composite map's layers, bottom first, maps and masks as node positions.
    pub layers: Vec<GraphLayer>,
    /// A Multi/Sub-Object's slots, in order.
    pub slots: Vec<GraphSlot>,
    /// What could not be read: property names the table has that the file did not give, or a note
    /// that the class is not in the table at all.
    pub unread: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphLayer {
    pub map: Option<usize>,
    pub mask: Option<usize>,
    pub enabled: bool,
    pub mask_enabled: bool,
    pub blend_mode: i32,
    pub opacity: f32,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphSlot {
    /// The material id it answers to, 0-based (Max shows it plus one).
    pub id: u16,
    pub name: Option<String>,
    pub enabled: bool,
    /// Its material, as a node position.
    pub material: Option<usize>,
}

/// Multi/Sub-Object: its sub-materials are tables in its block, not named slots.
const MULTI_SUB_OBJECT: (u32, u32) = (0x200, 0);
const MATERIAL_SUPER_CLASS: u32 = 0xc00;
/// A 3D map's placement (StandardXYZGen).
const XYZGEN_SUPER_CLASS: u32 = 0xc30;
/// A map's output settings (StandardTextureOutput).
const TEXOUT_SUPER_CLASS: u32 = 0xc40;

impl Scene {
    /// The graph under material (or map) `root`: the root first, then each node in the order it is
    /// first reached, every object once. `None` when `root` is not an object.
    pub fn material_graph(&self, root: usize, assets: &[Asset]) -> Option<Vec<GraphNode>> {
        self.class_of(root)?;
        let mut position: HashMap<usize, usize> = HashMap::new();
        let mut order: Vec<usize> = Vec::new();
        let mut at = |object: usize, order: &mut Vec<usize>| -> usize {
            *position.entry(object).or_insert_with(|| {
                order.push(object);
                order.len() - 1
            })
        };
        at(root, &mut order);
        let mut nodes: Vec<GraphNode> = Vec::new();
        let mut next = 0;
        while next < order.len() {
            let index = order[next];
            next += 1;
            // A reference to an object outside the class directory (some files have them) is kept as a note.
            let Some(class) = self.class_of(index) else {
                nodes.push(GraphNode {
                    index,
                    class: String::new(),
                    script_class: None,
                    class_id: (0, 0),
                    super_class: 0,
                    name: None,
                    params: Vec::new(),
                    maps: Vec::new(),
                    file: None,
                    coords: None,
                    output: None,
                    layers: Vec::new(),
                    slots: Vec::new(),
                    unread: vec!["an object outside the class directory: not read".into()],
                });
                continue;
            };
            let props = self.properties(index, assets);
            let known = PARAM_NAMES.iter().any(|r| r.0 == class.class_id && r.1 == class.super_class_id);
            let mut node = GraphNode {
                index,
                class: class.name.clone(),
                script_class: SCRIPT_NAMES.iter().find(|r| r.0 == class.class_id && r.1 == class.super_class_id).map(|r| r.2),
                class_id: class.class_id,
                super_class: class.super_class_id,
                name: self.name_of(index),
                params: Vec::new(),
                maps: Vec::new(),
                file: None,
                coords: None,
                output: None,
                layers: Vec::new(),
                slots: Vec::new(),
                unread: Vec::new(),
            };
            match props {
                Some(p) => {
                    node.params = p.values;
                    node.maps = p.maps.into_iter().map(|(name, object)| (name, at(object, &mut order))).collect();
                    node.file = p.file;
                    node.coords = p.coords.map(|c| at(c, &mut order));
                    node.layers = p
                        .layers
                        .into_iter()
                        .map(|l| GraphLayer {
                            map: l.map.map(|m| at(m, &mut order)),
                            mask: l.mask.map(|m| at(m, &mut order)),
                            enabled: l.enabled,
                            mask_enabled: l.mask_enabled,
                            blend_mode: l.blend_mode,
                            opacity: l.opacity,
                            name: l.name,
                        })
                        .collect();
                    node.unread = p.unread.into_iter().map(str::to_string).collect();
                }
                None if known => node.unread.push("none of its properties could be read".into()),
                None => {}
            }
            if !known && !(class.class_id == MULTI_SUB_OBJECT && class.super_class_id == MATERIAL_SUPER_CLASS) {
                node.unread.push(format!("{}: not in the property table, so its properties are not read", class.name));
            }
            // A 3D map's placement and any map's output settings: objects of their own, by superclass.
            let by_super = |s: u32| self.references(index).into_iter().map(|(_, r)| r).find(|&r| self.class_of(r).is_some_and(|c| c.super_class_id == s));
            if node.coords.is_none()
                && let Some(c) = by_super(XYZGEN_SUPER_CLASS)
            {
                node.coords = Some(at(c, &mut order));
            }
            if let Some(o) = by_super(TEXOUT_SUPER_CLASS) {
                node.output = Some(at(o, &mut order));
            }
            if class.class_id == MULTI_SUB_OBJECT && class.super_class_id == MATERIAL_SUPER_CLASS {
                node.slots = self
                    .multi_slot_objects(index)
                    .into_iter()
                    .map(|(id, name, enabled, material)| GraphSlot { id, name, enabled, material: material.map(|m| at(m, &mut order)) })
                    .collect();
            }
            nodes.push(node);
        }
        Some(nodes)
    }
}
