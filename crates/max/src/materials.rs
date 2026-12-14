//! Materials, read by property name through the generated table in `param_names.rs`.
//!
//! A node's material is its reference slot 3. Read so far: Physical Material, VRayMtl and
//! VRayLightMtl, turned into one physically based description; Multi/Sub-Object, with a material
//! per slot; and materials that wrap another (VRay2SidedMtl, VRayMtlWrapper, VRayOverrideMtl,
//! VRayBlendMtl), shown as the material they wrap. Other classes come back with their class and
//! name, and `read: false`.

use crate::assets::Asset;
use crate::openpbr::{OpenPbr, openpbr_from_plain};
use crate::param_names::PARAM_NAMES;
use crate::primitives::Param;
use crate::scene::{Node, Scene};

pub mod class_ids {
    pub const PHYSICAL_MATERIAL: (u32, u32) = (0x3d6b_1cec, 0xdead_c001);
    pub const VRAY_MTL: (u32, u32) = (0x37bf_3f2f, 0x7034_695c);
    pub const VRAY_LIGHT_MTL: (u32, u32) = (0x7ccf_263e, 0x3f5b_39b9);
    pub const MULTI_SUB_OBJECT: (u32, u32) = (0x200, 0);
    pub const VRAY_2SIDED_MTL: (u32, u32) = (0x6066_686a, 0x1173_1b4b);
    pub const VRAY_MTL_WRAPPER: (u32, u32) = (0x4095_17df, 0x3a5f_44b6);
    pub const VRAY_OVERRIDE_MTL: (u32, u32) = (0x15d2_0e6b, 0x54e2_17eb);
    pub const VRAY_BLEND_MTL: (u32, u32) = (0x3da0_041b, 0x0f43_6e31);
    pub const BLEND: (u32, u32) = (592, 0);
    pub const CORONA_MTL: (u32, u32) = (0x70be_6506, 0x4489_31dd);
    pub const CORONA_LIGHT_MTL: (u32, u32) = (0x53b7_717a, 0x500d_5093);
    pub const CORONA_LAYERED_MTL: (u32, u32) = (0x6548_6584, 0x8425_554e);
    pub const DOUBLE_SIDED: (u32, u32) = (528, 0);
    pub const TOP_BOTTOM: (u32, u32) = (256, 0);
    pub const SHELL: (u32, u32) = (597, 0);
    pub const BITMAP: (u32, u32) = (0x240, 0);
    pub const STANDARD: (u32, u32) = (0x2, 0);
    pub const OPENPBR: (u32, u32) = (0xf155_1e33, 0x37fb_1337);
}

/// A shader object's superclass (a Standard material's Blinn, Phong, Metal…).
const SHADER_SUPER_CLASS: u32 = 0x10b0;

const NODE_MATERIAL_SLOT: u32 = 3;
const MATERIAL_SUPER_CLASS: u32 = 0xc00;
pub(crate) const TEXTURE_SUPER_CLASS: u32 = 0xc10;
pub(crate) const UVGEN_SUPER_CLASS: u32 = 0xc20;
/// How deep materials may nest (a Multi/Sub-Object in a wrapper in a Multi/Sub-Object…).
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// Object number in `Scene`.
    pub index: usize,
    pub name: Option<String>,
    pub class: String,
    /// Whether the properties below were read; false for material classes not read yet.
    pub read: bool,
    /// When this material shows another (a wrapper such as VRay2SidedMtl), that one's class: the
    /// values below are its.
    pub shown_as: Option<String>,
    /// Base colour, linear 0 to 1, times the base weight.
    pub color: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
    /// 1 minus the transparency.
    pub opacity: f32,
    /// Emission colour times its weight.
    pub emissive: [f32; 3],
    pub color_map: Option<Texture>,
    /// The whole material as OpenPBR's inputs: a read class's values and maps, whichever class it was.
    pub openpbr: Option<OpenPbr>,
    /// A Multi/Sub-Object's slots, in order. A face whose material id matches a slot's `id` takes
    /// its material; ids that match none wrap around the slots, as in Max.
    pub slots: Vec<MaterialSlot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaterialSlot {
    /// The material id the slot answers to, 0-based (Max's interface shows it plus one).
    pub id: u16,
    pub name: Option<String>,
    /// Whether the slot is switched on.
    pub enabled: bool,
    pub material: Option<Material>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    pub index: usize,
    pub name: Option<String>,
    /// The texture map's class; the file below may come from a Bitmap further down its tree.
    pub class: String,
    /// The file as the scene names it, and where Max found it (empty if it did not).
    pub path: Option<String>,
    pub resolved: Option<String>,
    /// The placement of the map that holds the file (its StandardUVGen): how often it repeats
    /// across U and V, how far it is moved, and its turn about W in radians.
    pub tiling: [f32; 2],
    pub offset: [f32; 2],
    pub angle: f32,
    /// The map channel it reads (1 the UVs).
    pub channel: u16,
    /// How strongly the material uses it, 1 at full strength (V-Ray's map multiplier, a Physical Material's bump amount).
    pub amount: f32,
}

