//! WebAssembly bindings for `open-formats-psd`.
//!
//! Results cross into JavaScript as JSON strings and byte arrays; `packages/psd` gives them types.

use open_formats_psd::{LayerNode, LayerRecord, PsdFile};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct PsdDocument {
    file: PsdFile,
}

/// Tagged-block keys that say what kind of layer a record is, checked in this order.
const KINDS: &[(&[u8; 4], &str)] = &[
    (b"TySh", "text"),
    (b"SoLd", "smart object"),
    (b"PlLd", "smart object"),
    (b"SoLE", "smart object"),
    (b"vstk", "shape"),
    (b"vsms", "shape"),
    (b"vmsk", "shape"),
    (b"SoCo", "fill"),
    (b"GdFl", "fill"),
    (b"PtFl", "fill"),
    (b"levl", "adjustment"),
    (b"curv", "adjustment"),
    (b"brit", "adjustment"),
    (b"blnc", "adjustment"),
    (b"hue2", "adjustment"),
    (b"hue ", "adjustment"),
    (b"selc", "adjustment"),
    (b"mixr", "adjustment"),
    (b"grdm", "adjustment"),
    (b"phfl", "adjustment"),
    (b"expA", "adjustment"),
    (b"vibA", "adjustment"),
    (b"thrs", "adjustment"),
    (b"nvrt", "adjustment"),
    (b"post", "adjustment"),
    (b"clrL", "adjustment"),
    (b"blwh", "adjustment"),
];

/// A flattened picture: its bytes, and what it is as JSON.
#[wasm_bindgen]
pub struct Flattened {
    info: String,
    bytes: Vec<u8>,
}

#[wasm_bindgen]
impl Flattened {
    /// Size, whether it was drawn from the layers, and what the drawing approximates.
    #[wasm_bindgen(getter)]
    pub fn info(&self) -> String {
        self.info.clone()
    }

    /// The picture's bytes (RGBA or a PNG file); taking them leaves this empty.
    pub fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

#[wasm_bindgen]
impl PsdDocument {
    /// Opens a whole PSD or PSB file.
    pub fn open(bytes: &[u8]) -> Result<PsdDocument, JsError> {
        Ok(PsdDocument { file: PsdFile::from_bytes(bytes).map_err(|e| JsError::new(&e.to_string()))? })
    }

    /// The document and its layer tree, as JSON. Layers are listed top first, as Photoshop's
    /// Layers panel shows them.
    pub fn summary(&self) -> String {
        let header = &self.file.header;
        let tree: Vec<Value> = self.file.layer_tree_max_depth(64).iter().rev().map(|node| self.node_json(node)).collect();
        json!({
            "width": header.width,
            "height": header.height,
            "depth": header.depth,
            "colorMode": format!("{:?}", header.color_mode),
            "format": format!("{:?}", header.version),
            "channels": header.channels,
            "layerCount": self.file.layers().len(),
            "hasComposite": self.file.has_real_merged_data().unwrap_or(true),
            "layers": tree,
        })
        .to_string()
    }

    /// The merged composite as RGBA, row by row, `width` × `height` of the document.
    pub fn composite(&self) -> Result<Vec<u8>, JsError> {
        Ok(self.file.composite_rgba8().map_err(|e| JsError::new(&e.to_string()))?.data)
    }

    /// Replaces a text layer's words, keeping its first paragraph and character style. Its pixels
    /// still show the old words until Photoshop redraws the layer.
    pub fn set_text(&mut self, index: usize, text: &str) -> Result<(), JsError> {
        self.file.set_layer_text(index, text).map_err(|e| JsError::new(&e.to_string()))
    }

    /// The whole file as it is now; unchanged parts are written back byte for byte.
    pub fn to_bytes(&self) -> Result<Vec<u8>, JsError> {
        self.file.to_bytes().map_err(|e| JsError::new(&e.to_string()))
    }

    /// Every smart object's placement and embedded file, as JSON: the layer, the file's id,
    /// the four corners its content lands on (top left, top right, bottom right, bottom left), the
    /// content's size and resolution, its warp ("none", "mesh" or a preset's name), whether smart
    /// filters run over it, and the file's name, type and size.
    pub fn smart_objects(&self) -> String {
        let list: Vec<Value> = self
            .file
            .smart_objects()
            .iter()
            .map(|so| {
                let file = self.file.embedded_file(&so.object.uuid);
                json!({
                    "layer": so.layer,
                    "id": so.object.uuid,
                    "corners": so.object.quad,
                    "outline": open_formats_psd::placed::outline(so, 24),
                    "size": so.size,
                    "resolution": so.resolution,
                    "warp": so.warp_name(),
                    "filters": so.filters,
                    "file": file.map(|f| json!({ "name": f.name, "type": String::from_utf8_lossy(&f.file_type), "bytes": f.data.len() })),
                })
            })
            .collect();
        Value::Array(list).to_string()
    }

