//! WebAssembly bindings for `open-formats-max`.
//!
//! Results cross into JavaScript as JSON strings; `packages/max` parses them and gives them types.

use open_formats_max::file::Compression;
use open_formats_max::materials::Material;
use open_formats_max::properties::Value as Prop;
use open_formats_max::scene::{GeometryKind, Scene};
use open_formats_max::sun::{DaylightSaving, SunTime};
use open_formats_max::{Chunk, ChunkBody, MaxFile, chunk};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(message: &str);
}

/// Runs when the module loads: a panic is reported to the console with its message and place,
/// rather than reaching JavaScript as a bare "unreachable". The instance should still be dropped
/// after one: Rust state may be left half-changed.
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| console_error(&format!("open-formats panicked: {info}"))));
}

#[wasm_bindgen]
pub struct MaxDocument {
    file: MaxFile,
    /// The parsed scene, made on first use: parsing a large Scene stream is the slow part, and
    /// every node's geometry needs it.
    scene: std::cell::OnceCell<Scene>,
}

#[wasm_bindgen]
impl MaxDocument {
    /// Opens a whole `.max` file.
    pub fn open(bytes: &[u8]) -> Result<MaxDocument, JsError> {
        Ok(MaxDocument { file: MaxFile::from_bytes(bytes)?, scene: std::cell::OnceCell::new() })
    }

    /// The external files the scene uses (its asset table), as JSON: each one's kind, its path as
    /// stored, and where Max found it when saving (empty when it was missing then).
    pub fn assets(&self) -> String {
        Value::Array(self.file.assets().iter().map(|a| json!({ "kind": a.kind, "path": a.path, "resolved": a.resolved })).collect()).to_string()
    }

