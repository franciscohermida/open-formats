//! Smart objects drawn and replaced: open-formats' own addition to the copied crate, on upstream's
//! [`crate::smart`] (which reads a placement, its warp and the linked files, and writes placement
//! blocks). It is kept apart so upstream's file syncs cleanly.
//!
//! [`render`] draws content the way Photoshop places it: the content's points run through the
//! placement's warp and then the perspective map from the content rectangle onto the four corners
//! ([`SmartObject::map`]). The layer's stored pixels are Photoshop's own result, so a file is its
//! own check. [`PsdFile::replace_smart_object`] is Photoshop's "Replace

//! Contents".

use std::borrow::Cow;

use crate::descriptor::{Descriptor, Value, VersionedDescriptor};
use crate::error::{PsdError, Result};
use crate::file::PsdFile;
use crate::pixels::RgbaImage;
use crate::smart::{SmartObject, square_to_quad};

/// A placed layer, with what drawing and replacing it needs beyond upstream's [`SmartObject`].
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// Index in [`PsdFile::layers`].
    pub layer: usize,
    /// The placement: the linked file's id, the corners, the warp.
    pub object: SmartObject,
    /// The content's size in its own pixels (`Sz  `).
    pub size: [f64; 2],
    /// Whether smart filters run over it (they are not drawn here).
    pub filters: bool,
    /// The content's resolution in pixels per inch (`Rslt`), when recorded. Photoshop's own Replace
    /// Contents keeps a placement's physical size, so a new file at another resolution comes out
    /// larger or smaller; [`PsdFile::replace_smart_object`] fills the same corners instead.
    pub resolution: Option<f64>,
    /// The warp's style as the placement names it (`warpNone`, `warpCustom`, `warpArc`…), whether or not it reads.
    pub warp_style: Option<String>,
    /// Whether the warp is split (`quiltWarp`: a mesh of several patches).
    pub split_warp: bool,
}

/// An embedded file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedFile<'a> {
    /// Its file name, without the trailing NUL Photoshop writes.
    pub name: String,
    /// Its four-character file type (`8BPB`, `png `, `PDF `, `JPEG`…), space-padded.
    pub file_type: [u8; 4],
    /// The file's bytes: borrowed from the document, or read from its source.
    pub data: Cow<'a, [u8]>,
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Double(d) => Some(*d),
        Value::UnitFloat { value, .. } => Some(*value),
        Value::Integer(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn object(v: Option<&Value>) -> Option<&Descriptor> {
    match v? {
        Value::Descriptor(d) | Value::GlobalObject(d) => Some(d),
        _ => None,
    }
}

/// The `soLD` descriptor of a placed layer's `SoLd` (or `SoLE`) block.
pub fn placed_descriptor(data: &[u8]) -> Result<VersionedDescriptor> {
    if data.get(..4) != Some(b"soLD") {
        return Err(PsdError::invalid("SoLd: no soLD structure"));
    }
    let rest = data.get(8..).ok_or_else(|| PsdError::invalid("SoLd: truncated"))?;
    Ok(VersionedDescriptor::parse_prefix(rest)?.0)
}

impl PsdFile {
    /// Every placed layer whose placement reads and records the content's size, in layer order.
    pub fn smart_objects(&self) -> Vec<Placed> {
        self.layers()
            .iter()
            .enumerate()
            .filter_map(|(layer, record)| {
                let object = record.smart_object()?;
                let size = object.size?;
                // A placement with no file id or no corners names nothing to draw (upstream reads them as empty).
                if object.uuid.is_empty() || object.quad.iter().flatten().all(|&v| v == 0.0) {
                    return None;
                }
                let d = record.block(b"SoLd").or_else(|| record.block(b"SoLE")).and_then(|b| placed_descriptor(&b.data).ok()).map(|v| v.descriptor);
                let warp_style = d.as_ref().and_then(|d| d.get_object("warp")).and_then(|w| w.get_enum("warpStyle"));
                let split_warp = d.as_ref().is_some_and(|d| d.get("quiltWarp").is_some());
                Some(Placed {
                    layer,
                    size,
                    filters: d.as_ref().is_some_and(|d| d.get("filterFX").is_some()),
                    resolution: d.as_ref().and_then(|d| number(d.get("Rslt"))),
                    warp_style,
                    split_warp,
                    object,
                })
            })
            .collect()
    }

    /// The embedded file with unique id `id` (upstream's [`PsdFile::linked_files`] and
    /// [`PsdFile::linked_data`]): a file kept in the document (`liFD`), which is what Replace Contents can swap; a linked
    /// one (`liFE`) is not given.
    pub fn embedded_file(&self, id: &str) -> Option<EmbeddedFile<'_>> {
        let (_, file) = self.linked_files().ok()?.into_iter().find(|(_, f)| f.uuid == id && &f.kind == b"liFD")?;
        let data = self.linked_data(id).ok()??;
        let mut file_type = *b"    ";
        for (slot, b) in file_type.iter_mut().zip(file.file_type.bytes()) {
            *slot = b;
        }
        Some(EmbeddedFile { name: file.name, file_type, data })
    }
}

