//! A scene as glTF 2.0 (a binary `.glb`), for tools outside three.js: every node with its own
//! transform under its parent, what each node draws (its evaluated mesh, one primitive per
//! material id) under a child that applies the object offset, physically based materials with
//! their maps as image URIs, cameras, and point, spot and directional lights
//! (`KHR_lights_punctual`).
//!
//! Max is Z up and glTF Y up: a root node turns the scene −90° about X. Units are Max's own (the
//! system unit is not read yet), metres to glTF. A camera's horizontal field of view is kept, with
//! the aspect of Max's default output (640 × 480) for the vertical one glTF wants. Area and dome
//! lights, which glTF has no punctual form for, are listed in the node's `extras`.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::assets::Asset;
use crate::lights::LightKind;
use crate::materials::Material;
use crate::scene::{Node, Scene};

/// The aspect assumed for a camera's vertical field of view: Max's default output, 640 × 480.
const ASPECT: f32 = 4.0 / 3.0;

/// The binary buffer being filled, and the accessors and buffer views over it.
#[derive(Default)]
struct Buffers {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Buffers {
    /// Appends `bytes` (padded to 4) as a buffer view and returns its index.
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let mut view = json!({ "buffer": 0, "byteOffset": offset, "byteLength": bytes.len() });
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.views.push(view);
        self.views.len() - 1
    }

    /// Floats as an accessor of `n`-component vectors, with the bounds glTF requires on positions.
    fn floats(&mut self, values: &[f32], n: usize, bounds: bool) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34962));
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][n - 1];
        let mut accessor = json!({ "bufferView": view, "componentType": 5126, "count": values.len() / n, "type": kind });
        if bounds && !values.is_empty() {
            let column = |k: usize| values.iter().skip(k).step_by(n).copied();
            accessor["min"] = json!((0..n).map(|k| column(k).fold(f32::INFINITY, f32::min)).collect::<Vec<_>>());
            accessor["max"] = json!((0..n).map(|k| column(k).fold(f32::NEG_INFINITY, f32::max)).collect::<Vec<_>>());
        }
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    fn indices(&mut self, values: &[u32]) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34963));
        self.accessors.push(json!({ "bufferView": view, "componentType": 5125, "count": values.len(), "type": "SCALAR" }));
        self.accessors.len() - 1
    }
}

/// The glTF material for a Max one, made once and shared.
struct Materials<'a> {
    list: Vec<Value>,
    textures: Vec<Value>,
    images: Vec<Value>,
    by_index: HashMap<usize, usize>,
    image_of: HashMap<String, usize>,
    assets: &'a [Asset],
}

impl Materials<'_> {
    fn get(&mut self, m: &Material) -> Option<usize> {
        if !m.read || !m.slots.is_empty() {
            return None;
        }
        if let Some(&i) = self.by_index.get(&m.index) {
            return Some(i);
        }
        let mut pbr = json!({
            "baseColorFactor": [m.color[0], m.color[1], m.color[2], m.opacity],
            "metallicFactor": m.metalness,
            "roughnessFactor": m.roughness,
        });
        if let Some(map) = &m.color_map
            && let Some(path) = map.resolved.clone().or_else(|| map.path.clone())
        {
            let image = *self.image_of.entry(path.clone()).or_insert_with(|| {
                // The file's name as the URI, so a reader finds the maps beside the .glb; the path as
                // stored stays in `extras`.
                let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).replace(' ', "%20");
                self.images.push(json!({ "uri": file, "name": map.name, "extras": { "path": path } }));
                self.images.len() - 1
            });
            self.textures.push(json!({ "source": image, "sampler": 0 }));
            let mut info = json!({ "index": self.textures.len() - 1 });
            if map.channel > 1 {
                info["texCoord"] = json!(map.channel - 1);
            }
            if map.tiling != [1.0, 1.0] || map.offset != [0.0, 0.0] || map.angle != 0.0 {
                info["extensions"] = json!({ "KHR_texture_transform": { "scale": map.tiling, "offset": [-map.offset[0] * map.tiling[0], -map.offset[1] * map.tiling[1]], "rotation": map.angle } });
            }
            pbr["baseColorTexture"] = info;
            // With a map, Max ignores the colour swatch.
            pbr["baseColorFactor"] = json!([1.0, 1.0, 1.0, m.opacity]);
        }
        let mut material = json!({ "name": m.name, "pbrMetallicRoughness": pbr });
        if m.emissive != [0.0; 3] {
            let peak = m.emissive.iter().copied().fold(0.0f32, f32::max);
            material["emissiveFactor"] = json!(m.emissive.map(|c| c / peak.max(1.0)));
            if peak > 1.0 {
                material["extensions"] = json!({ "KHR_materials_emissive_strength": { "emissiveStrength": peak } });
            }
        }
        if m.opacity < 1.0 {
            material["alphaMode"] = json!("BLEND");
        }
        self.list.push(material);
        let i = self.list.len() - 1;
        self.by_index.insert(m.index, i);
        Some(i)
    }
}