    /// The scene as glTF 2.0 (`.glb`): what the reader draws, Y up.
    pub fn glb(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.scene()?.to_glb(&self.file.assets()))
    }

    /// Streams, classes, DLLs and per-class object counts, as JSON.
    pub fn summary(&self) -> Result<String, JsError> {
        let classes = self.file.class_directory()?;
        let dlls = self.file.dll_directory()?;
        let scene_roots = self.file.stream("/Scene").map(|s| chunk::parse(&s.bytes)).transpose()?.unwrap_or_default();
        let scene_root = scene_roots.first();
        let objects = scene_root.map(|r| r.children()).unwrap_or_default();
        let mut counts = vec![0usize; classes.len()];
        let mut outside = 0usize;
        for object in objects {
            match counts.get_mut(object.id as usize) {
                Some(count) => *count += 1,
                None => outside += 1,
            }
        }
        let streams: Vec<Value> = self
            .file
            .streams
            .iter()
            .map(|s| {
                json!({
                    "path": s.path,
                    "compression": match s.compression { Compression::None => "none", Compression::Gzip => "gzip", Compression::Zstd => "zstd" },
                    "storedSize": s.stored_size,
                    "size": s.bytes.len(),
                    "chunked": chunk::parse_stream(&s.bytes).is_ok(),
                })
            })
            .collect();
        let classes: Vec<Value> = classes
            .iter()
            .enumerate()
            .map(|(i, c)| {
                json!({
                    "index": i,
                    "name": c.name,
                    "classId": [c.class_id.0, c.class_id.1],
                    "superClassId": c.super_class_id,
                    "dll": usize::try_from(c.dll_index).ok().and_then(|d| dlls.get(d)).map(|d| d.file.clone()),
                    "objects": counts[i],
                })
            })
            .collect();
        let dlls: Vec<Value> = dlls.iter().map(|d| json!({ "description": d.description, "file": d.file })).collect();
        Ok(json!({
            "streams": streams,
            "sceneRootId": scene_root.map(|r| r.id),
            "objectCount": objects.len(),
            "objectsOutsideDirectory": outside,
            "classes": classes,
            "dlls": dlls,
        })
        .to_string())
    }

    /// The chunk tree of one stream, as JSON. A `0x22xx` wrapper is kept, so offsets match the
    /// stream's bytes.
    pub fn chunks(&self, path: &str) -> Result<String, JsError> {
        let stream = self.file.stream(path).ok_or_else(|| JsError::new(&format!("no stream {path}")))?;
        let chunks = chunk::parse(&stream.bytes)?;
        Ok(Value::Array(chunks.iter().map(chunk_json).collect()).to_string())
    }

    /// The scene's nodes with their parents, transforms and geometry, as JSON. Geometry arrays
    /// come from `positions`, `triangles` and `edges`, by node.
    pub fn nodes(&self) -> Result<String, JsError> {
        let scene = self.scene()?;
        let assets = self.file.assets();
        let nodes: Vec<Value> = scene
            .nodes()
            .iter()
            .map(|node| {
                let evaluated = scene.evaluate(node);
                let material = scene.node_material(node, &assets);
                json!({
                    "index": node.index,
                    "name": node.name,
                    "parent": node.parent,
                    "display": display_json(scene, node),
                    "primitive": scene.base_object(node).and_then(|b| scene.primitive_settings(b)).map(|p| p.to_json()),
                    "transform": node.transform.map(|t| json!({ "position": t.position, "rotation": t.rotation, "scale": t.scale, "matrix": t.matrix() })),
                    "objectOffset": { "position": node.object_offset.position, "rotation": node.object_offset.rotation, "scale": node.object_offset.scale },
                    "object": scene.base_object(node).map(|o| json!({ "index": o, "class": scene.class_of(o).map(|c| c.name.clone()) })),
                    "modifiers": match &evaluated {
                        Some(e) => e.modifiers.iter().map(|m| json!({ "index": m.index, "class": m.class, "applied": m.applied, "reason": m.reason })).collect::<Vec<_>>(),
                        None => scene.modifiers(node).iter().map(|&m| json!({ "index": m, "class": scene.class_of(m).map(|c| c.name.clone()), "applied": false, "reason": "the geometry below it is not read yet" })).collect(),
                    },
                    "material": material.as_ref().map(material_json),
                    "light": scene.light(node).map(|l| json!({
                        "class": l.class,
                        "kind": format!("{:?}", l.kind).to_lowercase(),
                        "on": l.on,
                        "color": l.color,
                        "intensity": l.intensity,
                        "units": l.units,
                        "distance": l.distance,
                        "size": l.size,
                        "cone": l.cone,
                    })),
                    "sun": scene.sun_positioner(node).map(|s| json!({
                        "manual": s.manual,
                        "time": sun_time_json(&s.time),
                        "manualPosition": s.manual_position,
                        "north": s.north,
                        "distance": s.distance,
                        "compassRadius": s.compass_radius,
                        "direction": s.direction,
                        "azimuth": s.angles.azimuth,
                        "altitude": s.angles.altitude,
                    })),
                    "camera": scene.camera(node).map(|c| json!({
                        "class": c.class,
                        "fov": c.fov,
                        "focalLengthMm": c.focal_length_mm,
                        "filmWidthMm": c.film_width_mm,
                        "clip": c.clip,
                    })),
                    // A shape that makes no mesh is drawn as its splines, as Max's viewport shows it.
                    "lines": if evaluated.is_none() {
                        scene.base_object(node).and_then(|b| scene.shape(b)).map(|shape| {
                            shape
                                .splines
                                .iter()
                                .map(|s| json!({ "closed": s.closed, "points": s.points(shape.interpolation).concat() }))
                                .collect::<Vec<_>>()
                        })
                    } else {
                        None
                    },
                    "geometry": evaluated.as_ref().map(|e| &e.mesh).map(|m| json!({
                        "kind": match m.kind { GeometryKind::EditablePoly => "Editable Poly", GeometryKind::EditableMesh => "Editable Mesh", GeometryKind::Primitive(name) => name, GeometryKind::Shape => "Shape" },
                        "source": m.source,
                        "vertices": m.positions.len(),
                        "polygons": m.polygons.len(),
                    })),
                })
            })
            .collect();
        Ok(Value::Array(nodes).to_string())
    }

    /// A node's geometry with its modifiers applied, in the object's own space.
    pub fn geometry(&self, node: usize) -> Result<NodeGeometry, JsError> {
        let scene = self.scene()?;
        let node = scene.node(node).ok_or_else(|| JsError::new(&format!("object {node} is not a node")))?;
        let mesh = scene.evaluate(&node).map(|e| e.mesh).ok_or_else(|| JsError::new(&format!("node {} has no geometry we can read yet", node.name)))?;
        let buffers = mesh.render_buffers();
        Ok(NodeGeometry {
            positions: buffers.positions,
            normals: buffers.normals,
            uvs: buffers.uvs.unwrap_or_default(),
            channel_numbers: buffers.channels.iter().map(|(n, _)| u32::from(*n)).collect(),
            channel_uvs: buffers.channels.into_iter().flat_map(|(_, uvs)| uvs).collect(),
            triangles: buffers.triangles,
            edges: buffers.edges,
            groups: buffers.groups.into_iter().flatten().collect(),
        })
    }

    /// The scene's System Unit Setup as JSON, `{ type, scale, metres }` (`type` one of in, ft, mi, mm, cm, m, km;
    /// `metres` per unit, the two together), or `null` when the file has none.
    pub fn units(&self) -> Result<String, JsError> {
        let scene = self.scene()?;
        Ok(scene.system_unit().map_or(Value::Null, |u| json!({ "type": u.kind, "scale": u.scale, "metres": u.metres })).to_string())
    }

    /// How the scene is organised: its layers (the Layer Explorer's order, the default layer
    /// first), the current layer, and the named selection sets, as JSON. Each node's own layer and
    /// settings are in `nodes`' `display`.
    pub fn organisation(&self) -> Result<String, JsError> {
        let scene = self.scene()?;
        let layers: Vec<Value> = scene
            .layers()
            .iter()
            .map(|l| json!({ "index": l.index, "name": l.name, "parent": l.parent, "hidden": l.hidden, "frozen": l.frozen, "wireColor": l.wire_color, "render": render_json(l.render) }))
            .collect();
        let sets: Vec<Value> = scene.selection_sets().iter().map(|s| json!({ "name": s.name, "nodes": s.nodes })).collect();
        Ok(json!({ "layers": layers, "currentLayer": scene.current_layer(), "selectionSets": sets }).to_string())
    }

    /// The scene's environment, as JSON: `{ physicalSunSky }`, the Physical Sun & Sky's settings when that is the
    /// environment map, else null.
    pub fn environment(&self) -> Result<String, JsError> {
        let scene = self.scene()?;
        let sky = scene.physical_sun_sky().map(|k| {
            json!({
                "sunNode": k.sun_node,
                "globalIntensity": k.global_intensity,
                "haze": k.haze,
                "sunEnabled": k.sun_enabled,
                "sunDiscIntensity": k.sun_disc_intensity,
                "sunGlowIntensity": k.sun_glow_intensity,
                "sunDiscScale": k.sun_disc_scale,
                "skyIntensity": k.sky_intensity,
                "nightColor": k.night_color,
                "nightIntensity": k.night_intensity,
                "horizonHeight": k.horizon_height,
                "horizonBlur": k.horizon_blur,
                "groundColor": k.ground_color,
                "saturation": k.saturation,
                "tint": k.tint,
                "illuminanceModel": k.illuminance_model,
                "perezDiffuseHorizontal": k.perez_diffuse_horizontal,
                "perezDirectNormal": k.perez_direct_normal,
            })
        });
        Ok(json!({ "physicalSunSky": sky }).to_string())
    }

    /// The shape a node's object is, as JSON (what `ModifierStack.fromShape` takes), or `undefined`.
    pub fn shape(&self, node: usize) -> Result<Option<String>, JsError> {
        let scene = self.scene()?;
        let node = scene.node(node).ok_or_else(|| JsError::new(&format!("object {node} is not a node")))?;
        Ok(scene.base_object(&node).and_then(|b| scene.shape(b)).map(|s| s.to_json().to_string()))
    }

    /// A node's modifier stack as an editor holds it: the base mesh, as bytes
    /// `packages/three-modifiers` reads, and each modifier, top first, with its settings in the
    /// JSON shape three-modifiers takes.
    pub fn stack(&self, node: usize) -> Result<NodeStack, JsError> {
        let scene = self.scene()?;
        let node = scene.node(node).ok_or_else(|| JsError::new(&format!("object {node} is not a node")))?;
        let stack = scene.stack(&node).ok_or_else(|| JsError::new(&format!("node {} has no geometry we can read yet", node.name)))?;
        let entries: Vec<Value> = stack
            .modifiers
            .iter()
            .map(|e| {
                json!({
                    "index": e.result.index,
                    "class": e.result.class,
                    "applied": e.result.applied,
                    "reason": e.result.reason,
                    "modifier": e.modifier.as_ref().map(|m| m.to_json()).or_else(|| e.operated.as_ref().map(operated_json)),
                    "inBase": e.in_base,
                })
            })
            .collect();
        // The base travels with Max's edge numbering, so Editable Poly selections count as in Max.
        let base = open_formats_geometry::poly::Poly::with_edges(stack.base.geometry.clone(), stack.base.edges.clone());
        let selection = stack.selection.as_ref().map_or(Value::Null, |s| s.to_json()).to_string();
        Ok(NodeStack { base: base.to_bytes(), modifiers: Value::Array(entries).to_string(), selection })
    }

    /// Every named property of object `index` (a material, texture map, light, camera, modifier or
    /// primitive) as JSON, by the names MAXScript uses: values, the maps in its map slots as object
    /// numbers, a map's file, and its placement object. `null` for a class the table does not know.
    pub fn properties(&self, index: usize) -> Result<String, JsError> {
        let scene = self.scene()?;
        let Some(p) = scene.properties(index, &self.file.assets()) else { return Ok("null".into()) };
        let value = |v: &Prop| match *v {
            Prop::Float(f) => json!(f),
            Prop::Int(i) => json!(i),
            Prop::Bool(b) => json!(b),
            Prop::Color(c) => json!(c),
        };
        Ok(json!({
            "index": p.index,
            "class": p.class,
            "superClass": p.super_class,
            "name": p.name,
            "values": p.values.iter().map(|(n, v)| ((*n).to_string(), value(v))).collect::<serde_json::Map<_, _>>(),
            "maps": p.maps.iter().map(|(n, m)| ((*n).to_string(), json!(m))).collect::<serde_json::Map<_, _>>(),
            "file": p.file.as_ref().map(|(path, resolved)| json!({ "path": path, "resolved": resolved })),
            "coords": p.coords,
            "layers": p.layers.iter().map(|l| json!({ "map": l.map, "mask": l.mask, "enabled": l.enabled, "maskEnabled": l.mask_enabled, "blendMode": l.blend_mode, "opacity": l.opacity, "name": l.name })).collect::<Vec<_>>(),
        })
        .to_string())
    }

    /// The graph under material (or map) `index` as JSON: `{ nodes }`, the root first, each node its class,
    /// its values (`params`) and filled slots (`maps`, as node positions) by MAXScript name, a map's file and
    /// placement node, Composite layers, Multi/Sub-Object slots, and what was not read. `null` when
    /// `index` is not an object.
    #[wasm_bindgen(js_name = materialGraph)]
    pub fn material_graph(&self, index: usize) -> Result<String, JsError> {
        let scene = self.scene()?;
        let Some(nodes) = scene.material_graph(index, &self.file.assets()) else { return Ok("null".into()) };
        let value = |v: &Prop| match *v {
            Prop::Float(f) => json!(f),
            Prop::Int(i) => json!(i),
            Prop::Bool(b) => json!(b),
            Prop::Color(c) => json!(c),
        };
        let nodes: Vec<_> = nodes
            .iter()
            .map(|n| {
                json!({
                    "index": n.index,
                    "class": n.class,
                    "scriptClass": n.script_class,
                    "classId": [n.class_id.0, n.class_id.1],
                    "superClass": n.super_class,
                    "name": n.name,
                    "params": n.params.iter().map(|(k, v)| ((*k).to_string(), value(v))).collect::<serde_json::Map<_, _>>(),
                    "maps": n.maps.iter().map(|(k, at)| ((*k).to_string(), json!(at))).collect::<serde_json::Map<_, _>>(),
                    "file": n.file.as_ref().map(|(path, resolved)| json!({ "path": path, "resolved": resolved })),
                    "coords": n.coords,
                    "output": n.output,
                    "layers": n.layers.iter().map(|l| json!({ "map": l.map, "mask": l.mask, "enabled": l.enabled, "maskEnabled": l.mask_enabled, "blendMode": l.blend_mode, "opacity": l.opacity, "name": l.name })).collect::<Vec<_>>(),
                    "slots": n.slots.iter().map(|s| json!({ "id": s.id, "name": s.name, "enabled": s.enabled, "material": s.material })).collect::<Vec<_>>(),
                    "unread": n.unread,
                })
            })
            .collect();
        Ok(json!({ "nodes": nodes }).to_string())
    }

    fn scene(&self) -> Result<&Scene, JsError> {
        if let Some(scene) = self.scene.get() {
            return Ok(scene);
        }
        let scene = self.file.scene()?;
        Ok(self.scene.get_or_init(|| scene))
    }

    /// Bytes `start..end` of a decompressed stream, clamped to its length.
    pub fn bytes(&self, path: &str, start: usize, end: usize) -> Result<Vec<u8>, JsError> {
        let stream = self.file.stream(path).ok_or_else(|| JsError::new(&format!("no stream {path}")))?;
        let end = end.min(stream.bytes.len());
        Ok(stream.bytes[start.min(end)..end].to_vec())
    }
}