/// The items of a `lnk2`/`lnk3` block: each a `u64` length and that many bytes, padded to 4.
fn linked_items(data: &[u8]) -> Vec<&[u8]> {
    let mut items = Vec::new();
    let mut at = 0usize;
    while let Some(len) = data.get(at..at + 8).and_then(|b| b.try_into().ok()).map(u64::from_be_bytes) {
        let Some(item) = usize::try_from(len).ok().and_then(|len| data.get(at + 8..at + 8 + len)) else { break };
        items.push(item);
        at += 8 + item.len() + (4 - item.len() % 4) % 4;
    }
    items
}

/// Where the parts of a `liFD` item are, for rewriting one in place (upstream's
/// [`crate::smart::encode_embedded_file`] writes a fresh record instead, losing the creator and
/// the fields after the data). Layout: `liFD`, version, a Pascal unique id, a Unicode file name,
/// file type, creator, a `u64` length, a flag and (when set) an open-file descriptor, then the
/// file's bytes.
#[derive(Debug, Clone)]
struct EmbeddedLayout {
    id: std::ops::Range<usize>,
    /// The `u32` character count before the name.
    name_count: usize,
    /// The type and creator, eight bytes.
    type_at: usize,
    data: std::ops::Range<usize>,
}

fn embedded_layout(item: &[u8]) -> Option<EmbeddedLayout> {
    if item.get(..4)? != b"liFD" {
        return None;
    }
    let id_len = *item.get(8)? as usize;
    let id = 9..9 + id_len;
    let name_count = id.end;
    let chars = u32::from_be_bytes(item.get(name_count..name_count + 4)?.try_into().ok()?) as usize;
    let type_at = name_count + 4 + chars * 2;
    item.get(type_at..type_at + 8)?;
    let length_at = type_at + 8;
    let len = usize::try_from(u64::from_be_bytes(item.get(length_at..length_at + 8)?.try_into().ok()?)).ok()?;
    let mut at = length_at + 8;
    if *item.get(at)? != 0 {
        let (_, used) = VersionedDescriptor::parse_prefix(item.get(at + 1..)?).ok()?;
        at += used;
    }
    at += 1;
    let data = at..at.checked_add(len)?;
    item.get(data.clone())?;
    Some(EmbeddedLayout { id, name_count, type_at, data })
}

impl Placed {
    /// The warp as a word: `none`, `mesh` (a custom envelope) or a preset's name (`warpArc`…).
    pub fn warp_name(&self) -> String {
        match &self.object.warp {
            None => "none".into(),
            Some(w) if w.style == "warpCustom" => "mesh".into(),
            Some(w) => w.style.clone(),
        }
    }
}