impl Material {
    /// The material a face with this material id shows.
    pub fn for_id(&self, id: u16) -> Option<&Material> {
        if self.slots.is_empty() {
            return Some(self);
        }
        let slot = self.slots.iter().find(|s| s.id == id).or_else(|| self.slots.get(id as usize % self.slots.len()))?;
        slot.material.as_ref().filter(|_| slot.enabled)
    }
}

impl Scene {
    /// A property of a ParamBlock2-based object, by the name MAXScript gives it (any case).
    pub fn param(&self, object: usize, name: &str) -> Option<Param> {
        let class = self.class_of(object)?;
        let &(_, _, block_slot, id, _, _) = PARAM_NAMES
            .iter()
            .find(|row| row.0 == class.class_id && row.1 == class.super_class_id && row.4.eq_ignore_ascii_case(name) && row.5 != "map" && row.5 != "own map")?;
        self.param_block(self.reference(object, block_slot)?)?.into_iter().find(|p| p.index == id)
    }

    /// The texture map in a map property, by name (any case).
    pub fn map(&self, object: usize, name: &str) -> Option<usize> {
        let class = self.class_of(object)?;
        let &(_, _, slot, ref_slot, _, how) = PARAM_NAMES.iter().find(|row| {
            row.0 == class.class_id && row.1 == class.super_class_id && row.4.eq_ignore_ascii_case(name) && (row.5 == "map" || row.5 == "own map")
        })?;
        if how == "own map" {
            return self.reference(object, slot);
        }
        self.reference(self.reference(object, slot)?, u32::from(ref_slot))
    }

    pub fn node_material(&self, node: &Node, assets: &[Asset]) -> Option<Material> {
        self.material(self.reference(node.index, NODE_MATERIAL_SLOT)?, assets, 0)
    }