    /// The bytes of embedded file `id`.
    pub fn embedded_file(&self, id: &str) -> Result<Vec<u8>, JsError> {
        Ok(self.file.embedded_file(id).ok_or_else(|| JsError::new(&format!("no embedded file {id}")))?.data.to_vec())
    }

    /// Replaces a smart object's contents with `file` (named `name`, of four-character type
    /// `file_type`), whose pixels the caller decoded as `rgba`, `width` × `height`. Every layer
    /// showing the same file is drawn again where it is placed, and the saved composite is redrawn
    /// there; returns that drawing's approximations as a JSON array of sentences.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_smart_object(
        &mut self,
        layer: usize,
        file: &[u8],
        name: &str,
        file_type: &str,
        rgba: &[u8],
        width: usize,
        height: usize,
    ) -> Result<String, JsError> {
        let mut kind = [b' '; 4];
        for (slot, byte) in kind.iter_mut().zip(file_type.bytes()) {
            *slot = byte;
        }
        let contents = open_formats_psd::placed::Contents { file, name, file_type: kind, rgba, width, height };
        let notes = self.file.replace_smart_object(layer, contents).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(json!(notes).to_string())
    }

    /// The document as one picture, `width` × `height` (area-averaged), from `source`: "saved"
    /// (the composite in the file), "layers" (drawn from the layers) or "auto" (the saved one
    /// when the file has it). With `png`, the bytes are a PNG file carrying the resolution scaled
    /// to the new size; otherwise RGBA.
    pub fn flatten(&self, width: u32, height: u32, source: &str, png: bool) -> Result<Flattened, JsError> {
        use open_formats_psd::composite::Source;
        let source = match source {
            "saved" => Source::Saved,
            "layers" => Source::Layers,
            "auto" => Source::Auto,
            s => return Err(JsError::new(&format!("unknown source {s}"))),
        };
        let error = |e: open_formats_psd::PsdError| JsError::new(&e.to_string());
        let flat = self.file.flatten(width, height, source).map_err(error)?;
        let info = json!({ "width": width, "height": height, "fromLayers": flat.from_layers, "approximations": flat.approximations }).to_string();
        let bytes = if png {
            let dpi = self.file.resolution().map(|r| r.h_res() * f64::from(width) / f64::from(self.file.header.width));
            open_formats_psd::png::encode(&flat.image.data, width as usize, height as usize, dpi).map_err(error)?
        } else {
            flat.image.data
        };
        Ok(Flattened { info, bytes })
    }

    /// One layer's pixels as RGBA over its own rectangle (`rect` in the summary).
    pub fn layer_pixels(&self, index: usize) -> Result<Vec<u8>, JsError> {
        let layer = self.file.layer(index).ok_or_else(|| JsError::new(&format!("no layer {index}")))?;
        Ok(layer.rgba8().map_err(|e| JsError::new(&e.to_string()))?.data)
    }
}

impl PsdDocument {
    fn node_json(&self, node: &LayerNode) -> Value {
        let record = &self.file.layers()[node.index()];
        let mut value = layer_json(node.index(), record, node.is_group());
        if node.is_group() {
            value["children"] = Value::Array(node.children().iter().rev().map(|c| self.node_json(c)).collect());
        }
        value
    }
}

fn layer_json(index: usize, record: &LayerRecord, group: bool) -> Value {
    let kind = if group { "group" } else { KINDS.iter().find(|(key, _)| record.block(key).is_some()).map_or("pixel", |(_, kind)| kind) };
    let text = record.text().and_then(Result::ok);
    json!({
        "index": index,
        "name": record.name(),
        "kind": kind,
        "visible": !record.flags.hidden(),
        "opacity": record.opacity,
        "blendMode": format!("{:?}", record.blend_mode),
        "rect": { "left": record.rect.left, "top": record.rect.top, "right": record.rect.right, "bottom": record.rect.bottom },
        "text": text.map(|t| json!({ "text": t.text, "transform": t.transform })),
    })
}