/// The content's edge as placed: `per_side` points along each side, top, right, bottom, left,
/// through the warp, so a warped placement's outline follows its curve.
pub fn outline(so: &Placed, per_side: usize) -> Vec<[f64; 2]> {
    let [w, h] = so.size;
    let n = per_side.max(1);
    let t = |k: usize| k as f64 / n as f64;
    let mut out = Vec::with_capacity(4 * n);
    out.extend((0..n).map(|k| place(so, w * t(k), 0.0)));
    out.extend((0..n).map(|k| place(so, w, h * t(k))));
    out.extend((0..n).map(|k| place(so, w * (1.0 - t(k)), h)));
    out.extend((0..n).map(|k| place(so, 0.0, h * (1.0 - t(k)))));
    out
}

/// Where content pixel (x, y) lands in the document, through the warp and the corners.
pub fn place(so: &Placed, x: f64, y: f64) -> [f64; 2] {
    so.object.map([x, y], so.size[0], so.size[1])
}

/// Draws `content` (RGBA, `width` × `height`) where the smart object places it: a grid fine enough
/// that each cell is nearly flat runs through [`place`], and each cell's two triangles are drawn
/// with bilinear sampling, `samples` × `samples` per pixel for the edges. Returns the pixels in the
/// placement's bounding box. Content far larger than its place is first shrunk by whole steps, so
/// sampling does not skip its detail.
pub fn render(so: &Placed, content: &[u8], width: usize, height: usize, samples: usize) -> Result<RgbaImage> {
    if width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(content.len()) || width == 0 || height == 0 {
        return Err(PsdError::invalid("content is not width × height RGBA"));
    }
    if !so.size.iter().chain(so.object.quad.iter().flatten()).all(|v| v.is_finite()) {
        return Err(PsdError::invalid("smart object placement is not finite"));
    }
    let n = 64usize;
    // The corners' projective map, solved once for the grid.
    let m = square_to_quad(so.object.quad);
    let grid: Vec<[f64; 2]> = (0..=n)
        .flat_map(|j| (0..=n).map(move |i| (i, j)))
        .map(|(i, j)| so.object.map_with(&m, [so.size[0] * i as f64 / n as f64, so.size[1] * j as f64 / n as f64], so.size[0], so.size[1]))
        .collect();
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &grid {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    // A file's own transform can put the corners anywhere: the box is measured in floats and
    // refused before any integer arithmetic can wrap (corners at 2^32 wrapped w × h to 0).
    const MAX_PIXELS: f64 = (64 << 20) as f64;
    if !(lo[0].is_finite() && lo[1].is_finite() && hi[0].is_finite() && hi[1].is_finite())
        || (hi[0].ceil() - lo[0].floor()).max(0.0) * (hi[1].ceil() - lo[1].floor()).max(0.0) > MAX_PIXELS
        || lo.iter().chain(&hi).any(|v| v.abs() > f64::from(i32::MAX))
    {
        return Err(PsdError::LimitExceeded("smart object placement too large to draw"));
    }
    let (left, top) = (lo[0].floor() as i64, lo[1].floor() as i64);
    let (right, bottom) = (hi[0].ceil() as i64, hi[1].ceil() as i64);
    let (w, h) = ((right - left).max(0) as usize, (bottom - top).max(0) as usize);

    // Shrink content by a whole factor while it is still more than `samples` pixels per document
    // pixel, so each sample stands for a small patch rather than one pixel.
    let placed = ((hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0));
    let ratio = (width as f64 / placed.0).max(height as f64 / placed.1);
    let factor = ((ratio / samples as f64).floor() as usize).max(1);
    let (content, cw, ch) = if factor > 1 { shrink(content, width, height, factor) } else { (premultiply(content), width, height) };

    let s = samples.max(1);
    let mut sum = vec![[0.0f32; 4]; w * h];
    let sample = |x: f64, y: f64| -> [f32; 4] {
        // Bilinear, premultiplied, clamped to the edge.
        let (x, y) = ((x - 0.5).clamp(0.0, cw as f64 - 1.0), (y - 0.5).clamp(0.0, ch as f64 - 1.0));
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(cw - 1), (y0 + 1).min(ch - 1));
        let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let px = |x: usize, y: usize| content[y * cw + x];
        let mix = |a: [f32; 4], b: [f32; 4], t: f32| [0, 1, 2, 3].map(|k| a[k] + (b[k] - a[k]) * t);
        mix(mix(px(x0, y0), px(x1, y0), fx), mix(px(x0, y1), px(x1, y1), fx), fy)
    };
    let tex = |i: usize, j: usize| [cw as f64 * i as f64 / n as f64, ch as f64 * j as f64 / n as f64];
    for j in 0..n {
        for i in 0..n {
            let at = |i: usize, j: usize| (grid[j * (n + 1) + i], tex(i, j));
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            for tri in [[a, b, c], [a, c, d]] {
                draw_triangle(&tri, s, left, top, w, h, &mut sum, &sample);
            }
        }
    }
    let total = (s * s) as f32;
    let mut data = Vec::with_capacity(w * h * 4);
    for p in &sum {
        let alpha = p[3] / total;
        let a = alpha.clamp(0.0, 1.0);
        for channel in &p[..3] {
            data.push(if a > 0.0 { (channel / total / a * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 });
        }
        data.push((a * 255.0).round() as u8);
    }
    Ok(RgbaImage { left: left as i32, top: top as i32, width: w as u32, height: h as u32, data })
}

/// Adds a triangle's coverage to `sum`: for each of the `s` × `s` sample points of each pixel
/// inside it, the content sampled at the point's interpolated texture position (premultiplied).
#[allow(clippy::too_many_arguments)]
fn draw_triangle(
    tri: &[([f64; 2], [f64; 2]); 3],
    s: usize,
    left: i64,
    top: i64,
    w: usize,
    h: usize,
    sum: &mut [[f32; 4]],
    sample: &impl Fn(f64, f64) -> [f32; 4],
) {
    let [(p0, t0), (p1, t1), (p2, t2)] = *tri;
    let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0]);
    if area.abs() < 1e-12 {
        return;
    }
    let x0 = (p0[0].min(p1[0]).min(p2[0]).floor() as i64 - left).max(0) as usize;
    let x1 = ((p0[0].max(p1[0]).max(p2[0]).ceil() as i64 - left).max(0) as usize).min(w);
    let y0 = (p0[1].min(p1[1]).min(p2[1]).floor() as i64 - top).max(0) as usize;
    let y1 = ((p0[1].max(p1[1]).max(p2[1]).ceil() as i64 - top).max(0) as usize).min(h);
    for py in y0..y1 {
        for px in x0..x1 {
            for sy in 0..s {
                for sx in 0..s {
                    let x = (left + px as i64) as f64 + (sx as f64 + 0.5) / s as f64;
                    let y = (top + py as i64) as f64 + (sy as f64 + 0.5) / s as f64;
                    // Barycentric weights; a point on a shared edge counts once (top-left rule
                    // approximated by a half-open test on the weights).
                    let w1 = ((x - p0[0]) * (p2[1] - p0[1]) - (y - p0[1]) * (p2[0] - p0[0])) / area;
                    let w2 = ((p1[0] - p0[0]) * (y - p0[1]) - (p1[1] - p0[1]) * (x - p0[0])) / area;
                    let w0 = 1.0 - w1 - w2;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 || (w0 == 0.0 && area > 0.0) {
                        continue;
                    }
                    let u = w0 * t0[0] + w1 * t1[0] + w2 * t2[0];
                    let v = w0 * t0[1] + w1 * t1[1] + w2 * t2[1];
                    let c = sample(u, v);
                    let cell = &mut sum[py * w + px];
                    for k in 0..4 {
                        cell[k] += c[k];
                    }
                }
            }
        }
    }
}