/// Vertex positions (x y z each), triangles (polygons cut along Max's own diagonals) grouped by
/// material id, and polygon borders (pairs of vertex indices).
#[wasm_bindgen]
pub struct NodeGeometry {
    positions: Vec<f32>,
    normals: Vec<f32>,
    uvs: Vec<f32>,
    channel_numbers: Vec<u32>,
    channel_uvs: Vec<f32>,
    triangles: Vec<u32>,
    edges: Vec<u32>,
    groups: Vec<u32>,
}

#[wasm_bindgen]
impl NodeGeometry {
    #[wasm_bindgen(getter)]
    pub fn positions(&self) -> Vec<f32> {
        self.positions.clone()
    }
    /// x y z per vertex, from the smoothing groups.
    #[wasm_bindgen(getter)]
    pub fn normals(&self) -> Vec<f32> {
        self.normals.clone()
    }
    /// u v per vertex; empty when the object has no map channel 1.
    #[wasm_bindgen(getter)]
    pub fn uvs(&self) -> Vec<f32> {
        self.uvs.clone()
    }
    /// The map channels from 2 up the object has, in order.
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
}

/// A node's modifier stack: its base mesh as bytes, and its modifiers as JSON.
#[wasm_bindgen]
pub struct NodeStack {
    base: Vec<u8>,
    modifiers: String,
    selection: String,
}