/// glTF's column-major matrix for one written as rows x, y, z and the position (a point as a row
/// vector, as Max writes them): the rows become the columns.
fn column_major([x, y, z, t]: [[f32; 3]; 4]) -> [f32; 16] {
    [x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, t[0], t[1], t[2], 1.0]
}

impl Scene {
    /// The scene as a `.glb`: what the reader draws, in glTF 2.0.
    pub fn to_glb(&self, assets: &[Asset]) -> Vec<u8> {
        let nodes = self.nodes();
        let mut buffers = Buffers::default();
        let mut materials =
            Materials { list: Vec::new(), textures: Vec::new(), images: Vec::new(), by_index: HashMap::new(), image_of: HashMap::new(), assets };
        let mut out_nodes: Vec<Value> = Vec::new();
        let mut meshes: Vec<Value> = Vec::new();
        let mut cameras: Vec<Value> = Vec::new();
        let mut lights: Vec<Value> = Vec::new();
        // Each Max node's glTF node, and its children's.
        let mut index_of: HashMap<usize, usize> = HashMap::new();
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        for node in &nodes {
            let mut gltf = json!({ "name": node.name });
            if let Some(t) = node.transform {
                gltf["matrix"] = json!(column_major(t.matrix()));
            }
            let mut extras = serde_json::Map::new();
            let mut own_children = Vec::new();
            if let Some(mesh) = self.gltf_mesh(node, &mut buffers, &mut materials) {
                meshes.push(mesh);
                own_children.push(out_nodes.len() + 1 + own_children.len());
                let [x, y, z, w] = node.object_offset.rotation;
                // Max's quaternions turn the other way (see `quaternion_rows`).
                let offset = json!({ "name": format!("{} (object offset)", node.name), "mesh": meshes.len() - 1, "translation": node.object_offset.position, "rotation": [-x, -y, -z, w], "scale": node.object_offset.scale });
                // The offset node is pushed right after this one, below.
                extras.insert("offsetNode".into(), offset);
            }
            if let Some(camera) = self.camera(node) {
                let yfov = 2.0 * ((camera.fov / 2.0).tan() / ASPECT).atan();
                let mut perspective = json!({ "yfov": yfov, "aspectRatio": ASPECT, "znear": camera.clip.map_or(0.1, |c| c[0].max(1e-3)) });
                if let Some(c) = camera.clip {
                    perspective["zfar"] = json!(c[1]);
                }
                cameras.push(json!({ "name": node.name, "type": "perspective", "perspective": perspective, "extras": { "horizontalFov": camera.fov, "class": camera.class } }));
                gltf["camera"] = json!(cameras.len() - 1);
            }
            if let Some(light) = self.light(node).filter(|l| l.on) {
                let kind = match light.kind {
                    LightKind::Point => Some("point"),
                    LightKind::Spot => Some("spot"),
                    LightKind::Directional => Some("directional"),
                    _ => None,
                };
                match kind {
                    Some(kind) => {
                        let mut l = json!({ "name": node.name, "type": kind, "color": light.color, "intensity": light.intensity });
                        if let (Some([hotspot, falloff]), "spot") = (light.cone, kind) {
                            l["spot"] = json!({ "innerConeAngle": hotspot / 2.0, "outerConeAngle": falloff / 2.0 });
                        }
                        lights.push(l);
                        gltf["extensions"] = json!({ "KHR_lights_punctual": { "light": lights.len() - 1 } });
                    }
                    None => {
                        extras.insert("light".into(), json!({ "kind": format!("{:?}", light.kind).to_lowercase(), "color": light.color, "intensity": light.intensity, "units": light.units, "size": light.size }));
                    }
                }
            }
            let offset = extras.remove("offsetNode");
            if !extras.is_empty() {
                gltf["extras"] = Value::Object(extras);
            }
            if !own_children.is_empty() {
                gltf["children"] = json!(own_children);
            }
            index_of.insert(node.index, out_nodes.len());
            out_nodes.push(gltf);
            if let Some(offset) = offset {
                out_nodes.push(offset);
            }
        }
        // Children under their parents; top-level nodes under the root that turns Z up into Y up.
        let mut top = Vec::new();
        for node in &nodes {
            let me = index_of[&node.index];
            match node.parent.and_then(|p| index_of.get(&p)) {
                Some(&parent) => children.entry(parent).or_default().push(me),
                None => top.push(me),
            }
        }
        for (parent, kids) in children {
            let list = out_nodes[parent]["children"].as_array().cloned().unwrap_or_default();
            out_nodes[parent]["children"] = json!(list.into_iter().chain(kids.into_iter().map(Value::from)).collect::<Vec<_>>());
        }
        let half = std::f32::consts::FRAC_1_SQRT_2;
        out_nodes.push(json!({ "name": "3ds Max scene (Z up)", "rotation": [-half, 0.0, 0.0, half], "children": top }));
        let root = out_nodes.len() - 1;

        let written = Value::Array(materials.list.clone()).to_string();
        let used: Vec<&str> = ["KHR_texture_transform", "KHR_materials_emissive_strength"]
            .into_iter()
            .filter(|e| written.contains(e))
            .chain((!lights.is_empty()).then_some("KHR_lights_punctual"))
            .collect();
        let mut doc = json!({
            "asset": { "version": "2.0", "generator": "open-formats-max" },
            "scene": 0,
            "scenes": [{ "nodes": [root] }],
            "nodes": out_nodes,
            "meshes": meshes,
            "materials": materials.list,
            "textures": materials.textures,
            "images": materials.images,
            "samplers": [{ "wrapS": 10497, "wrapT": 10497 }],
            "cameras": cameras,
            "accessors": buffers.accessors,
            "bufferViews": buffers.views,
            "buffers": [{ "byteLength": buffers.bin.len() }],
            "extensionsUsed": used,
        });
        if !lights.is_empty() {
            doc["extensions"] = json!({ "KHR_lights_punctual": { "lights": lights } });
        }
        // glTF wants no empty arrays.
        if let Some(map) = doc.as_object_mut() {
            map.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
        }
        glb(&doc.to_string(), &buffers.bin)
    }