fn premultiply(rgba: &[u8]) -> Vec<[f32; 4]> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = f32::from(p[3]) / 255.0;
            [f32::from(p[0]) / 255.0 * a, f32::from(p[1]) / 255.0 * a, f32::from(p[2]) / 255.0 * a, a]
        })
        .collect()
}

/// Box-averages `factor` × `factor` blocks, premultiplied.
fn shrink(rgba: &[u8], width: usize, height: usize, factor: usize) -> (Vec<[f32; 4]>, usize, usize) {
    let full = premultiply(rgba);
    let (w, h) = (width.div_ceil(factor), height.div_ceil(factor));
    let mut out = vec![[0.0f32; 4]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            let mut count = 0.0f32;
            for yy in y * factor..((y + 1) * factor).min(height) {
                for xx in x * factor..((x + 1) * factor).min(width) {
                    let p = full[yy * width + xx];
                    for k in 0..4 {
                        acc[k] += p[k];
                    }
                    count += 1.0;
                }
            }
            out[y * w + x] = acc.map(|v| v / count);
        }
    }
    (out, w, h)
}

/// New contents for a smart object: the file to embed and its pixels, decoded by the caller (a
/// browser decodes any image it shows; this crate decodes none).
#[derive(Debug, Clone, Copy)]
pub struct Contents<'a> {
    /// The file's bytes, embedded as they are.
    pub file: &'a [u8],
    /// Its name, as Photoshop will show it.
    pub name: &'a str,
    /// Its four-character type: `png `, `JPEG`, `8BPS`…
    pub file_type: [u8; 4],
    /// Its pixels as RGBA, `width` × `height`.
    pub rgba: &'a [u8],
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
}