#[wasm_bindgen]
impl NodeStack {
    #[wasm_bindgen(getter)]
    pub fn base(&self) -> Vec<u8> {
        self.base.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn modifiers(&self) -> String {
        self.modifiers.clone()
    }
    /// The sub-object selection the base passes up, as JSON three-modifiers' `setBaseSelection`
    /// takes; `null` at object level.
    #[wasm_bindgen(getter)]
    pub fn selection(&self) -> String {
        self.selection.clone()
    }
}

fn texture_json(t: &open_formats_max::materials::Texture) -> Value {
    json!({
        "name": t.name,
        "class": t.class,
        "path": t.path,
        "resolved": t.resolved,
        "tiling": t.tiling,
        "offset": t.offset,
        "angle": t.angle,
        "channel": t.channel,
        "amount": t.amount,
    })
}

/// OpenPBR's inputs under the names MuTracer's `OpenPBRMaterial` gives them, maps by input name.
fn openpbr_json(p: &open_formats_max::openpbr::OpenPbr) -> Value {
    let maps: serde_json::Map<String, Value> = p.maps.iter().map(|(input, t)| ((*input).to_string(), texture_json(t))).collect();
    json!({
        "baseWeight": p.base_weight, "baseColor": p.base_color, "baseMetalness": p.base_metalness, "baseDiffuseRoughness": p.base_diffuse_roughness,
        "specularWeight": p.specular_weight, "specularColor": p.specular_color, "specularRoughness": p.specular_roughness,
        "specularRoughnessAnisotropy": p.specular_roughness_anisotropy, "specularIor": p.specular_ior,
        "transmissionWeight": p.transmission_weight, "transmissionColor": p.transmission_color, "transmissionDepth": p.transmission_depth,
        "transmissionScatter": p.transmission_scatter, "transmissionScatterAnisotropy": p.transmission_scatter_anisotropy,
        "transmissionDispersionScale": p.transmission_dispersion_scale, "transmissionDispersionAbbeNumber": p.transmission_dispersion_abbe_number,
        "subsurfaceWeight": p.subsurface_weight, "subsurfaceColor": p.subsurface_color, "subsurfaceRadius": p.subsurface_radius,
        "subsurfaceRadiusScale": p.subsurface_radius_scale, "subsurfaceScatterAnisotropy": p.subsurface_scatter_anisotropy,
        "coatWeight": p.coat_weight, "coatColor": p.coat_color, "coatRoughness": p.coat_roughness, "coatRoughnessAnisotropy": p.coat_roughness_anisotropy,
        "coatIor": p.coat_ior, "coatDarkening": p.coat_darkening,
        "fuzzWeight": p.fuzz_weight, "fuzzColor": p.fuzz_color, "fuzzRoughness": p.fuzz_roughness,
        "emissionColor": p.emission_color, "emissionLuminance": p.emission_luminance,
        "thinFilmWeight": p.thin_film_weight, "thinFilmThickness": p.thin_film_thickness, "thinFilmIor": p.thin_film_ior,
        "geometryOpacity": p.geometry_opacity, "geometryThinWalled": p.geometry_thin_walled,
        "maps": maps,
    })
}

fn material_json(m: &Material) -> Value {
    json!({
        "openpbr": m.openpbr.as_ref().map(openpbr_json),
        "index": m.index,
        "name": m.name,
        "class": m.class,
        "read": m.read,
        "shownAs": m.shown_as,
        "color": m.color,
        "roughness": m.roughness,
        "metalness": m.metalness,
        "opacity": m.opacity,
        "emissive": m.emissive,
        "colorMap": m.color_map.as_ref().map(|t| json!({
            "name": t.name,
            "class": t.class,
            "path": t.path,
            "resolved": t.resolved,
            "tiling": t.tiling,
            "offset": t.offset,
            "angle": t.angle,
            "channel": t.channel,
        })),
        "slots": m.slots.iter().map(|s| json!({ "id": s.id, "name": s.name, "enabled": s.enabled, "material": s.material.as_ref().map(material_json) })).collect::<Vec<_>>(),
    })
}

fn chunk_json(chunk: &Chunk) -> Value {
    match &chunk.body {
        ChunkBody::Children(children) => json!({
            "id": chunk.id,
            "offset": chunk.offset,
            "headerLength": chunk.header_len,
            "length": chunk.len,
            "children": children.iter().map(chunk_json).collect::<Vec<_>>(),
        }),
        ChunkBody::Data(_) => json!({
            "id": chunk.id,
            "offset": chunk.offset,
            "headerLength": chunk.header_len,
            "length": chunk.len,
        }),
    }
}

fn render_json(r: open_formats_max::Render) -> Value {
    json!({ "renderable": r.renderable, "visibleToCamera": r.visible_to_camera, "visibleToReflections": r.visible_to_reflections, "castShadows": r.cast_shadows, "receiveShadows": r.receive_shadows })
}

/// A node's layer and settings: its own values, which of them follow the layer, and what Max
/// shows once the layer is taken into account.
fn display_json(scene: &open_formats_max::Scene, node: &open_formats_max::Node) -> Value {
    let d = scene.display(node);
    let r = scene.resolved(node);
    json!({
        "layer": d.layer,
        "hidden": d.hidden,
        "frozen": d.frozen,
        "wireColor": d.wire_color,
        "seeThrough": d.see_through,
        "boxMode": d.box_mode,
        "render": render_json(d.render),
        "byLayer": { "display": d.by_layer.display, "render": d.by_layer.render, "color": d.by_layer.color },
        "group": d.group.map(|g| match g {
            open_formats_max::Group::Head { open } => json!({ "role": "head", "open": open }),
            open_formats_max::Group::Member { open } => json!({ "role": "member", "open": open }),
        }),
        "resolved": { "hidden": r.hidden, "frozen": r.frozen, "wireColor": r.wire_color, "render": render_json(r.render) },
    })
}

/// A Boolean or a Conform read from a file, as `packages/three-modifiers` types it: its operands or targets named by
/// node (an editor sets each node's mesh with `setOperand` under that name).
fn operated_json(operated: &open_formats_max::modifiers::Operated) -> Value {
    use open_formats_geometry::boolean::OperandOperation as Op;
    use open_formats_geometry::modifier::conform::Method;
    use open_formats_max::modifiers::Operated;
    match operated {
        Operated::Boolean(operands) => {
            let list: Vec<Value> = operands
                .iter()
                .map(|(name, op)| {
                    let op = match op {
                        Op::Union => "union",
                        Op::Subtract => "subtract",
                        Op::Intersect => "intersect",
                        Op::Attach => "attach",
                        Op::Insert => "insert",
                        Op::Split => "split",
                        Op::Merge => "merge",
                    };
                    json!({ "id": name, "op": op })
                })
                .collect();
            json!({ "type": "boolean", "operands": list })
        }
        Operated::Conform(s, targets) => json!({
            "type": "conform",
            "targets": targets,
            "method": match s.method { Method::Axis => "axis", Method::Along => "along", Method::Normals => "normals", Method::Nearest => "nearest" },
            "axisSign": s.up,
            "strength": s.strength * 100.0,
            "offset": s.offset,
        }),
    }
}

/// A Sun Positioner's place, date and time as JSON, as `nodes` gives it under `sun.time`.
fn sun_time_json(t: &SunTime) -> Value {
    json!({
        "latitude": t.latitude,
        "longitude": t.longitude,
        "timeZone": t.time_zone,
        "daylightSaving": match t.daylight_saving {
            DaylightSaving::Off => json!({ "kind": "off" }),
            DaylightSaving::Always => json!({ "kind": "always" }),
            DaylightSaving::Between { start, end } => json!({ "kind": "between", "start": [start.0, start.1], "end": [end.0, end.1] }),
        },
        "date": [t.year, t.month, t.day],
        "time": [t.hours, t.minutes],
    })
}

/// Where Max's Sun Positioner puts the sun (`open_formats_max::sun::max_sun`): from a place, date and time as JSON (the
/// shape `nodes` gives under `sun.time`) and a north in degrees, `{ azimuth, altitude, direction }`, the direction
/// toward the sun in the Sun Positioner's own space (Z up; the world's when the positioner is not turned).
#[wasm_bindgen(js_name = maxSun)]
pub fn max_sun(time: &str, north: f64) -> Result<String, JsError> {
    // Every field is asked for and checked: a wrong one is an error, never a default.
    let v: Value = serde_json::from_str(time).map_err(|e| JsError::new(&e.to_string()))?;
    let wrong = |what: &str| JsError::new(&format!("maxSun: {what}"));
    let number = |k: &str| v[k].as_f64().ok_or_else(|| wrong(&format!("{k} must be a number")));
    let whole = |x: &Value, what: &str, low: i64, high: i64| -> Result<i64, JsError> {
        x.as_i64().filter(|n| (low..=high).contains(n)).ok_or_else(|| wrong(&format!("{what} must be a whole number from {low} to {high}")))
    };
    let list = |x: &Value, n: usize, what: &str| -> Result<Vec<Value>, JsError> {
        x.as_array().filter(|a| a.len() == n).cloned().ok_or_else(|| wrong(&format!("{what} must be a list of {n}")))
    };
    let date = list(&v["date"], 3, "date [year, month, day]")?;
    let time = list(&v["time"], 2, "time [hours, minutes]")?;
    let month_day = |x: &Value, what: &str| -> Result<(u32, u32), JsError> {
        let a = list(x, 2, what)?;
        Ok((whole(&a[0], "a month", 1, 12)? as u32, whole(&a[1], "a day", 1, 31)? as u32))
    };
    let saving = &v["daylightSaving"];
    let daylight_saving = match saving["kind"].as_str() {
        Some("off") => DaylightSaving::Off,
        Some("always") => DaylightSaving::Always,
        Some("between") => DaylightSaving::Between {
            start: month_day(&saving["start"], "daylightSaving.start [month, day]")?,
            end: month_day(&saving["end"], "daylightSaving.end [month, day]")?,
        },
        _ => return Err(wrong("daylightSaving.kind must be \"off\", \"always\" or \"between\"")),
    };
    let t = SunTime {
        latitude: number("latitude")?,
        longitude: number("longitude")?,
        time_zone: number("timeZone")?,
        daylight_saving,
        year: whole(&date[0], "the year", -9999, 9999)? as i32,
        month: whole(&date[1], "the month", 1, 12)? as u32,
        day: whole(&date[2], "the day", 1, 31)? as u32,
        hours: whole(&time[0], "the hours", 0, 23)? as u32,
        minutes: whole(&time[1], "the minutes", 0, 59)? as u32,
    };
    let angles = open_formats_max::sun::max_sun(&t);
    let direction = open_formats_max::sun::sun_direction(angles, north);
    Ok(json!({ "azimuth": angles.azimuth, "altitude": angles.altitude, "direction": direction }).to_string())
}
