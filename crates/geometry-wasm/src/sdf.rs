//! `open_formats_geometry::sdf` for JavaScript: the kernels `@open-formats/geo` hands its fields and shapes to when
//! they are installed (`useKernels`). A field crosses as its blocks (coordinates three a block, then `8³` values a
//! block, in the order they were made), so geo's `SparseField` and this one hold the same thing.

use open_formats_geometry::sdf::{Field, SHAPE_STRIDE, ShapeFieldOptions, ShapeSpec, shapes_fields, sign_by_flood, surface_nets, triangles_field};
use wasm_bindgen::prelude::*;

/// A sparse distance field held in WebAssembly.
#[wasm_bindgen]
pub struct SdfField {
    field: Field,
}

#[wasm_bindgen]
impl SdfField {
    /// A field from geo's blocks.
    #[wasm_bindgen(constructor)]
    pub fn new(voxel: f64, background: f32, keys: &[i32], values: &[f32]) -> SdfField {
        SdfField { field: Field::from_blocks(voxel, background, keys, values) }
    }
    #[wasm_bindgen(getter)]
    pub fn voxel(&self) -> f64 {
        self.field.voxel
    }
    #[wasm_bindgen(getter)]
    pub fn background(&self) -> f32 {
        self.field.background
    }
    /// How many blocks it holds, without copying anything out (a cache counting its memory: `8³` values of four bytes
    /// a block, and a key).
    #[wasm_bindgen(getter, js_name = blockCount)]
    pub fn block_count(&self) -> usize {
        self.field.blocks.len()
    }
    /// Its blocks' coordinates, three a block.
    pub fn keys(&self) -> Vec<i32> {
        self.field.key_list()
    }
    /// Its blocks' values, `8³` a block, in the order of `keys`.
    pub fn values(&self) -> Vec<f32> {
        self.field.values()
    }
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        self.field.sample(x, y, z)
    }
    /// Signs this unsigned distance by flooding the air (geo's `signByFlood`): `bounds` the box (min then max), `air` points
    /// three numbers each. Returns how many points the air reached, then how many were enclosed.
    #[wasm_bindgen(js_name = signByFlood)]
    pub fn sign_by_flood(&mut self, iso: f64, bounds: &[f64], air: &[f64]) -> Vec<u32> {
        if bounds.len() != 6 {
            return vec![0, 0];
        }
        let air: Vec<[f64; 3]> = air.as_chunks::<3>().0.to_vec();
        let (outside, inside) = sign_by_flood(&mut self.field, iso, [bounds[0], bounds[1], bounds[2]], [bounds[3], bounds[4], bounds[5]], &air);
        vec![outside as u32, inside as u32]
    }
}

/// Unsigned distance to triangles (nine numbers each), geo's `trianglesField`; `clip` six numbers or none.
#[wasm_bindgen(js_name = sdfTrianglesField)]
pub fn sdf_triangles_field(tris: &[f64], voxel: f64, band: f64, clip: &[f64]) -> SdfField {
    let clip = (clip.len() == 6).then(|| ([clip[0], clip[1], clip[2]], [clip[3], clip[4], clip[5]]));
    SdfField { field: triangles_field(tris, voxel, band, clip) }
}

/// Fields that travel together: `shapesFields`' distance and channels, or the fields a surface samples.
#[wasm_bindgen]
pub struct SdfFields {
    fields: Vec<Option<Field>>,
}

#[wasm_bindgen]
impl SdfFields {
    #[wasm_bindgen(constructor)]
    pub fn new() -> SdfFields {
        SdfFields { fields: Vec::new() }
    }
    #[wasm_bindgen(getter)]
    pub fn length(&self) -> usize {
        self.fields.len()
    }
    /// Adds a field from geo's blocks.
    pub fn push(&mut self, voxel: f64, background: f32, keys: &[i32], values: &[f32]) {
        self.fields.push(Some(Field::from_blocks(voxel, background, keys, values)));
    }
    /// Adds a copy of a field already in WebAssembly (geo's field kept there by a kernel), copied here, not through
    /// JavaScript.
    #[wasm_bindgen(js_name = pushField)]
    pub fn push_field(&mut self, field: &SdfField) {
        self.fields.push(Some(field.field.clone()));
    }
    /// Takes field `i` out (each can be taken once).
    pub fn take(&mut self, i: usize) -> Option<SdfField> {
        self.fields.get_mut(i).and_then(Option::take).map(|field| SdfField { field })
    }
}

impl Default for SdfFields {
    fn default() -> Self {
        Self::new()
    }
}

/// Signed distance to shapes and a field per channel: geo's `shapesFields`. `records` holds the shapes,
/// `SHAPE_STRIDE` (15) numbers each (kind, then its constructor's numbers); `values` their channel values, `channels`
/// a shape; `clip` six numbers (min then max) or none. The distance first, then each channel.
#[wasm_bindgen(js_name = sdfShapesFields)]
pub fn sdf_shapes_fields(records: &[f64], values: &[f64], channels: usize, voxel: f64, band: f64, smooth: f64, clip: &[f64]) -> Result<SdfFields, JsError> {
    let shapes = records
        .as_chunks::<SHAPE_STRIDE>()
        .0
        .iter()
        .map(|r| ShapeSpec::from_record(r).ok_or_else(|| JsError::new(&format!("an unknown shape kind {}", r[0]))))
        .collect::<Result<Vec<_>, _>>()?;
    let per: Vec<Vec<f64>> = if channels == 0 { Vec::new() } else { values.chunks(channels).map(<[f64]>::to_vec).collect() };
    let clip = (clip.len() == 6).then(|| ([clip[0], clip[1], clip[2]], [clip[3], clip[4], clip[5]]));
    let (sdf, ch) = shapes_fields(&shapes, &per, channels, &ShapeFieldOptions { voxel, band, smooth, clip });
    Ok(SdfFields { fields: std::iter::once(sdf).chain(ch).map(Some).collect() })
}

/// A field's surface, as geo's `surfaceNets`.
#[wasm_bindgen]
pub struct SdfSurface {
    positions: Vec<f32>,
    indices: Vec<u32>,
    normals: Vec<f32>,
    samples: Vec<Vec<f32>>,
}

#[wasm_bindgen]
impl SdfSurface {
    #[wasm_bindgen(getter)]
    pub fn positions(&self) -> Vec<f32> {
        self.positions.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn indices(&self) -> Vec<u32> {
        self.indices.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn normals(&self) -> Vec<f32> {
        self.normals.clone()
    }
    /// Sampled field `i`'s value at every vertex.
    pub fn sample(&self, i: usize) -> Vec<f32> {
        self.samples.get(i).cloned().unwrap_or_default()
    }
}

/// `field`'s surface at `iso` (naive Surface Nets), with normals when asked, and each of `samples` read at every vertex.
#[wasm_bindgen(js_name = sdfSurfaceNets)]
pub fn sdf_surface_nets(field: &SdfField, iso: f64, normals: bool, samples: &SdfFields) -> SdfSurface {
    let sampled: Vec<&Field> = samples.fields.iter().flatten().collect();
    let s = surface_nets(&field.field, iso, normals, &sampled);
    SdfSurface { positions: s.positions, indices: s.indices, normals: s.normals, samples: s.samples }
}