fn set(d: &mut Descriptor, key: &str, value: Value) {
    match d.items.iter_mut().find(|(k, _)| k.is(key)) {
        Some((_, v)) => *v = value,
        None => d.items.push((crate::descriptor::Id::new(key), value)),
    }
}

impl PsdFile {
    /// Replaces the contents of the smart object on layer `layer`, as Photoshop's "Replace
    /// Contents" does when the new file fills the same place: the embedded file is swapped, its
    /// size recorded, a warp mesh scaled to the new size, and every layer showing that file is
    /// drawn again where it is placed. The saved composite is then redrawn from the layers where
    /// those layers were and are now ([`PsdFile::redraw_composite`]), so other programs show the
    /// new contents; what that drawing approximates is returned. Only 8-bit RGB documents, and
    /// placements without preset warps. On an error the document is as it was: the work is done
    /// on a copy, kept only when every step succeeds.
    pub fn replace_smart_object(&mut self, layer: usize, contents: Contents<'_>) -> Result<Vec<String>> {
        let mut work = self.clone();
        let notes = work.replace_smart_object_in_place(layer, contents)?;
        *self = work;
        Ok(notes)
    }

    fn replace_smart_object_in_place(&mut self, layer: usize, contents: Contents<'_>) -> Result<Vec<String>> {
        if self.header.depth != 8 || self.header.color_mode != crate::header::ColorMode::Rgb {
            return Err(PsdError::Unsupported("replacing smart objects in other than 8-bit RGB documents".into()));
        }
        if contents.rgba.len() != contents.width * contents.height * 4 || contents.width == 0 || contents.height == 0 {
            return Err(PsdError::invalid("contents: pixels are not width × height RGBA"));
        }
        let placed = self.smart_objects();
        let id = placed.iter().find(|s| s.layer == layer).map(|s| s.object.uuid.clone()).ok_or_else(|| PsdError::invalid("not a smart object layer"))?;
        // A split warp's patches are not scaled to new contents here, and a custom warp whose mesh doesn't read would be
        // drawn unwarped while the file keeps it: both are refused rather than drawn wrong.
        let ours: Vec<&Placed> = placed.iter().filter(|s| s.object.uuid == id).collect();
        if ours.iter().any(|s| s.split_warp) {
            return Err(PsdError::Unsupported("replacing a smart object with a split warp".into()));
        }
        if ours.iter().any(|s| s.object.warp.is_none() && s.warp_style.as_deref().is_some_and(|w| w != "warpNone")) {
            return Err(PsdError::Unsupported("replacing a smart object whose warp does not read".into()));
        }
        // A preset warp is drawn by upstream's own approximation of each style, not Photoshop's curves.
        if let Some(style) = placed.iter().filter(|s| s.object.uuid == id).find_map(|s| s.object.warp.as_ref().filter(|w| w.style != "warpCustom").map(|w| w.style.clone())) {
            return Err(PsdError::Unsupported(format!("drawing a smart object warped by the {style} preset")));
        }
        self.replace_embedded(&id, &contents)?;
        let (width, height) = (contents.width as f64, contents.height as f64);
        let version = self.header.version;
        for record in self.layers_mut().iter_mut() {
            let Some(block) = record.blocks.iter_mut().find(|b| matches!(&b.key, b"SoLd" | b"SoLE")) else { continue };
            let Ok(placed) = placed_descriptor(&block.data) else { continue };
            let same = matches!(placed.descriptor.get("Idnt"), Some(Value::Text(t)) if t.to_string_lossy().trim_end_matches('\0') == id);
            if !same {
                continue;
            }
            let mut d = placed.descriptor.clone();
            let old = object(d.get("Sz  ")).and_then(|s| Some([number(s.get("Wdth"))?, number(s.get("Hght"))?])).unwrap_or([width, height]);
            let size = Descriptor::new("Pnt ").with("Wdth", Value::Double(width)).with("Hght", Value::Double(height));
            set(&mut d, "Sz  ", Value::Descriptor(size));
            if let Some(Value::Descriptor(warp)) = d.items.iter_mut().find(|(k, _)| k.is("warp")).map(|(_, v)| v) {
                scale_warp(warp, [width / old[0], height / old[1]]);
            }
            let rest = block.data.get(8..).ok_or_else(|| PsdError::invalid("SoLd: truncated"))?;
            let used = VersionedDescriptor::parse_prefix(rest)?.1;
            let mut data = block.data[..8].to_vec();
            data.extend_from_slice(&VersionedDescriptor { descriptor: d, ..placed }.to_bytes());
            data.extend_from_slice(&rest[used..]);
            block.data = data;
            block.padding = None;
        }
        // Draw every layer that shows the file, now that its placement knows the new size.
        let mut changed: Option<crate::layer::Rect> = None;
        let mut grow = |r: crate::layer::Rect| {
            if r.is_empty() {
                return;
            }
            changed = Some(match changed {
                None => r,
                Some(c) => crate::layer::Rect { top: c.top.min(r.top), left: c.left.min(r.left), bottom: c.bottom.max(r.bottom), right: c.right.max(r.right) },
            });
        };
        let mut filtered = Vec::new();
        for so in self.smart_objects().into_iter().filter(|s| s.object.uuid == id) {
            let image = render(&so, contents.rgba, contents.width, contents.height, 4)?;
            if let Some(record) = self.layers_mut().get_mut(so.layer) {
                grow(record.rect);
                set_pixels(record, &image, version)?;
                grow(record.rect);
                if so.filters {
                    filtered.push(record.name());
                }
            }
        }
        let mut notes = match changed {
            Some(region) => self.redraw_composite(Some(region))?,
            None => Vec::new(),
        };
        if !filtered.is_empty() {
            notes.push(format!("smart filters not applied to the new contents: {}", filtered.join(", ")));
        }
        Ok(notes)
    }