    /// Reads one material, following the materials it holds.
    pub fn material(&self, index: usize, assets: &[Asset], depth: usize) -> Option<Material> {
        let class = self.class_of(index)?;
        if class.super_class_id != MATERIAL_SUPER_CLASS {
            return None;
        }
        let mut material = Material {
            index,
            name: self.name_of(index),
            class: class.name.clone(),
            read: false,
            shown_as: None,
            color: [0.8; 3],
            roughness: 0.5,
            metalness: 0.0,
            opacity: 1.0,
            emissive: [0.0; 3],
            color_map: None,
            openpbr: None,
            slots: Vec::new(),
        };
        if depth > MAX_DEPTH {
            return Some(material);
        }
        let float = |name| self.param(index, name).map(|p| p.float());
        let color = |name| self.param(index, name).and_then(|p| p.color()).map(|c| [c[0], c[1], c[2]]);
        match class.class_id {
            class_ids::OPENPBR => {
                let pbr = self.read_openpbr(index, assets);
                material.color = pbr.base_color.map(|c| c * pbr.base_weight);
                material.roughness = pbr.specular_roughness;
                material.metalness = pbr.base_metalness;
                material.opacity = 1.0 - pbr.transmission_weight;
                material.emissive = pbr.emission_color.map(|c| c * pbr.emission_luminance / 1000.0);
                material.color_map = self.map(index, "base_color_map").map(|map| self.texture(map, assets));
                material.openpbr = Some(pbr);
                material.read = true;
            }
            class_ids::PHYSICAL_MATERIAL => {
                let weight = float("base_weight").unwrap_or(1.0);
                material.color = color("base_color").unwrap_or([0.8; 3]).map(|c| c * weight);
                material.roughness = float("roughness").unwrap_or(0.0);
                material.metalness = float("metalness").unwrap_or(0.0);
                material.opacity = 1.0 - float("transparency").unwrap_or(0.0);
                let emission = float("emission").unwrap_or(0.0);
                material.emissive = color("emit_color").unwrap_or([1.0; 3]).map(|c| c * emission);
                material.color_map = self.map(index, "base_color_map").map(|map| self.texture(map, assets));
                material.openpbr = Some(self.openpbr_from_physical(index, assets));
                material.read = true;
            }
            // Standard (Legacy): its colours, gloss and self-illumination are its shader's (Blinn's
            // rows in the table, stored as fractions), its opacity is its own block 4 entry 1 (a
            // fraction: 0.7 for 70 %, the table's `opacity` row as a percentage), and its maps sit in its
            // Texmaps object (reference 1) as pairs, amount then map: the diffuse map, slot 1, is
            // reference 3. Evidence: standard-material-2027.
            class_ids::STANDARD => {
                let shader =
                    self.references(index).into_iter().map(|(_, r)| r).find(|&r| self.class_of(r).is_some_and(|c| c.super_class_id == SHADER_SUPER_CLASS));
                let shaded = |name: &str| shader.and_then(|s| self.param(s, name));
                if let Some(diffuse) = shaded("diffuse_color").and_then(|p| p.color()) {
                    material.color = [diffuse[0], diffuse[1], diffuse[2]];
                    material.roughness = 1.0 - shaded("glossiness").map_or(0.1, |p| p.float()).clamp(0.0, 1.0);
                    material.emissive = if shaded("useSelfIllumColor").is_some_and(|p| p.int() == 1) {
                        shaded("Self_Illum_Color").and_then(|p| p.color()).map_or([0.0; 3], |c| [c[0], c[1], c[2]])
                    } else {
                        let amount = shaded("Self_Illumination").map_or(0.0, |p| p.float());
                        material.color.map(|c| c * amount)
                    };
                    material.read = true;
                }
                if let Some(opacity) = self.reference(index, 4).and_then(|b| self.param_block(b)).and_then(|ps| ps.into_iter().find(|p| p.index == 1)) {
                    material.opacity = opacity.float().clamp(0.0, 1.0);
                }
                material.color_map = self.reference(index, 1).and_then(|maps| self.reference(maps, 3)).map(|map| self.texture(map, assets));
                material.openpbr = material.read.then(|| {
                    let mut pbr = openpbr_from_plain(material.color, material.roughness, 0.0, material.opacity, material.emissive);
                    if let Some(map) = &material.color_map {
                        pbr.maps.push(("base_color", map.clone()));
                    }
                    pbr
                });
            }
            class_ids::VRAY_MTL => {
                // V-Ray's reflection colour is how much it reflects; with none, the surface is matte
                // whatever its glossiness says.
                material.color = color("Diffuse").unwrap_or([0.5; 3]);
                let reflection = luminance(color("Reflection").unwrap_or([0.0; 3]));
                let glossiness = float("reflection_glossiness").unwrap_or(1.0);
                material.roughness = if reflection < 0.02 { 1.0 } else { (1.0 - glossiness).clamp(0.0, 1.0) };
                material.metalness = float("reflection_metalness").unwrap_or(0.0);
                material.opacity = 1.0 - luminance(color("Refraction").unwrap_or([0.0; 3])).clamp(0.0, 1.0);
                let glow = float("selfIllumination_multiplier").unwrap_or(1.0);
                material.emissive = color("selfIllumination").unwrap_or([0.0; 3]).map(|c| c * glow);
                material.color_map = self.map(index, "texmap_diffuse").map(|map| self.texture(map, assets));
                material.openpbr = Some(self.openpbr_from_vray(index, assets));
                material.read = true;
            }
            class_ids::CORONA_MTL => {
                let pbr = self.openpbr_from_corona(index, assets);
                material.color = pbr.base_color.map(|c| c * pbr.base_weight);
                material.roughness = if pbr.specular_weight < 0.02 { 1.0 } else { pbr.specular_roughness };
                material.opacity = (pbr.geometry_opacity * (1.0 - pbr.transmission_weight)).clamp(0.0, 1.0);
                material.emissive = pbr.emission_color.map(|c| c * pbr.emission_luminance / 1000.0);
                material.color_map = pbr.maps.iter().find(|(i, _)| *i == "base_color").map(|(_, t)| t.clone());
                material.openpbr = Some(pbr);
                material.read = true;
            }
            // Corona's light material: its colour times its intensity, glowing.
            class_ids::CORONA_LIGHT_MTL => {
                let c = color("color").unwrap_or([1.0; 3]);
                let intensity = float("intensity").unwrap_or(1.0);
                material.color = c;
                material.emissive = c.map(|v| v * intensity);
                material.roughness = 1.0;
                let switched_off = self.param(index, "texmapOn").is_some_and(|p| p.int() == 0);
                material.color_map = if switched_off { None } else { self.map(index, "texmap").map(|map| self.texture(map, assets)) };
                let mut pbr = openpbr_from_plain([0.0; 3], 1.0, 0.0, 1.0, material.emissive);
                pbr.specular_weight = 0.0;
                if let Some(map) = &material.color_map {
                    pbr.maps.push(("emission_color", map.clone()));
                }
                material.openpbr = Some(pbr);
                material.read = true;
            }
            class_ids::VRAY_LIGHT_MTL => {
                let c = color("color").unwrap_or([1.0; 3]);
                let multiplier = float("multiplier").unwrap_or(1.0);
                material.color = c;
                material.emissive = c.map(|v| v * multiplier);
                material.roughness = 1.0;
                material.color_map = self.map(index, "texmap").map(|map| self.texture(map, assets));
                let mut pbr = openpbr_from_plain([0.0; 3], 1.0, 0.0, 1.0, material.emissive);
                pbr.specular_weight = 0.0;
                if let Some(map) = &material.color_map {
                    pbr.maps.push(("emission_color", map.clone()));
                }
                material.openpbr = Some(pbr);
                material.read = true;
            }
            class_ids::MULTI_SUB_OBJECT => {
                material.slots = self.multi_slots(index, assets, depth);
                material.read = true;
            }
            class_ids::VRAY_2SIDED_MTL
            | class_ids::VRAY_MTL_WRAPPER
            | class_ids::VRAY_OVERRIDE_MTL
            | class_ids::VRAY_BLEND_MTL
            | class_ids::BLEND
            | class_ids::DOUBLE_SIDED
            | class_ids::TOP_BOTTOM
            | class_ids::SHELL
            | class_ids::CORONA_LAYERED_MTL => {
                if let Some(inner) = self.wrapped_material(index).and_then(|m| self.material(m, assets, depth + 1)) {
                    let shown_as = inner.shown_as.clone().unwrap_or_else(|| inner.class.clone());
                    material = Material { index, name: material.name, class: material.class, shown_as: Some(shown_as), ..inner };
                }
            }
            _ => {}
        }
        Some(material)
    }