    /// A node's evaluated mesh as a glTF mesh: one primitive per material id.
    fn gltf_mesh(&self, node: &Node, buffers: &mut Buffers, materials: &mut Materials<'_>) -> Option<Value> {
        let evaluated = self.evaluate(node)?;
        let b = evaluated.mesh.render_buffers();
        if b.triangles.is_empty() {
            return None;
        }
        let material = self.node_material(node, materials.assets);
        let position = buffers.floats(&b.positions, 3, true);
        let normal = buffers.floats(&b.normals, 3, false);
        let mut attributes = json!({ "POSITION": position, "NORMAL": normal });
        if let Some(uvs) = &b.uvs {
            attributes["TEXCOORD_0"] = json!(buffers.floats(&flip_v(uvs), 2, false));
        }
        for (channel, uvs) in &b.channels {
            attributes[format!("TEXCOORD_{}", channel - 1)] = json!(buffers.floats(&flip_v(uvs), 2, false));
        }
        let primitives: Vec<Value> = b
            .groups
            .iter()
            .map(|&[start, count, id]| {
                let indices = buffers.indices(&b.triangles[start as usize..(start + count) as usize]);
                let mut p = json!({ "attributes": attributes, "indices": indices });
                let chosen = material.as_ref().and_then(|m| if m.slots.is_empty() { Some(m) } else { m.for_id(id as u16) });
                if let Some(i) = chosen.and_then(|m| materials.get(m)) {
                    p["material"] = json!(i);
                }
                p
            })
            .collect();
        Some(json!({ "name": node.name, "primitives": primitives }))
    }
}

/// glTF's UVs run down from the top of the image; Max's run up from the bottom.
fn flip_v(uvs: &[f32]) -> Vec<f32> {
    uvs.as_chunks::<2>().0.iter().flat_map(|&[u, v]| [u, 1.0 - v]).collect()
}

/// A `.glb`: the 12-byte header, the JSON chunk (padded with spaces) and the binary chunk.
fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut text = json.as_bytes().to_vec();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let mut data = bin.to_vec();
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    let total = 12 + 8 + text.len() + 8 + data.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&data);
    out
}