    /// Swaps the bytes, name and type of the embedded file `id` in the `lnk2`/`lnk3` blocks,
    /// keeping its id, creator and the fields after the data.
    fn replace_embedded(&mut self, id: &str, contents: &Contents<'_>) -> Result<()> {
        for block in self.global_blocks.iter_mut().filter(|b| matches!(&b.key, b"lnk2" | b"lnk3" | b"lnkD")) {
            let items: Vec<Vec<u8>> = linked_items(&block.data).into_iter().map(<[u8]>::to_vec).collect();
            let mut found = false;
            let mut data = Vec::with_capacity(block.data.len());
            for item in items {
                let replaced = match embedded_layout(&item) {
                    Some(layout) if item[layout.id.clone()] == *id.as_bytes() => {
                        found = true;
                        let mut out = item[..layout.name_count].to_vec();
                        let name: Vec<u16> = contents.name.encode_utf16().chain([0]).collect();
                        out.extend_from_slice(&(name.len() as u32).to_be_bytes());
                        out.extend(name.iter().flat_map(|c| c.to_be_bytes()));
                        out.extend_from_slice(&contents.file_type);
                        out.extend_from_slice(&item[layout.type_at + 4..layout.type_at + 8]);
                        out.extend_from_slice(&(contents.file.len() as u64).to_be_bytes());
                        // The old file's open options (a PDF's page, say) do not fit the new one.
                        out.push(0);
                        out.extend_from_slice(contents.file);
                        out.extend_from_slice(&item[layout.data.end..]);
                        out
                    }
                    _ => item,
                };
                data.extend_from_slice(&(replaced.len() as u64).to_be_bytes());
                data.extend_from_slice(&replaced);
                data.extend(std::iter::repeat_n(0u8, (4 - replaced.len() % 4) % 4));
            }
            if found {
                block.data = data;
                block.padding = None;
                return Ok(());
            }
        }
        Err(PsdError::invalid(format!("no embedded file {id}")))
    }
}

