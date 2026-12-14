//! The noise kernel for `@open-formats/shading` (crates/geometry/src/noise.rs, for its baked volumes), handed to it by
//! three-modifiers' `shadingKernels()`.

use open_formats_geometry::noise::{Kind, volume};
use wasm_bindgen::prelude::*;

/// A tiling noise volume: `size`³ texels, x fastest, spanning `period` lattice cells; `kind` by its catalogue name
/// (`value`, `perlin`, `worley`, `worleyEdge`, `cell`). The same values as the shading package's TypeScript reference.
#[wasm_bindgen(js_name = noiseVolume)]
pub fn noise_volume(size: u32, period: u32, kind: &str, octaves: u32, gain: f32, seed: u32) -> Result<Vec<f32>, JsError> {
    let kind = Kind::from_name(kind).ok_or_else(|| JsError::new(&format!("noiseVolume: no noise called {kind:?}")))?;
    if size == 0 || size > 256 || period == 0 {
        return Err(JsError::new("noiseVolume: size is 1 to 256 texels and the period at least 1"));
    }
    Ok(volume(size, period, kind, octaves, gain, seed))
}
