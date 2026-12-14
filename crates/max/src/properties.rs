//! Every named property of an object, as MAXScript names and shows it: the values of its
//! ParamBlock2 entries and the texture maps in its map slots, through the table `param_names.rs`
//! (found by a MAXScript that sets each parameter in turn, booleans included). One reading serves any class the
//! table knows: a VRayMtl's IOR and bump, a VRayMtlWrapper's matte and shadow flags, a VRayLight's
//! units and invisibility, a Physical camera's lens shift, an Output or Color Correction map.
//! A renderer reads the names it knows (Chaos and Autodesk document them per class).

use crate::assets::Asset;
use crate::materials::{TEXTURE_SUPER_CLASS, UVGEN_SUPER_CLASS};
use crate::param_names::{PARAM_NAMES, UNPLACED};
use crate::scene::Scene;

/// A StandardUVGen's map channel, outside its parameter block.
const UVGEN_MAP_CHANNEL: u16 = 0x900b;

/// A property's value, as MAXScript gives it: angles in degrees, percentages as percentages,
/// colours 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Float(f32),
    Int(i32),
    Bool(bool),
    Color([f32; 3]),
}

/// An object's named properties.
#[derive(Debug, Clone, PartialEq)]
pub struct Properties {
    /// Object number in `Scene`.
    pub index: usize,
    pub class: String,
    pub super_class: u32,
    pub name: Option<String>,
    /// In the table's order (by parameter block and id).
    pub values: Vec<(&'static str, Value)>,
    /// The texture maps in the object's map slots, by property name, as object numbers.
    pub maps: Vec<(&'static str, usize)>,
    /// For a map that holds a file (a Bitmap, a VRayBitmap): the path as stored and where Max
    /// found it (empty when missing).
    pub file: Option<(String, String)>,
    /// For a map placed by UV coordinates: its placement object (a StandardUVGen, whose own
    /// properties give tiling, offset, angle and map channel).
    pub coords: Option<usize>,
    /// A Composite map's layers, bottom first.
    pub layers: Vec<CompositeLayer>,
    /// Properties the table names for this class that were not found or could not be read.
    pub unread: Vec<&'static str>,
}

/// One layer of a Composite map: its map and mask (object numbers), whether each is on, its
/// blend mode (MAXScript's `blendMode`: 0 Normal, 5 Multiply, …), opacity (0 to 100) and name.
#[derive(Debug, Clone, PartialEq)]
pub struct CompositeLayer {
    pub map: Option<usize>,
    pub mask: Option<usize>,
    pub enabled: bool,
    pub mask_enabled: bool,
    pub blend_mode: i32,
    pub opacity: f32,
    pub name: Option<String>,
}

/// The Composite map, whose layers are tables in its parameter block.
const COMPOSITE: (u32, u32) = (0x280, 0);

impl Scene {
    /// The named properties of object `index`; `None` when its class is not in the table and it
    /// has no file or placement either.
    pub fn properties(&self, index: usize, assets: &[Asset]) -> Option<Properties> {
        let class = self.class_of(index)?;
        let rows = PARAM_NAMES.iter().filter(|row| row.0 == class.class_id && row.1 == class.super_class_id);
        let mut values = Vec::new();
        let mut maps = Vec::new();
        let mut unread = Vec::new();
        for &(_, _, block_slot, id, name, how) in rows {
            if how == "map" || how == "own map" {
                if let Some(map) = self.map(index, name) {
                    maps.push((name, map));
                }
                continue;
            }
            let Some(p) = self.reference(index, block_slot).and_then(|b| self.param_block(b)).and_then(|ps| ps.into_iter().find(|p| p.index == id)) else {
                unread.push(name);
                continue;
            };
            let value = match how {
                "float" => Value::Float(p.float()),
                "angle" => Value::Float(p.float().to_degrees()),
                "percent" => Value::Float(p.float() * 100.0),
                "int" => Value::Int(p.int()),
                "bool" => Value::Bool(p.int() == 1 || p.float() == 1.0),
                "color" => match p.color() {
                    Some([r, g, b, _]) => Value::Color([r, g, b]),
                    None => {
                        unread.push(name);
                        continue;
                    }
                },
                _ => {
                    unread.push(name);
                    continue;
                }
            };
            values.push((name, value));
        }
        // A UV placement (StandardUVGen) keeps its map channel in its own chunk `0x900b`, not in
        // its parameter block (`param-ids` scene: 4 where `mapChannel` was set to 4).
        if class.super_class_id == UVGEN_SUPER_CLASS
            && let Some(channel) = self
                .object(index)
                .and_then(|o| o.children().iter().find(|c| c.id == UVGEN_MAP_CHANNEL))
                .and_then(|c| c.data(self.bytes()))
                .and_then(|d| d.get(..4)?.try_into().ok())
                .map(i32::from_le_bytes)
        {
            values.push(("mapChannel", Value::Int(channel)));
        }
        // And what the oracle stamped on this class that the table could not place.
        unread.extend(UNPLACED.iter().filter(|r| r.0 == class.class_id && r.1 == class.super_class_id).map(|r| r.2));
        let file = self.references(index).into_iter().find_map(|(_, r)| self.find_asset(r, assets)).map(|a| (a.path.clone(), a.resolved.clone()));
        let coords = self.references(index).into_iter().map(|(_, r)| r).find(|&r| self.class_of(r).is_some_and(|c| c.super_class_id == UVGEN_SUPER_CLASS));
        let layers = if (class.class_id, class.super_class_id) == (COMPOSITE, TEXTURE_SUPER_CLASS) { self.composite_layers(index) } else { Vec::new() };
        if values.is_empty() && maps.is_empty() && file.is_none() && coords.is_none() && layers.is_empty() && unread.is_empty() {
            return None;
        }
        Some(Properties {
            index,
            class: class.name.clone(),
            super_class: class.super_class_id,
            name: self.name_of(index),
            values,
            maps,
            file,
            coords,
            layers,
            unread,
        })
    }

    /// A Composite map's layers. Its block (reference 0) keeps one table per layer property: 1
    /// `mapEnabled`, 3 `maskEnabled`, 5 `blendMode`, 6 `layerName`, 8 `opacity`, and 9 and 10 the
    /// map and mask lists, whose maps are the block's own references, the layers' maps first and
    /// then their masks (a two-layer Composite: maps at 0 and 1, the second layer's mask at 3;
    /// opacity 100 and 40, blend 0 and 5, names Base and Shade, masks off and on, as set).
    fn composite_layers(&self, index: usize) -> Vec<CompositeLayer> {
        let Some(block_index) = self.reference(index, 0) else { return Vec::new() };
        let Some(block) = self.param_block(block_index) else { return Vec::new() };
        let table = |id: u16| block.iter().find(|p| p.index == id);
        let count = table(9).map_or(0, |p| p.table_len());
        let ints = |id: u16| table(id).map(|p| p.table_ints()).unwrap_or_default();
        let (enabled, mask_enabled, blend, opacity) = (ints(1), ints(3), ints(5), ints(8));
        let names = table(6).map(|p| p.table_strings()).unwrap_or_default();
        (0..count)
            .map(|k| CompositeLayer {
                map: self.reference(block_index, k as u32),
                mask: self.reference(block_index, (count + k) as u32),
                enabled: enabled.get(k).is_none_or(|&v| v != 0),
                mask_enabled: mask_enabled.get(k).is_some_and(|&v| v != 0),
                blend_mode: blend.get(k).copied().unwrap_or(0),
                opacity: opacity.get(k).map_or(100.0, |&v| f32::from_bits(v as u32)),
                name: names.get(k).cloned().flatten(),
            })
            .collect()
    }
}

impl Properties {
    /// A property's value by name (any case).
    pub fn get(&self, name: &str) -> Option<Value> {
        self.values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|&(_, v)| v)
    }

    /// The map in a map slot, by name (any case).
    pub fn map(&self, name: &str) -> Option<usize> {
        self.maps.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|&(_, m)| m)
    }
}