    /// A Multi/Sub-Object's slots. Its parameter block (reference 0) holds four tables: 0 the
    /// sub-materials, 1 whether each is on, 2 their names, 3 their material ids. Sub-material k
    /// is also the material's own reference k + 1, which is what is read here.
    fn multi_slots(&self, index: usize, assets: &[Asset], depth: usize) -> Vec<MaterialSlot> {
        let Some(block) = self.reference(index, 0).and_then(|b| self.param_block(b)) else { return Vec::new() };
        let table = |id: u16| block.iter().find(|p| p.index == id);
        let ids = table(3).map(|p| p.table_ints()).unwrap_or_default();
        let enabled = table(1).map(|p| p.table_ints()).unwrap_or_default();
        let names = table(2).map(|p| p.table_strings()).unwrap_or_default();
        let count = table(0).map_or(ids.len(), |p| p.table_len());
        (0..count)
            .map(|k| MaterialSlot {
                id: ids.get(k).map_or(k as u16, |&id| id as u16),
                name: names.get(k).cloned().flatten(),
                enabled: enabled.get(k).is_none_or(|&on| on != 0),
                material: self.reference(index, k as u32 + 1).and_then(|m| self.material(m, assets, depth + 1)),
            })
            .collect()
    }

    /// A Multi/Sub-Object's slots as object numbers: (material id, name, on, material).
    pub(crate) fn multi_slot_objects(&self, index: usize) -> Vec<(u16, Option<String>, bool, Option<usize>)> {
        let Some(block) = self.reference(index, 0).and_then(|b| self.param_block(b)) else { return Vec::new() };
        let table = |id: u16| block.iter().find(|p| p.index == id);
        let ids = table(3).map(|p| p.table_ints()).unwrap_or_default();
        let enabled = table(1).map(|p| p.table_ints()).unwrap_or_default();
        let names = table(2).map(|p| p.table_strings()).unwrap_or_default();
        let count = table(0).map_or(ids.len(), |p| p.table_len());
        (0..count)
            .map(|k| {
                (
                    ids.get(k).map_or(k as u16, |&id| id as u16),
                    names.get(k).cloned().flatten(),
                    enabled.get(k).is_none_or(|&on| on != 0),
                    self.reference(index, k as u32 + 1),
                )
            })
            .collect()
    }

