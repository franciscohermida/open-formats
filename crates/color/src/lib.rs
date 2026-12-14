//! Process colours as they look: CMYK through the document's own colour profile, shared by the
//! `.ai` and PDF readers.
//!
//! A print file names its CMYK space with an ICC profile: an `.ai` file's PDF part embeds it as an
//! `/ICCBased` space (a unit template: U.S. Web Coated (SWOP) v2), a PDF/X file as its output
//! intent. Without one, CMYK is turned into RGB by the naive formula, which is far off for
//! saturated colours: a plan set's magenta, C 18 M 100 Y 6 K 18, comes out #ab00c5. Through the profile,
//! perceptually, it is #ab0871, as Illustrator itself converts it (171.5, 8.4, 113.4); 26 of 27
//! samples land within 2.5 levels of Illustrator's.

use std::sync::Arc;

use moxcms::{ColorProfile, Layout, RenderingIntent, TransformExecutor, TransformOptions};

/// Turns CMYK (0 to 1) into sRGB (0 to 1).
#[derive(Clone, Default)]
pub struct Cmyk(Option<Arc<dyn TransformExecutor<f32> + Send + Sync>>);

impl Cmyk {
    /// Through an ICC profile of a CMYK space, perceptually; `None` when it does not read as one.
    pub fn from_icc(profile: &[u8]) -> Option<Self> {
        let source = ColorProfile::new_from_slice(profile).ok()?;
        let options = TransformOptions { rendering_intent: RenderingIntent::Perceptual, ..TransformOptions::default() };
        let transform = source.create_transform_f32(Layout::Rgba, &ColorProfile::new_srgb(), Layout::Rgb, options).ok()?;
        Some(Cmyk(Some(transform)))
    }

    /// Whether a profile converts, rather than the naive formula.
    pub fn profiled(&self) -> bool {
        self.0.is_some()
    }

    pub fn rgb(&self, c: [f32; 4]) -> [f32; 3] {
        if let Some(transform) = &self.0 {
            let mut out = [0.0; 3];
            if transform.transform(&c.map(|v| v.clamp(0.0, 1.0)), &mut out).is_ok() {
                return out.map(|v| v.clamp(0.0, 1.0));
            }
        }
        let k = 1.0 - c[3];
        [(1.0 - c[0]) * k, (1.0 - c[1]) * k, (1.0 - c[2]) * k]
    }
}

/// Two converters are the same when they share one transform (or both are naive).
impl PartialEq for Cmyk {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl std::fmt::Debug for Cmyk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.profiled() { "Cmyk(profile)" } else { "Cmyk(naive)" })
    }
}