/// Scales a custom warp's bounds and mesh points from its corner by `factor` (new size over old).
fn scale_warp(warp: &mut Descriptor, factor: [f64; 2]) {
    let mut origin = [0.0, 0.0];
    if let Some(Value::Descriptor(b)) = warp.items.iter_mut().find(|(k, _)| k.is("bounds")).map(|(_, v)| v) {
        let get = |b: &Descriptor, k: &str| number(b.get(k)).unwrap_or(0.0);
        let (left, top, right, bottom) = (get(b, "Left"), get(b, "Top "), get(b, "Rght"), get(b, "Btom"));
        origin = [left, top];
        for (key, value) in [("Rght", left + (right - left) * factor[0]), ("Btom", top + (bottom - top) * factor[1])] {
            if let Some((_, Value::UnitFloat { value: x, .. } | Value::Double(x))) = b.items.iter_mut().find(|(k, _)| k.is(key)) {
                *x = value;
            }
        }
    }
    let Some(Value::Descriptor(envelope)) = warp.items.iter_mut().find(|(k, _)| k.is("customEnvelopeWarp")).map(|(_, v)| v) else { return };
    let Some(Value::ObjectArray(points)) = envelope.items.iter_mut().find(|(k, _)| k.is("meshPoints")).map(|(_, v)| v) else { return };
    for (key, axis) in [("Hrzn", 0), ("Vrtc", 1)] {
        if let Some((_, Value::UnitFloats { values, .. })) = points.body.items.iter_mut().find(|(k, _)| k.is(key)) {
            for v in values.iter_mut() {
                *v = origin[axis] + (*v - origin[axis]) * factor[axis];
            }
        }
    }
}

/// Puts `image` in a layer: its rectangle, and the colour and transparency channels re-encoded
/// with the compression they had (RLE when none). A user mask keeps its own rectangle and data.
fn set_pixels(record: &mut crate::layer::LayerRecord, image: &RgbaImage, version: crate::header::Version) -> Result<()> {
    let (w, h) = (image.width as usize, image.height as usize);
    record.rect = crate::layer::Rect::from_xywh(image.left, image.top, image.width, image.height);
    let compression = record.channels.iter().find(|c| c.id >= -1).and_then(|c| c.compression).unwrap_or(crate::compression::Compression::Rle);
    let plane = |k: usize| image.data.iter().skip(k).step_by(4).copied().collect::<Vec<u8>>();
    let mut channels = Vec::with_capacity(record.channels.len().max(4));
    for (id, k) in [(-1i16, 3usize), (0, 0), (1, 1), (2, 2)] {
        channels.push(crate::layer::ChannelData::encode(id, compression, &plane(k), w, h, 8, version)?);
    }
    channels.extend(record.channels.iter().filter(|c| c.id < -1).cloned());
    record.channels = channels;
    Ok(())
}