    /// The material a wrapper shows: its first material reference, or the first one its parameter
    /// blocks hold (VRayBlendMtl keeps its base material there). VRay2SidedMtl shows its front.
    fn wrapped_material(&self, index: usize) -> Option<usize> {
        let is_material = |r: usize| self.class_of(r).is_some_and(|c| c.super_class_id == MATERIAL_SUPER_CLASS);
        let refs = self.references(index);
        refs.iter().map(|&(_, r)| r).find(|&r| is_material(r)).or_else(|| {
            refs.iter().filter(|&&(_, r)| self.param_block(r).is_some()).flat_map(|&(_, b)| self.references(b)).map(|(_, r)| r).find(|&r| is_material(r))
        })
    }

    /// A texture map; its file is the first Bitmap (or other map with a file) found in its tree,
    /// so a Color Correction or Falloff over a Bitmap still names the image.
    pub(crate) fn texture(&self, index: usize, assets: &[Asset]) -> Texture {
        let class = self.class_of(index).map_or_else(String::new, |c| c.name.clone());
        let mut asset = None;
        let mut placement = None;
        let mut queue = std::collections::VecDeque::from([(index, 0)]);
        let mut seen = std::collections::HashSet::new();
        while let Some((map, level)) = queue.pop_front() {
            if !seen.insert(map) || level > MAX_DEPTH {
                continue;
            }
            if let Some(found) = self.references(map).into_iter().find_map(|(_, block)| self.find_asset(block, assets)) {
                asset = Some(found);
                placement = self.references(map).into_iter().map(|(_, r)| r).find(|&r| self.class_of(r).is_some_and(|c| c.super_class_id == UVGEN_SUPER_CLASS));
                break;
            }
            for (_, r) in self.references(map) {
                if self.class_of(r).is_some_and(|c| c.super_class_id == TEXTURE_SUPER_CLASS) || self.param_block(r).is_some() {
                    queue.push_back((r, level + 1));
                }
            }
        }
        let placed = |name: &str, default: f32| placement.and_then(|p| self.param(p, name)).map_or(default, |p| p.float());
        Texture {
            amount: 1.0,
            index,
            name: self.name_of(index),
            class,
            path: asset.map(|a| a.path.clone()),
            resolved: asset.map(|a| a.resolved.clone()).filter(|r| !r.is_empty()),
            tiling: [placed("U_Tiling", 1.0), placed("V_Tiling", 1.0)],
            offset: [placed("U_Offset", 0.0), placed("V_Offset", 0.0)],
            angle: placed("W_angle", 0.0),
            channel: placement
                .and_then(|p| self.properties(p, &[]))
                .and_then(|p| match p.get("mapChannel") {
                    Some(crate::properties::Value::Int(c)) => u16::try_from(c).ok(),
                    _ => None,
                })
                .unwrap_or(1),
        }
    }

    pub(crate) fn find_asset<'a>(&self, object: usize, assets: &'a [Asset]) -> Option<&'a Asset> {
        let mut stack: Vec<&crate::chunk::Chunk> = self.object(object)?.children().iter().collect();
        while let Some(chunk) = stack.pop() {
            if let Some(data) = chunk.data(self.bytes()) {
                // A Bitmap's block holds the asset id as a 16-byte chunk; other maps keep it at the
                // end of a parameter entry.
                if data.len() >= 16
                    && let Some(asset) = assets.iter().find(|a| data.ends_with(&a.id))
                {
                    return Some(asset);
                }
            } else {
                stack.extend(chunk.children());
            }
        }
        None
    }
}

fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
