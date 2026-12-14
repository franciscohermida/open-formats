//! Drawing a document from its layers, and flattening it to a chosen size.
//!
//! [`PsdFile::composite_layers`] draws the visible layers bottom to top with their blend modes,
//! opacity and fill, pixel and vector masks, clipping groups, pass-through or isolated groups,
//! adjustment layers and layer effects (`composite/effects.rs`). What it leaves out (other adjustments and
//! effects, Blend If, knockouts, feathered masks) it names in [`Composite::approximations`], one
//! entry per kind with the layers concerned, so a caller can tell an exact drawing from a rough
//! one. [`PsdFile::flatten`] gives either that drawing or the composite Photoshop saved,
//! area-averaged to any size.
//!
//! The document is drawn one row at a time, so memory stays at a few rows per group level and
//! one row of each layer channel: run-length and raw channels are read by row, zip channels are
//! inflated as a stream. A layer or group with effects is the exception: it is drawn whole over its
//! region when the rows reach it (about 50 to 100 bytes a pixel, the most allowed set by
//! `MAX_FX_BYTES`), and let go after; groups and fill layers without a vector mask take the whole
//! canvas. Without effects, a 300 MB layered PSB flattens in about the memory of its output; taken
//! from the saved composite, the whole merged image is decoded first.
//!
//! A clipping base's Fill fades the layers clipped to it as well as its own pixels: at Fill 0 they
//! vanish with it, at 50% they show at half strength (Photoshop 2026, equal to the level).
//!
//! The blend formulas are Photoshop's, as measured and documented by photocraft's compositor
//! (`crates/color/src/blend.rs` and `crates/compose/src/psblend.rs`, MIT or Apache-2.0): Soft
//! Light's upper half, the source extremes of Vivid Light, Hard Mix as thresholded Vivid Light,
//! and the "special eight" modes whose Fill is not plain coverage.

use std::collections::BTreeMap;
use std::io::Read;

use crate::blend::BlendMode;
use crate::compression::{Compression, PlaneLayout, packbits, unpredict};
use crate::descriptor::{Descriptor, Value, VersionedDescriptor};
use crate::error::{PsdError, Result};
use crate::file::PsdFile;
use crate::header::{ColorMode, Version};
use crate::layer::{CHANNEL_REAL_USER_MASK, CHANNEL_TRANSPARENCY, CHANNEL_USER_MASK, ChannelData, LayerMask, LayerRecord, Rect};
use crate::path::VectorMaskBlock;

mod effects;
use crate::pixels::RgbaImage;
use crate::tree::LayerNode;

/// A document drawn from its layers.
#[derive(Debug, Clone, PartialEq)]
pub struct Composite {
    /// The drawing, straight (not premultiplied) RGBA.
    pub image: RgbaImage,
    /// What was left out or drawn approximately, as sentences naming the layers, e.g.
    /// `"layer effects not drawn: Shadow, Glow"`. Empty when the drawing follows every layer.
    pub approximations: Vec<String>,
}

/// Which picture [`PsdFile::flatten`] starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// The composite Photoshop saved with the file (what Pillow and most viewers show).
    Saved,
    /// A drawing from the layers ([`PsdFile::composite_layers`]).
    Layers,
    /// The saved composite when the file has one, else the layers. A file saved without
    /// "Maximize compatibility" stores a blank composite and says so (resource 1057).
    #[default]
    Auto,
}

/// A flattened document.
#[derive(Debug, Clone, PartialEq)]
pub struct Flattened {
    /// The picture at the requested size, straight RGBA.
    pub image: RgbaImage,
    /// Whether it was drawn from the layers rather than taken from the saved composite.
    pub from_layers: bool,
    /// As [`Composite::approximations`]; empty for the saved composite.
    pub approximations: Vec<String>,
}

/// One pixel: straight RGB and alpha, 0 to 1.
type Px = [f32; 4];

impl PsdFile {
    /// Draws the document from its layers at full size. See the [module](self) for what is drawn.
    pub fn composite_layers(&self) -> Result<Composite> {
        let (w, h) = (self.header.width as usize, self.header.height as usize);
        let len = w.checked_mul(h).and_then(|n| n.checked_mul(4)).filter(|&n| n as u64 <= crate::compression::MAX_DECODED_BYTES);
        let len = len.ok_or(PsdError::LimitExceeded("RGBA output exceeds MAX_DECODED_BYTES"))?;
        let mut data = Vec::new();
        data.try_reserve_exact(len).map_err(|_| PsdError::LimitExceeded("not enough memory for the composite"))?;
        let approximations = self.draw_rows(|_, row| data.extend(row.iter().flat_map(|p| to_u8(*p))))?.notes;
        Ok(Composite { image: RgbaImage { left: 0, top: 0, width: w as u32, height: h as u32, data }, approximations })
    }

    /// The document as one picture of `width` × `height` pixels (area-averaged from the full
    /// size, so a smaller size is a true reduction), drawn from `source`.
    pub fn flatten(&self, width: u32, height: u32, source: Source) -> Result<Flattened> {
        let (w, h) = (self.header.width as usize, self.header.height as usize);
        if width == 0 || height == 0 || w == 0 || h == 0 {
            return Err(PsdError::invalid("flatten: empty size"));
        }
        let out_len = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
        if out_len.is_none_or(|n| n as u64 > crate::compression::MAX_DECODED_BYTES) {
            return Err(PsdError::LimitExceeded("flatten output exceeds MAX_DECODED_BYTES"));
        }
        let saved = match source {
            Source::Layers => false,
            Source::Saved => true,
            Source::Auto => self.has_real_merged_data() != Some(false) || self.layers().is_empty(),
        };
        let mut resample = Resampler::new(w, h, width as usize, height as usize);
        let approximations = if saved {
            let image = self.composite_rgba8()?;
            let mut row = vec![[0.0f32; 4]; w];
            for (y, line) in image.data.chunks_exact(w * 4).enumerate() {
                for (p, c) in row.iter_mut().zip(line.as_chunks::<4>().0) {
                    *p = c.map(|v| f32::from(v) / 255.0);
                }
                resample.push(y, &row);
            }
            Vec::new()
        } else {
            self.draw_rows(|y, row| resample.push(y, row))?.notes
        };
        Ok(Flattened { image: RgbaImage { left: 0, top: 0, width, height, data: resample.finish() }, from_layers: !saved, approximations })
    }

    /// Redraws the composite saved in the file from its layers inside `region` (the whole
    /// document when `None`), leaving the rest as it was, and returns the approximations of the
    /// drawing ([`Composite::approximations`]). After an edit (a replaced smart object, say) this
    /// keeps the picture other programs show, which is the saved composite, in step with the
    /// layers. Only 8-bit RGB and grayscale documents; a transparent composite is stored over
    /// white, as Photoshop stores it.
    pub fn redraw_composite(&mut self, region: Option<Rect>) -> Result<Vec<String>> {
        let (mode, depth) = (self.header.color_mode, self.header.depth);
        if depth != 8 || !matches!(mode, ColorMode::Rgb | ColorMode::Grayscale) {
            return Err(PsdError::Unsupported(format!("redrawing the composite of a {depth}-bit {mode:?} document")));
        }
        let colors = if mode == ColorMode::Rgb { 3 } else { 1 };
        let (w, h) = (self.header.width as usize, self.header.height as usize);
        let plane = w * h;
        let alpha = self.merged_has_alpha();
        let mut planes = self.decode_merged()?;
        if planes.len() < (colors + usize::from(alpha)) * plane {
            return Err(PsdError::invalid("merged image shorter than its channels"));
        }
        let r = region.unwrap_or(Rect::from_xywh(0, 0, w as u32, h as u32));
        let clampx = |v: i32| (v.max(0) as usize).min(w);
        let clampy = |v: i32| (v.max(0) as usize).min(h);
        let (x0, x1, y0, y1) = (clampx(r.left), clampx(r.right), clampy(r.top), clampy(r.bottom));
        let drawing = self.draw_rows(|y, row| {
            if y < y0 || y >= y1 {
                return;
            }
            for (x, p) in row.iter().enumerate().take(x1).skip(x0) {
                let [r, g, b, a] = to_u8(*p);
                let i = y * w + x;
                let values = [r, g, b];
                for (k, &v) in values.iter().take(colors).enumerate() {
                    // Over white: c·a + (1 − a), as Photoshop stores a transparent composite.
                    planes[k * plane + i] = if alpha { ((u32::from(v) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255) as u8 } else { v };
                }
                if alpha {
                    planes[colors * plane + i] = a;
                }
            }
        })?;
        let compression = match self.image_data.compression {
            Compression::Unknown(_) => Compression::Rle,
            c => c,
        };
        self.image_data = crate::image_data::ImageData::encode(compression, &planes, &self.header)?;
        // Effects the drawing leaves out are lost from the saved composite where it was redrawn
        // (the rest keeps Photoshop's picture of them): said in so many words.
        let mut notes = drawing.notes;
        let touched: Vec<String> = drawing
            .undrawn
            .into_iter()
            .filter(|(_, l)| l.left < x1 as i32 && l.right > x0 as i32 && l.top < y1 as i32 && l.bottom > y0 as i32)
            .map(|(name, _)| name)
            .collect();
        if !touched.is_empty() {
            notes.push(format!("the saved composite lost layer effects where it was redrawn: {}", names(&touched)));
        }
        Ok(notes)
    }

    /// Draws the layers row by row, handing each finished row to `emit`; returns the
    /// approximations and the layers whose effects were not all drawn.
    fn draw_rows(&self, mut emit: impl FnMut(usize, &[Px])) -> Result<Drawing> {
        let h = &self.header;
        h.validate()?;
        if !matches!(h.color_mode, ColorMode::Rgb | ColorMode::Grayscale | ColorMode::Cmyk) {
            return Err(PsdError::Unsupported(format!("drawing layers in color mode {:?}", h.color_mode)));
        }
        if !matches!(h.depth, 8 | 16 | 32) {
            return Err(PsdError::Unsupported(format!("drawing layers at depth {}", h.depth)));
        }
        let light = match self.resource(crate::resources::ids::GLOBAL_ANGLE).and_then(|r| r.parsed()) {
            Some(Ok(crate::resources::ResourceData::GlobalAngle(a))) => a as f32,
            _ => 120.0,
        };
        let mut cx = Cx {
            width: h.width as usize,
            height: h.height as usize,
            depth: h.depth,
            version: h.version,
            mode: h.color_mode,
            light,
            notes: BTreeMap::new(),
            undrawn: Vec::new(),
        };
        if h.color_mode == ColorMode::Cmyk {
            cx.note("CMYK document blended in RGB", None);
        }
        if h.depth == 32 {
            cx.note("32-bit document blended as stored values, without its tone mapping", None);
        }
        let tree = self.layer_tree_max_depth(256);
        let mut nodes = build(self, &tree, &mut cx);
        let mut row = vec![[0.0f32; 4]; cx.width];
        for y in 0..cx.height {
            row.fill([0.0; 4]);
            draw_stack(&mut nodes, y, &mut row, &cx)?;
            emit(y, &row);
        }
        let notes =
            cx.notes.into_iter().map(|(what, layers)| if layers.is_empty() { what.to_string() } else { format!("{what}: {}", names(&layers)) }).collect();
        Ok(Drawing { notes, undrawn: cx.undrawn })
    }
}

/// What [`PsdFile::draw_rows`] reports.
struct Drawing {
    notes: Vec<String>,
    /// Layers with effects the drawing leaves out, and their rectangles.
    undrawn: Vec<(String, Rect)>,
}

fn names(layers: &[String]) -> String {
    const SHOWN: usize = 8;
    let mut s = layers.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if layers.len() > SHOWN {
        s.push_str(&format!(" and {} more", layers.len() - SHOWN));
    }
    s
}

fn to_u8(p: Px) -> [u8; 4] {
    p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// What the whole drawing shares.
struct Cx {
    width: usize,
    height: usize,
    depth: u16,
    version: Version,
    mode: ColorMode,
    /// The document's global light angle (resource 1037), for shadows that use it.
    light: f32,
    notes: BTreeMap<&'static str, Vec<String>>,
    undrawn: Vec<(String, Rect)>,
}

impl Cx {
    fn note(&mut self, what: &'static str, layer: Option<&LayerRecord>) {
        let list = self.notes.entry(what).or_default();
        if let Some(l) = layer {
            list.push(l.name());
        }
    }
}

// ---- the layer tree as drawn ----

struct Node<'a> {
    visible: bool,
    clipped: bool,
    blend: BlendMode,
    opacity: f32,
    fill: f32,
    mask: Option<PixelMask<'a>>,
    vector: Option<VectorMask>,
    kind: Kind<'a>,
    fx: Option<Fx>,
}

/// A layer's effects and where they are drawn: the layer's extent grown by their reach, in the
/// document (left, top, right, bottom). Drawn whole when the rows reach it, let go after.
struct Fx {
    effects: effects::Effects,
    /// Left, top, right, bottom; it runs past the canvas where the layer ends at or inside its
    /// edge, so interior effects see transparency there (an inside stroke frames a canvas-sized
    /// layer).
    region: (i64, i64, i64, i64),
    drawn: Option<effects::Drawn>,
}

/// The most memory drawing one layer's effects may hold: within WebAssembly's 4 GB with the file
/// and the rest of the drawing beside it.
const MAX_FX_BYTES: usize = if cfg!(target_pointer_width = "32") { 1 << 30 } else { 8 << 30 };

enum Kind<'a> {
    /// The layer's own pixels.
    Pixels(Channels<'a>),
    /// A solid colour fill layer: its colour over the whole canvas.
    Solid([f32; 3]),
    Group {
        children: Vec<Node<'a>>,
        pass_through: bool,
    },
    /// An adjustment layer: it changes the colours below it.
    Adjustment(Adjust),
    /// Nothing of its own to draw (an empty layer, an adjustment not read).
    Nothing,
}

/// Keys of adjustment layers, which change what is below them instead of drawing.
const ADJUSTMENTS: &[&[u8; 4]] =
    &[b"levl", b"curv", b"brit", b"blnc", b"hue2", b"hue ", b"selc", b"mixr", b"grdm", b"phfl", b"expA", b"vibA", b"thrs", b"nvrt", b"post", b"clrL", b"blwh"];

fn build<'a>(file: &'a PsdFile, nodes: &[LayerNode], cx: &mut Cx) -> Vec<Node<'a>> {
    nodes.iter().filter_map(|n| node(file, n, cx)).collect()
}

fn node<'a>(file: &'a PsdFile, n: &LayerNode, cx: &mut Cx) -> Option<Node<'a>> {
    let record = file.layers().get(n.index())?;
    let visible = record.is_visible();
    let mut blend = record.blend_mode;
    let kind = match n {
        LayerNode::Group { children, .. } => {
            if let Some(m) = record.section_divider().and_then(|s| s.blend_mode) {
                blend = m;
            }
            if visible && record.section_divider().and_then(|s| s.sub_type) == Some(1) {
                cx.note("video groups drawn with every clip at once (a saved composite shows one frame)", Some(record));
            }
            Kind::Group { children: if visible { build(file, children, cx) } else { Vec::new() }, pass_through: blend == BlendMode::PassThrough }
        }
        LayerNode::Layer { .. } if !visible => Kind::Nothing,
        LayerNode::Layer { .. } => {
            if let Some(key) = ADJUSTMENTS.iter().find(|k| record.block(k).is_some()) {
                match record.block(key).and_then(|b| Adjust::read(key, &b.data, cx.mode)) {
                    Some(a) => Kind::Adjustment(a),
                    None => {
                        cx.note("adjustment layers not applied", Some(record));
                        Kind::Nothing
                    }
                }
            } else if let Some(color) = record.block(b"SoCo").and_then(|b| solid_color(&b.data)) {
                Kind::Solid(color)
            } else if record.rect.is_empty() {
                if record.block(b"GdFl").is_some() || record.block(b"PtFl").is_some() {
                    cx.note("gradient and pattern fills without stored pixels left out", Some(record));
                }
                Kind::Nothing
            } else {
                Kind::Pixels(Channels::new(record, cx))
            }
        }
    };
    if visible {
        notes_for(record, cx);
        if matches!(blend, BlendMode::Dissolve | BlendMode::Unknown(_)) {
            cx.note("Dissolve and unknown blend modes drawn as Normal", Some(record));
        }
    }
    if matches!(blend, BlendMode::Dissolve | BlendMode::Unknown(_)) {
        blend = BlendMode::Normal;
    }
    let mut node = Node {
        visible,
        clipped: record.clipping != 0,
        blend,
        opacity: f32::from(record.opacity) / 255.0,
        fill: f32::from(record.fill_opacity()) / 255.0,
        mask: PixelMask::new(record, cx),
        vector: VectorMask::new(record, cx),
        kind,
        fx: None,
    };
    if visible {
        node.fx = layer_effects(record, &node, cx);
    }
    Some(node)
}

/// A visible layer's effects, when it has any the drawing draws; notes for the rest.
fn layer_effects(record: &LayerRecord, node: &Node<'_>, cx: &mut Cx) -> Option<Fx> {
    let (w, h) = (cx.width as i64, cx.height as i64);
    // `lfx2` when there is one and it reads; else the legacy `lrFX`.
    let lfx2 = record.block(b"lfx2").map(|b| effects::read(&b.data));
    let unreadable = matches!(lfx2, Some(None));
    if unreadable {
        cx.note("layer effects that could not be read left out", Some(record));
    }
    let fx = match (lfx2.flatten(), record.block(b"lrFX")) {
        (Some(fx), _) => fx,
        (None, Some(block)) => effects::read_legacy(&block.data),
        (None, None) => effects::Effects::default(),
    };
    if fx.is_empty() && fx.undrawn.is_empty() && !unreadable {
        return None;
    }
    for what in &fx.undrawn {
        cx.note(what, Some(record));
    }
    let extent = match &node.kind {
        Kind::Pixels(_) => (i64::from(record.rect.left), i64::from(record.rect.top), i64::from(record.rect.right), i64::from(record.rect.bottom)),
        Kind::Solid(_) => match &node.vector {
            Some(v) if !v.filled && !v.invert && v.left.is_finite() && v.top.is_finite() => {
                (v.left.floor() as i64, v.top.floor() as i64, v.right.ceil() as i64, v.bottom.ceil() as i64)
            }
            _ => (0, 0, w, h),
        },
        // A group with effects is drawn in isolation, as Photoshop draws it, over the canvas.
        Kind::Group { .. } => (0, 0, w, h),
        _ => return None,
    };
    // What effects reach: the extent grown by their margin. Where the layer goes past the
    // canvas the region stops at the canvas (its pixels there are not read); where it ends at or
    // inside the edge, the region runs on past it, transparent.
    let m = fx.margin();
    let (left, top) = (if extent.0 < 0 { 0 } else { extent.0 - m }, if extent.1 < 0 { 0 } else { extent.1 - m });
    let (right, bottom) = (if extent.2 > w { w } else { extent.2 + m }, if extent.3 > h { h } else { extent.3 + m });
    let reach = Rect { left: left as i32, top: top as i32, right: right as i32, bottom: bottom as i32 };
    let skip = |cx: &mut Cx, what: &'static str| {
        cx.note(what, Some(record));
        cx.undrawn.push((record.name(), reach));
        None
    };
    // Effects on a layer clipped to another are not drawn (the clipping group draws the base's).
    if record.clipping != 0 && !fx.is_empty() {
        return skip(cx, "layer effects on clipped layers not drawn");
    }
    if !fx.undrawn.is_empty() || unreadable {
        cx.undrawn.push((record.name(), reach));
    }
    if fx.is_empty() || right <= left || bottom <= top || right <= 0 || bottom <= 0 || left >= w || top >= h {
        return None;
    }
    let pixels = ((right - left) as usize).saturating_mul((bottom - top) as usize);
    if pixels.saturating_mul(fx.bytes_per_pixel()) > MAX_FX_BYTES {
        return skip(cx, "layer effects not drawn (the layer is too large to draw them in memory)");
    }
    Some(Fx { effects: fx, region: (left, top, right, bottom), drawn: None })
}

/// Notes for what a visible layer carries that the drawing leaves out.
fn notes_for(record: &LayerRecord, cx: &mut Cx) {
    if record.blending_ranges.ranges().iter().any(|r| r.source != [0, 0, 255, 255] || r.dest != [0, 0, 255, 255]) {
        cx.note("Blend If ranges ignored", Some(record));
    }
    if record.block(b"knko").is_some_and(|b| b.data.first().is_some_and(|&v| v != 0)) {
        cx.note("knockouts ignored", Some(record));
    }
}

/// The colour of a `SoCo` block: a version, then a descriptor whose `Clr ` holds `Rd  `,
/// `Grn `, `Bl  ` from 0 to 255.
fn solid_color(data: &[u8]) -> Option<[f32; 3]> {
    let (d, _) = VersionedDescriptor::parse_prefix(data).ok()?;
    let c: &Descriptor = match d.descriptor.get("Clr ")? {
        Value::Descriptor(c) => c,
        _ => return None,
    };
    let get = |k: &str| match c.get(k) {
        Some(Value::Double(v)) => Some(*v as f32 / 255.0),
        _ => None,
    };
    Some([get("Rd  ")?, get("Grn ")?, get("Bl  ")?])
}

// ---- drawing ----

fn draw_stack(nodes: &mut [Node<'_>], y: usize, row: &mut [Px], cx: &Cx) -> Result<()> {
    let mut i = 0;
    while i < nodes.len() {
        let mut j = i + 1;
        while j < nodes.len() && nodes[j].clipped {
            j += 1;
        }
        if let Some((base, clipped)) = nodes[i..j].split_first_mut() {
            draw_node(base, clipped, y, row, cx)?;
        }
        i = j;
    }
    Ok(())
}

fn draw_node(node: &mut Node<'_>, clipped: &mut [Node<'_>], y: usize, row: &mut [Px], cx: &Cx) -> Result<()> {
    if !node.visible || matches!(node.kind, Kind::Nothing) {
        return Ok(());
    }
    let has_clipped = clipped.iter().any(|c| c.visible);
    if let Kind::Adjustment(adj) = &node.kind {
        let k = mask_row(node.mask.as_mut(), node.vector.as_ref(), y, cx)?;
        adj.apply(row, node.blend, node.opacity * node.fill, k.as_deref());
        return Ok(());
    }
    // A layer or group with effects (a pass-through group with them is drawn isolated).
    if let Some(mut fx) = node.fx.take() {
        let done = draw_with_effects(node, clipped, &mut fx, y, row, cx);
        node.fx = Some(fx);
        return done;
    }
    // A pass-through group draws its children straight onto what is below.
    if let Kind::Group { children, pass_through: true } = &mut node.kind
        && !has_clipped
        && node.fill >= 1.0
    {
        let k = mask_row(node.mask.as_mut(), node.vector.as_ref(), y, cx)?;
        if node.opacity >= 1.0 && k.is_none() {
            return draw_stack(children, y, row, cx);
        }
        let before = row.to_vec();
        draw_stack(children, y, row, cx)?;
        for (x, (p, b)) in row.iter_mut().zip(&before).enumerate() {
            let k = node.opacity * k.as_ref().map_or(1.0, |m| m[x]);
            if k < 1.0 {
                *p = mix(*b, *p, k);
            }
        }
        return Ok(());
    }
    let Some((x0, x1, content)) = content_row(node, clipped, y, cx)? else { return Ok(()) };
    for (b, s) in row[x0..x1].iter_mut().zip(&content[x0..x1]) {
        *b = composite_fill(node.blend, *b, *s, node.opacity, node.fill);
    }
    Ok(())
}

/// A layer with effects: drawn whole over its region when the rows first reach it, then laid on
/// each row with its effects.
fn draw_with_effects(node: &mut Node<'_>, clipped: &mut [Node<'_>], fx: &mut Fx, y: usize, row: &mut [Px], cx: &Cx) -> Result<()> {
    let (left, top, right, bottom) = fx.region;
    let yi = y as i64;
    if yi < top || yi >= bottom {
        return Ok(());
    }
    if fx.drawn.is_none() {
        let (w, h) = ((right - left) as usize, (bottom - top) as usize);
        let mut content = Vec::new();
        content.try_reserve_exact(w * h).map_err(|_| PsdError::LimitExceeded("not enough memory to draw a layer's effects"))?;
        content.resize(w * h, [0.0f32; 4]);
        // Only the canvas's rows and columns hold content; the padding stays transparent.
        for yy in top.max(0)..bottom.min(cx.height as i64) {
            if let Some((x0, x1, line)) = content_row(node, clipped, yy as usize, cx)? {
                let (a, b) = ((x0 as i64).max(left), (x1 as i64).min(right));
                if b > a {
                    let r = (yy - top) as usize * w;
                    content[r + (a - left) as usize..r + (b - left) as usize].copy_from_slice(&line[a as usize..b as usize]);
                }
            }
        }
        fx.drawn = Some(effects::draw(&fx.effects, content, w, h, left, top, node.fill, cx.light));
    }
    if let Some(drawn) = &fx.drawn {
        drawn.row(y, row, node.blend, node.opacity);
    }
    if yi + 1 >= bottom.min(cx.height as i64) {
        fx.drawn = None;
    }
    Ok(())
}

/// A node's content on row `y` with the layers clipped to it: the columns it may cover and the
/// row, or `None` when it has nothing there.
fn content_row(node: &mut Node<'_>, clipped: &mut [Node<'_>], y: usize, cx: &Cx) -> Result<Option<(usize, usize, Vec<Px>)>> {
    let mut content = vec![[0.0f32; 4]; cx.width];
    let Some((x0, x1)) = draw_content(node, y, &mut content, cx)? else { return Ok(None) };
    for c in clipped.iter_mut().filter(|c| c.visible) {
        if let Kind::Adjustment(adj) = &c.kind {
            let k = mask_row(c.mask.as_mut(), c.vector.as_ref(), y, cx)?;
            adj.apply(&mut content[x0..x1], c.blend, c.opacity * c.fill, k.as_ref().map(|m| &m[x0..x1]));
            continue;
        }
        let mut source = vec![[0.0f32; 4]; cx.width];
        let Some((c0, c1)) = draw_content(c, y, &mut source, cx)? else { continue };
        let (c0, c1) = (c0.max(x0), c1.min(x1));
        let k = c.opacity * c.fill;
        for (p, s) in content[c0..c1.max(c0)].iter_mut().zip(&source[c0..c1.max(c0)]) {
            let a = s[3] * k;
            if a > 0.0 && p[3] > 0.0 {
                let b = blend_rgb(c.blend, [p[0], p[1], p[2]], [s[0], s[1], s[2]]);
                for i in 0..3 {
                    p[i] += (b[i] - p[i]) * a;
                }
            }
        }
    }
    Ok(Some((x0, x1, content)))
}

/// Draws a node's own content (an isolated group's children, a layer's pixels) into `out` with
/// its masks applied; returns the columns it may cover, or `None` when the row is empty.
fn draw_content(node: &mut Node<'_>, y: usize, out: &mut [Px], cx: &Cx) -> Result<Option<(usize, usize)>> {
    let (x0, x1) = match &mut node.kind {
        Kind::Nothing | Kind::Adjustment(_) => return Ok(None),
        Kind::Solid(c) => {
            out.fill([c[0], c[1], c[2], 1.0]);
            (0, cx.width)
        }
        Kind::Group { children, .. } => {
            draw_stack(children, y, out, cx)?;
            (0, cx.width)
        }
        Kind::Pixels(ch) => match ch.row(y, out, cx)? {
            Some(span) => span,
            None => return Ok(None),
        },
    };
    if let Some(m) = mask_row(node.mask.as_mut(), node.vector.as_ref(), y, cx)? {
        for (p, k) in out[x0..x1].iter_mut().zip(&m[x0..x1]) {
            p[3] *= k;
        }
    }
    Ok(Some((x0, x1)))
}

fn mix(a: Px, b: Px, k: f32) -> Px {
    let wa = a[3] * (1.0 - k);
    let wb = b[3] * k;
    let alpha = wa + wb;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let c = |i: usize| (a[i] * wa + b[i] * wb) / alpha;
    [c(0), c(1), c(2), alpha]
}

/// The product of a node's pixel and vector masks over the row, or `None` when it has neither.
fn mask_row(mask: Option<&mut PixelMask<'_>>, vector: Option<&VectorMask>, y: usize, cx: &Cx) -> Result<Option<Vec<f32>>> {
    if mask.is_none() && vector.is_none() {
        return Ok(None);
    }
    let mut out = vec![1.0f32; cx.width];
    if let Some(m) = mask {
        m.row(y, &mut out, cx)?;
    }
    if let Some(v) = vector {
        v.row(y, &mut out);
    }
    Ok(Some(out))
}

// ---- adjustment layers (read and applied after photocraft's adjust_map.rs and adjust.rs) ----

/// Entries of a tone table: one per 8-bit level.
const LEVELS: usize = 256;

type Tables = Box<[[f32; LEVELS]; 3]>;

enum Adjust {
    /// Levels, Curves, Invert: a table per channel, red, green, blue.
    Tone(Tables),
    /// Hue/Saturation: master shift in degrees, saturation and lightness in -1..=1, and the six
    /// colour ranges' edits (hue, saturation, lightness) as hue-indexed tables when any is set.
    HueSaturation { hue: f32, saturation: f32, lightness: f32, colorize: bool, ranges: Option<Tables> },
    /// Vibrance and its Saturation slider, -1..=1, worked in linear light (`gray`: through the
    /// grey documents' 1.732 power instead of the sRGB curve).
    Vibrance { vibrance: f32, saturation: f32, gray: bool },
}

fn be16(d: &[u8], at: usize) -> Option<u16> {
    d.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn bei16(d: &[u8], at: usize) -> Option<i16> {
    be16(d, at).map(|v| v as i16)
}

fn level(k: usize) -> f32 {
    k as f32 / (LEVELS - 1) as f32
}

impl Adjust {
    /// Reads the adjustments drawn here; others give `None` (and a note).
    fn read(key: &[u8; 4], d: &[u8], mode: ColorMode) -> Option<Self> {
        // Grayscale documents keep their one channel in the first slot; it applies to all three.
        let gray = mode == ColorMode::Grayscale;
        let tables =
            |f: &dyn Fn(usize, f32) -> f32| -> Tables { Box::new(std::array::from_fn(|c| std::array::from_fn(|k| f(if gray { 0 } else { c }, level(k))))) };
        match key {
            b"nvrt" => Some(Adjust::Tone(tables(&|_, v| 1.0 - v))),
            b"levl" => {
                // Version, then records of in black, in white, out black, out white (0..255) and
                // gamma × 100: the master first, then red, green, blue.
                let rec = |at: usize| -> Option<[f32; 5]> {
                    Some([be16(d, at)?, be16(d, at + 2)?, be16(d, at + 4)?, be16(d, at + 6)?, be16(d, at + 8)?].map(f32::from))
                };
                let (m, r, g, b) = (rec(2)?, rec(12)?, rec(22)?, rec(32)?);
                let channels = [r, g, b];
                Some(Adjust::Tone(tables(&|c, v| levels(&m, levels(&channels[c], v)))))
            }
            b"curv" => {
                // A map flag, version (1 or 4), a bit per curve present (0 master, 1 to 3 red,
                // green, blue), then each curve: a point count and (output, input) pairs, or 256
                // output bytes when drawn with the pencil.
                let pencil = *d.first()? != 0;
                if !matches!(be16(d, 1)?, 1 | 4) {
                    return None;
                }
                let bits = u32::from_be_bytes(d.get(3..7)?.try_into().ok()?);
                let mut at = 7;
                let mut curves: Vec<Vec<(f32, f32)>> = vec![Vec::new(); 5];
                for bit in 0..32usize {
                    if bits & (1 << bit) == 0 {
                        continue;
                    }
                    let points: Vec<(f32, f32)> = if pencil {
                        let map = d.get(at..at + LEVELS)?;
                        at += LEVELS;
                        map.iter().enumerate().map(|(k, &o)| (level(k), f32::from(o) / 255.0)).collect()
                    } else {
                        let n = usize::from(be16(d, at)?);
                        at += 2;
                        let mut p = Vec::with_capacity(n.min(64));
                        for _ in 0..n {
                            p.push((f32::from(be16(d, at + 2)?) / 255.0, f32::from(be16(d, at)?) / 255.0));
                            at += 4;
                        }
                        p
                    };
                    if let Some(slot) = curves.get_mut(bit) {
                        *slot = points;
                    }
                }
                let lut = |p: &[(f32, f32)]| if pencil { polyline(p) } else { spline(p) };
                let master = lut(&curves[0]);
                let channels = [lut(&curves[1]), lut(&curves[2]), lut(&curves[3])];
                Some(Adjust::Tone(tables(&|c, v| lookup(&master, lookup(&channels[c], v)))))
            }
            b"hue2" => {
                // Version, colorize flag, padding; the colorize values, then the master's (hue in
                // degrees, saturation and lightness in percent); then six ranges of four bounds
                // (degrees) and their hue, saturation and lightness.
                let colorize = *d.get(2)? != 0;
                let base = if colorize { 4 } else { 10 };
                let v = |at: usize| bei16(d, at).map(f32::from);
                let mut ranges = Vec::new();
                for i in 0..6 {
                    let at = 16 + i * 14;
                    if let (Some(a), Some(b), Some(c), Some(e), Some(h), Some(s), Some(l)) =
                        (v(at), v(at + 2), v(at + 4), v(at + 6), v(at + 8), v(at + 10), v(at + 12))
                        && (h, s, l) != (0.0, 0.0, 0.0)
                    {
                        ranges.push(([a, b, c, e], [h, s / 100.0, l / 100.0]));
                    }
                }
                let table =
                    |i: usize| -> [f32; LEVELS] { std::array::from_fn(|k| ranges.iter().map(|(b, e)| range_weight(*b, level(k) * 360.0) * e[i]).sum()) };
                let ranges: Option<Tables> = (!colorize && !ranges.is_empty()).then(|| Box::new([table(0), table(1), table(2)]));
                Some(Adjust::HueSaturation {
                    hue: v(base)?,
                    saturation: (v(base + 2)? / 100.0).clamp(-1.0, 1.0),
                    lightness: (v(base + 4)? / 100.0).clamp(-1.0, 1.0),
                    colorize,
                    ranges,
                })
            }
            b"vibA" => {
                // A versioned descriptor with `vibrance` and `Strt` (saturation), -100..=100;
                // Photoshop leaves out a key whose value is 0.
                let (desc, _) = VersionedDescriptor::parse_prefix(d).ok()?;
                let get = |k: &str| match desc.descriptor.get(k) {
                    Some(Value::Integer(v)) => *v as f32,
                    Some(Value::Double(v) | Value::UnitFloat { value: v, .. }) => *v as f32,
                    _ => 0.0,
                };
                Some(Adjust::Vibrance { vibrance: get("vibrance").clamp(-100.0, 100.0) / 100.0, saturation: get("Strt").clamp(-100.0, 100.0) / 100.0, gray })
            }
            _ => None,
        }
    }

    /// Adjusts `row` and blends the result back with `mode` at `k` (opacity × fill × mask).
    fn apply(&self, row: &mut [Px], mode: BlendMode, k: f32, mask: Option<&[f32]>) {
        for (x, p) in row.iter_mut().enumerate() {
            let k = k * mask.map_or(1.0, |m| m.get(x).copied().unwrap_or(1.0));
            if k <= 0.0 || p[3] <= 0.0 {
                continue;
            }
            let c = [p[0], p[1], p[2]];
            let adjusted = match self {
                Adjust::Tone(t) => std::array::from_fn(|i| lookup(&t[i], c[i])),
                Adjust::HueSaturation { hue, saturation, lightness, colorize, ranges } => {
                    let (dh, ds, dl) = match ranges {
                        Some(t) => {
                            // Range edits follow the pixel's own hue, fading out toward grey.
                            let h0 = rgb_to_hsl(c).0;
                            let chroma = ((c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) * 4.0).min(1.0);
                            (lookup(&t[0], h0) * chroma, lookup(&t[1], h0) * chroma, lookup(&t[2], h0) * chroma)
                        }
                        None => (0.0, 0.0, 0.0),
                    };
                    let out = hue_saturation(c, hue + dh, (saturation + ds).clamp(-1.0, 1.0), *lightness, *colorize);
                    // A range's lightness moves each channel toward the brightest (raised) or
                    // darkest (lowered) one.
                    let l = dl.clamp(-1.0, 1.0);
                    let target = if l > 0.0 { out[0].max(out[1]).max(out[2]) } else { out[0].min(out[1]).min(out[2]) };
                    out.map(|v| v + (target - v) * l.abs())
                }
                Adjust::Vibrance { vibrance, saturation, gray } => vibrance_px(c, *vibrance, *saturation, *gray),
            };
            let b = blend_rgb(mode, c, adjusted);
            for i in 0..3 {
                p[i] = c[i] + (b[i] - c[i]) * k.min(1.0);
            }
        }
    }
}

/// Reads a table at `v` (0..1), interpolating between entries.
fn lookup(t: &[f32; LEVELS], v: f32) -> f32 {
    let f = v.clamp(0.0, 1.0) * (LEVELS - 1) as f32;
    let i = (f.floor() as usize).min(LEVELS - 2);
    t[i] + (t[i + 1] - t[i]) * (f - i as f32)
}

/// One Levels record (in black, in white, out black, out white on 0..255, gamma × 100) at `v`,
/// on whole levels as Photoshop works, with its bounded shadow toe for gamma above 1.
fn levels(r: &[f32; 5], v: f32) -> f32 {
    let [ib, iw, ob, ow] = [r[0] / 255.0, r[1] / 255.0, r[2] / 255.0, r[3] / 255.0];
    let range = (iw - ib).max(1e-6);
    let v = (v * 255.0).round() / 255.0;
    let u = (((v - ib) / range).clamp(0.0, 1.0) * 255.0 + 0.5 + 1e-3).floor() / 255.0;
    let g = (r[4] / 100.0).max(0.01);
    let t = if g > 1.0 {
        let power = u.powf(1.0 / g);
        let line = 0.93 * 2.0f32.powf(g) * u;
        if power <= 1e-6 || line <= 1e-6 { power.min(line) } else { (power.powf(-10.0) + line.powf(-10.0)).powf(-0.1) }
    } else {
        u.powf(1.0 / g)
    };
    ob + t * (ow - ob)
}

/// A Curves curve: a natural cubic spline through its points (overshooting between them as
/// Photoshop's does), flat outside the first and last, clamped to 0..1. No points: identity.
fn spline(points: &[(f32, f32)]) -> [f32; LEVELS] {
    let mut p: Vec<(f64, f64)> = points.iter().map(|&(a, b)| (f64::from(a), f64::from(b))).collect();
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    p.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    if p.len() < 2 {
        return std::array::from_fn(level);
    }
    let n = p.len();
    let mut m2 = vec![0.0f64; n];
    if n > 2 {
        let (mut c, mut d) = (vec![0.0f64; n], vec![0.0f64; n]);
        for i in 1..n - 1 {
            let (h0, h1) = (p[i].0 - p[i - 1].0, p[i + 1].0 - p[i].0);
            let r = (p[i + 1].1 - p[i].1) / h1 - (p[i].1 - p[i - 1].1) / h0;
            let denom = (h0 + h1) / 3.0 - h0 / 6.0 * c[i - 1];
            c[i] = h1 / 6.0 / denom;
            d[i] = (r - h0 / 6.0 * d[i - 1]) / denom;
        }
        for i in (1..n - 1).rev() {
            m2[i] = d[i] - c[i] * m2[i + 1];
        }
    }
    std::array::from_fn(|k| {
        let t = f64::from(level(k));
        if t <= p[0].0 {
            return p[0].1.clamp(0.0, 1.0) as f32;
        }
        if t >= p[n - 1].0 {
            return p[n - 1].1.clamp(0.0, 1.0) as f32;
        }
        let i = p.windows(2).position(|w| t <= w[1].0).unwrap_or(n - 2);
        let h = p[i + 1].0 - p[i].0;
        let (a, b) = ((p[i + 1].0 - t) / h, (t - p[i].0) / h);
        let y = a * p[i].1 + b * p[i + 1].1 + ((a * a * a - a) * m2[i] + (b * b * b - b) * m2[i + 1]) * h * h / 6.0;
        y.clamp(0.0, 1.0) as f32
    })
}

/// A pencil-drawn curve: its 256 outputs.
fn polyline(points: &[(f32, f32)]) -> [f32; LEVELS] {
    std::array::from_fn(|k| points.get(k).map_or(level(k), |p| p.1.clamp(0.0, 1.0)))
}

/// How much hue `deg` belongs to a Hue/Saturation range with sliders `b` (degrees: fade in from,
/// full from, full to, fade out to; may wrap past 0).
fn range_weight(b: [f32; 4], deg: f32) -> f32 {
    let rel = |v: f32| (v - b[0]).rem_euclid(360.0);
    let p = rel(b[1]);
    let q = rel(b[2]).max(p);
    let r = rel(b[3]).max(q);
    let h = rel(deg);
    if h <= p {
        if p <= 0.0 { 1.0 } else { h / p }
    } else if h <= q {
        1.0
    } else if h <= r {
        if r <= q { 1.0 } else { (r - h) / (r - q) }
    } else {
        0.0
    }
}

/// Photoshop's Hue/Saturation on one colour: lightness first, then the hue turned and the
/// saturation scaled (raised by dividing by 1 − s); Colorize sets hue and saturation instead.
fn hue_saturation(c: [f32; 3], hue: f32, s: f32, l: f32, colorize: bool) -> [f32; 3] {
    let lighten = |v: f32| if l > 0.0 { v + (1.0 - v) * l } else { v * (1.0 + l) };
    if colorize {
        let (_, _, ll) = rgb_to_hsl(c);
        return hsl_to_rgb(hue.rem_euclid(360.0) / 360.0, s.abs().min(1.0), lighten(ll));
    }
    let (hh, ss, ll) = rgb_to_hsl(c.map(lighten));
    let hh = (hh + hue / 360.0).rem_euclid(1.0);
    let ss = if s > 0.0 { ss / (1.0 - s).max(1.0 / 512.0) } else { ss * (1.0 + s) }.clamp(0.0, 1.0);
    hsl_to_rgb(hh, ss, ll)
}

/// Photoshop's Vibrance on one colour (photocraft's measurements and fit): in linear light,
/// Saturation moves each channel away from the grey 0.288 R + 0.712 G by 1 + s; Vibrance changes
/// HSV saturation and value keeping the hue, more on dull colours and less on skin tones.
fn vibrance_px(c: [f32; 3], v: f32, s: f32, gray: bool) -> [f32; 3] {
    let decode = |x: f32| if gray { x.max(0.0).powf(1.732) } else { srgb_to_linear(x) };
    let encode = |x: f32| if gray { x.max(0.0).powf(1.0 / 1.732) } else { linear_to_srgb(x) };
    let mut l = c.map(decode);
    if v != 0.0 {
        l = vibrance_linear(l, v);
    }
    if s != 0.0 {
        let g = 0.288 * l[0] + 0.712 * l[1];
        l = l.map(|x| (g + (1.0 + s) * (x - g)).clamp(0.0, 1.0));
    }
    l.map(|x| encode(x.clamp(0.0, 1.0)))
}

fn vibrance_linear(c: [f32; 3], v: f32) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    if mx <= 0.0 || mx - mn <= 1e-9 {
        return c;
    }
    let t = 1.0 - mn / mx;
    let shape = t * (1.0 - t) * (2.0 - t + t * t) * mx * (1.0 - mx).max(0.0);
    let (t2, v2) = if v < 0.0 {
        let a = -v;
        (t * (1.0 - a / 4.0) * (1.0 - a + a * t * (1.0 + t) / 2.0), mx - a * shape)
    } else {
        let [c0, c1, p, q, r0, ra, rt] = [0.5001f32, 0.0887, 0.4374, 0.7573, -0.8113, 0.5154, 2.8026];
        let d = mx - mn;
        let hue = 60.0
            * if mx == c[0] {
                ((c[1] - c[2]) / d).rem_euclid(6.0)
            } else if mx == c[1] {
                (c[2] - c[0]) / d + 2.0
            } else {
                (c[0] - c[1]) / d + 4.0
            };
        // Skin: hues 0–30°, fading out by 45° and in from 300°.
        let skin = if hue <= 30.0 {
            1.0
        } else if hue < 45.0 {
            (45.0 - hue) / 15.0
        } else if hue < 300.0 {
            0.0
        } else {
            (hue - 300.0) / 60.0
        };
        let a = v * (1.0 - skin) + 0.64 * v.powf(1.6) * skin;
        let boost = (c0 * a + c1 * a * a) * t.powf(p) * (1.0 - t).powf(q) * ((r0 + ra * a + rt * (1.0 - t)) * (1.0 - mx).max(0.0)).exp();
        ((t * (1.0 + boost)).min(1.0), mx + v / 4.0 * shape)
    };
    let m2 = v2 * (1.0 - t2);
    let k = (v2 - m2) / (mx - mn);
    c.map(|x| m2 + (x - mn) * k)
}

fn srgb_to_linear(v: f32) -> f32 {
    let v = v.max(0.0);
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(v: f32) -> f32 {
    let v = v.max(0.0);
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn rgb_to_hsl(c: [f32; 3]) -> (f32, f32, f32) {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-7 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 0.0 {
        return [l; 3];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

// ---- reading channels by row ----

/// One channel, read a row at a time.
enum Rows<'a> {
    Raw { data: &'a [u8], row_bytes: usize },
    Rle { data: &'a [u8], starts: Vec<(usize, usize)>, row_bytes: usize, scratch: Vec<u8> },
    Zip { stream: Box<flate2::read::ZlibDecoder<&'a [u8]>>, next: usize, predict: bool, width: usize, depth: u16, version: Version },
}

impl<'a> Rows<'a> {
    fn new(ch: &'a ChannelData, width: usize, height: usize, depth: u16, version: Version) -> Result<Self> {
        let layout = PlaneLayout { planes: 1, width, height, depth, version };
        let row_bytes = layout.row_bytes();
        let data = &ch.data[..];
        Ok(match ch.compression {
            Some(Compression::Raw) => {
                if (data.len() as u64) < layout.total_bytes()? {
                    return Err(PsdError::invalid("raw channel shorter than its rectangle"));
                }
                Rows::Raw { data, row_bytes }
            }
            Some(Compression::Rle) => {
                let size = if version.is_psb() { 4 } else { 2 };
                let header = height.checked_mul(size).filter(|&n| n <= data.len()).ok_or_else(|| PsdError::invalid("RLE row counts past the channel"))?;
                let mut starts = Vec::with_capacity(height);
                let mut at = header;
                for c in data[..header].chunks_exact(size) {
                    // Four-byte counts in a PSB: on 32-bit targets the sum can wrap, so it is checked.
                    let len = c.iter().fold(0u64, |v, &b| (v << 8) | u64::from(b));
                    let next =
                        (at as u64).checked_add(len).filter(|&n| n <= data.len() as u64).ok_or_else(|| PsdError::invalid("RLE rows past the channel"))?;
                    starts.push((at, len as usize));
                    at = next as usize;
                }
                Rows::Rle { data, starts, row_bytes, scratch: Vec::with_capacity(row_bytes) }
            }
            Some(c @ (Compression::Zip | Compression::ZipPrediction)) => {
                Rows::Zip { stream: Box::new(flate2::read::ZlibDecoder::new(data)), next: 0, predict: c == Compression::ZipPrediction, width, depth, version }
            }
            Some(Compression::Unknown(c)) => return Err(PsdError::Unsupported(format!("compression method {c}"))),
            None => return Err(PsdError::invalid("channel has no data")),
        })
    }

    /// Reads row `y` into `out` (`row_bytes` long). Zip channels go forward only.
    fn read(&mut self, y: usize, out: &mut [u8]) -> Result<()> {
        match self {
            Rows::Raw { data, row_bytes } => {
                let at = y * *row_bytes;
                out.copy_from_slice(data.get(at..at + *row_bytes).ok_or_else(|| PsdError::invalid("raw row past the channel"))?);
            }
            Rows::Rle { data, starts, row_bytes, scratch } => {
                let &(at, len) = starts.get(y).ok_or_else(|| PsdError::invalid("RLE row past the channel"))?;
                scratch.clear();
                packbits::decode_into(&data[at..at + len], *row_bytes, scratch)?;
                out.copy_from_slice(scratch);
            }
            Rows::Zip { stream, next, predict, width, depth, version } => {
                if y < *next {
                    return Err(PsdError::invalid("zip channel read backwards"));
                }
                while *next <= y {
                    stream.read_exact(out).map_err(|e| PsdError::Decompress(format!("zip channel: {e}")))?;
                    *next += 1;
                }
                if *predict {
                    unpredict(out, &PlaneLayout { planes: 1, width: *width, height: 1, depth: *depth, version: *version })?;
                }
            }
        }
        Ok(())
    }
}

/// Converts a row of big-endian samples to 0..1.
fn samples(bytes: &[u8], depth: u16, out: &mut [f32]) {
    match depth {
        8 => out.iter_mut().zip(bytes).for_each(|(o, &b)| *o = f32::from(b) / 255.0),
        16 => out.iter_mut().zip(bytes.as_chunks::<2>().0).for_each(|(o, b)| *o = f32::from(u16::from_be_bytes(*b)) / 65535.0),
        _ => out.iter_mut().zip(bytes.as_chunks::<4>().0).for_each(|(o, b)| {
            let v = f32::from_be_bytes(*b);
            *o = if v.is_finite() { v } else { 0.0 };
        }),
    }
}

/// A rectangle's span of columns inside the document, and its offset.
fn span(rect: &Rect, width: usize) -> Option<(usize, usize, usize)> {
    let x0 = i64::from(rect.left).max(0);
    let x1 = i64::from(rect.right).min(width as i64);
    (x1 > x0).then(|| (x0 as usize, x1 as usize, (x0 - i64::from(rect.left)) as usize))
}

/// A layer's colour and transparency channels.
struct Channels<'a> {
    record: &'a LayerRecord,
    /// Opened when the first row is read, closed after the last.
    open: Option<(Vec<Option<Rows<'a>>>, Option<Rows<'a>>)>,
    bytes: Vec<u8>,
    plane: Vec<f32>,
}

impl<'a> Channels<'a> {
    fn new(record: &'a LayerRecord, _cx: &mut Cx) -> Self {
        Channels { record, open: None, bytes: Vec::new(), plane: Vec::new() }
    }

    fn row(&mut self, y: usize, out: &mut [Px], cx: &Cx) -> Result<Option<(usize, usize)>> {
        let rect = self.record.rect;
        let ly = y as i64 - i64::from(rect.top);
        if ly < 0 || ly >= rect.height() {
            return Ok(None);
        }
        let Some((x0, x1, skip)) = span(&rect, cx.width) else { return Ok(None) };
        let (w, h) = rect.size()?;
        let colors = match cx.mode {
            ColorMode::Rgb => 3,
            ColorMode::Cmyk => 4,
            _ => 1,
        };
        if self.open.is_none() {
            let open = |id: i16| -> Result<Option<Rows<'a>>> { self.record.channel(id).map(|c| Rows::new(c, w, h, cx.depth, cx.version)).transpose() };
            let mut color = Vec::with_capacity(colors);
            for id in 0..colors as i16 {
                color.push(open(id)?);
            }
            self.open = Some((color, open(CHANNEL_TRANSPARENCY)?));
        }
        let Some((color, alpha)) = self.open.as_mut() else { return Ok(None) };
        let row_bytes = PlaneLayout { planes: 1, width: w, height: 1, depth: cx.depth, version: cx.version }.row_bytes();
        self.bytes.resize(row_bytes, 0);
        self.plane.resize(w, 0.0);
        let n = x1 - x0;
        let ly = ly as usize;
        let mut values: Vec<Vec<f32>> = Vec::with_capacity(colors + 1);
        for c in color.iter_mut() {
            let mut v = vec![if cx.mode == ColorMode::Cmyk { 1.0 } else { 0.0 }; n];
            if let Some(rows) = c {
                rows.read(ly, &mut self.bytes)?;
                samples(&self.bytes, cx.depth, &mut self.plane);
                v.copy_from_slice(&self.plane[skip..skip + n]);
            }
            values.push(v);
        }
        let mut a = vec![1.0f32; n];
        if let Some(rows) = alpha {
            rows.read(ly, &mut self.bytes)?;
            samples(&self.bytes, cx.depth, &mut self.plane);
            a.copy_from_slice(&self.plane[skip..skip + n]);
        }
        for (i, p) in out[x0..x1].iter_mut().enumerate() {
            let rgb = match cx.mode {
                ColorMode::Rgb => [values[0][i], values[1][i], values[2][i]],
                ColorMode::Cmyk => {
                    let k = values[3][i];
                    [values[0][i] * k, values[1][i] * k, values[2][i] * k]
                }
                _ => [values[0][i]; 3],
            };
            *p = [rgb[0], rgb[1], rgb[2], a[i].clamp(0.0, 1.0)];
        }
        if ly + 1 >= h {
            self.open = None;
        }
        Ok(Some((x0, x1)))
    }
}

/// A layer's pixel mask: its channel over its rectangle, its default colour outside.
struct PixelMask<'a> {
    channel: &'a ChannelData,
    rect: Rect,
    default: f32,
    density: f32,
    rows: Option<Rows<'a>>,
    bytes: Vec<u8>,
    plane: Vec<f32>,
}

impl<'a> PixelMask<'a> {
    fn new(record: &'a LayerRecord, cx: &mut Cx) -> Option<Self> {
        let mask: &LayerMask = record.layer_mask()?;
        if mask.disabled() {
            return None;
        }
        // With both a pixel and a vector mask, the pixel mask is the "real" one (-3).
        let (id, rect, default) = match (record.channel(CHANNEL_REAL_USER_MASK), mask.real) {
            (Some(_), Some(real)) => (CHANNEL_REAL_USER_MASK, real.rect, real.background),
            _ => (CHANNEL_USER_MASK, mask.rect, mask.default_color),
        };
        let channel = record.channel(id)?;
        let params = mask.parameters.as_ref();
        if params.and_then(|p| p.user_feather).is_some_and(|f| f > 0.0) && record.is_visible() {
            cx.note("mask feathering ignored", Some(record));
        }
        let density = params.and_then(|p| p.user_density).map_or(1.0, |d| f32::from(d) / 255.0);
        Some(PixelMask { channel, rect, default: f32::from(default) / 255.0, density, rows: None, bytes: Vec::new(), plane: Vec::new() })
    }

    /// Multiplies `out` by the mask over row `y`.
    fn row(&mut self, y: usize, out: &mut [f32], cx: &Cx) -> Result<()> {
        let d = self.density;
        let soften = |m: f32| 1.0 - d * (1.0 - m);
        let ly = y as i64 - i64::from(self.rect.top);
        let inside = ly >= 0 && ly < self.rect.height();
        let span = if inside { span(&self.rect, cx.width) } else { None };
        let outside = soften(self.default);
        let Some((x0, x1, skip)) = span else {
            out.iter_mut().for_each(|o| *o *= outside);
            return Ok(());
        };
        let (w, h) = self.rect.size()?;
        if self.rows.is_none() {
            self.rows = Some(Rows::new(self.channel, w, h, cx.depth, cx.version)?);
        }
        let row_bytes = PlaneLayout { planes: 1, width: w, height: 1, depth: cx.depth, version: cx.version }.row_bytes();
        self.bytes.resize(row_bytes, 0);
        self.plane.resize(w, 0.0);
        if let Some(rows) = self.rows.as_mut() {
            rows.read(ly as usize, &mut self.bytes)?;
        }
        samples(&self.bytes, cx.depth, &mut self.plane);
        for (x, o) in out.iter_mut().enumerate() {
            *o *= if (x0..x1).contains(&x) { soften(self.plane[x - x0 + skip].clamp(0.0, 1.0)) } else { outside };
        }
        if ly as usize + 1 >= h {
            self.rows = None;
        }
        Ok(())
    }
}

// ---- vector masks ----

/// A vector mask flattened to polygons in pixels, filled with Photoshop's path operations.
struct VectorMask {
    /// Each subpath's polygon and its operation on what the subpaths before it made.
    shapes: Vec<(Vec<[f64; 2]>, i16)>,
    /// Starts filled (an inverted path).
    filled: bool,
    invert: bool,
    /// The box the shapes touch, in pixels.
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

/// Sub-scanlines per row.
const SUBROWS: usize = 4;

impl VectorMask {
    fn new(record: &LayerRecord, cx: &mut Cx) -> Option<Self> {
        let block = record.block(b"vmsk").or_else(|| record.block(b"vsms"))?;
        let v = VectorMaskBlock::from_bytes(&block.data).ok()?;
        if v.flags & VectorMaskBlock::FLAG_DISABLED != 0 {
            return None;
        }
        // Knots are fractions of the document's width and height.
        let (w, h) = (cx.width as f64, cx.height as f64);
        let shapes: Vec<(Vec<[f64; 2]>, i16)> = v
            .path
            .subpaths()
            .iter()
            .filter(|s| s.knots.len() >= 2)
            .map(|s| (polygon(s).into_iter().map(|p| [p[0] * w, p[1] * h]).collect(), s.operation))
            .collect();
        let ys = || shapes.iter().flat_map(|(p, _)| p.iter().map(|q| q[1]));
        let (top, bottom) = (ys().fold(f64::INFINITY, f64::min), ys().fold(f64::NEG_INFINITY, f64::max));
        let xs = || shapes.iter().flat_map(|(p, _)| p.iter().map(|q| q[0]));
        let (left, right) = (xs().fold(f64::INFINITY, f64::min), xs().fold(f64::NEG_INFINITY, f64::max));
        Some(VectorMask { shapes, filled: v.path.initial_fill(), invert: v.flags & VectorMaskBlock::FLAG_INVERT != 0, top, bottom, left, right })
    }

    /// Multiplies `out` by the mask's coverage of row `y`.
    fn row(&self, y: usize, out: &mut [f32]) {
        let mut cover = vec![0.0f32; out.len()];
        let width = out.len() as f64;
        for s in 0..SUBROWS {
            let sy = y as f64 + (s as f64 + 0.5) / SUBROWS as f64;
            let mut set: Vec<(f64, f64)> = if self.filled { vec![(f64::NEG_INFINITY, f64::INFINITY)] } else { Vec::new() };
            if sy >= self.top && sy <= self.bottom {
                for (poly, op) in &self.shapes {
                    let spans = scanline(poly, sy);
                    set = match op {
                        2 => boolean(&set, &spans, |a, b| a && !b),
                        3 => boolean(&set, &spans, |a, b| a && b),
                        0 => boolean(&set, &spans, |a, b| a != b),
                        _ => boolean(&set, &spans, |a, b| a || b),
                    };
                }
            }
            for &(a, b) in &set {
                let (a, b) = (a.max(0.0), b.min(width));
                if b <= a {
                    continue;
                }
                let (ia, ib) = (a.floor() as usize, (b.ceil() as usize).min(out.len()));
                for (x, c) in cover.iter_mut().enumerate().take(ib).skip(ia) {
                    let overlap = (b.min(x as f64 + 1.0) - a.max(x as f64)).max(0.0);
                    *c += overlap as f32 / SUBROWS as f32;
                }
            }
        }
        for (o, c) in out.iter_mut().zip(cover) {
            let c = c.clamp(0.0, 1.0);
            *o *= if self.invert { 1.0 - c } else { c };
        }
    }
}

/// A subpath as a closed polygon (fractions of the document), its curves cut into short lines.
fn polygon(s: &crate::path::PsdSubpath) -> Vec<[f64; 2]> {
    let k = &s.knots;
    let mut out = Vec::new();
    for i in 0..k.len() {
        let (a, b) = (&k[i], &k[(i + 1) % k.len()]);
        if i + 1 == k.len() && !s.closed {
            break;
        }
        let p0 = [a.anchor.0, a.anchor.1];
        let (c1, c2, p3) = ([a.post.0, a.post.1], [b.pre.0, b.pre.1], [b.anchor.0, b.anchor.1]);
        out.push(p0);
        let straight = c1 == p0 && c2 == p3;
        if !straight {
            const STEPS: usize = 24;
            for t in 1..STEPS {
                let t = t as f64 / STEPS as f64;
                let u = 1.0 - t;
                let f = |i: usize| u * u * u * p0[i] + 3.0 * u * u * t * c1[i] + 3.0 * u * t * t * c2[i] + t * t * t * p3[i];
                out.push([f(0), f(1)]);
            }
        }
    }
    if !s.closed
        && let Some(last) = k.last()
    {
        out.push([last.anchor.0, last.anchor.1]);
    }
    out
}

/// Where a polygon covers the line at `y`, with the nonzero rule, as sorted spans.
fn scanline(poly: &[[f64; 2]], y: f64) -> Vec<(f64, f64)> {
    let mut hits: Vec<(f64, i32)> = Vec::new();
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        if (a[1] <= y) != (b[1] <= y) {
            let t = (y - a[1]) / (b[1] - a[1]);
            hits.push((a[0] + t * (b[0] - a[0]), if b[1] > a[1] { 1 } else { -1 }));
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spans = Vec::new();
    let mut winding = 0;
    let mut start = 0.0;
    for (x, d) in hits {
        let was = winding != 0;
        winding += d;
        if !was && winding != 0 {
            start = x;
        } else if was && winding == 0 {
            spans.push((start, x));
        }
    }
    spans
}

/// Combines two sorted span lists with `op` on membership.
fn boolean(a: &[(f64, f64)], b: &[(f64, f64)], op: impl Fn(bool, bool) -> bool) -> Vec<(f64, f64)> {
    let mut edges: Vec<f64> = a.iter().chain(b).flat_map(|&(s, e)| [s, e]).collect();
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let inside = |list: &[(f64, f64)], x: f64| list.iter().any(|&(s, e)| s <= x && x < e);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for w in edges.windows(2) {
        let (s, e) = (w[0], w[1]);
        let mid = if s.is_infinite() || e.is_infinite() {
            if s.is_infinite() && e.is_infinite() {
                0.0
            } else if s.is_infinite() {
                e - 1.0
            } else {
                s + 1.0
            }
        } else {
            (s + e) / 2.0
        };
        if op(inside(a, mid), inside(b, mid)) {
            match out.last_mut() {
                Some(last) if last.1 == s => last.1 = e,
                _ => out.push((s, e)),
            }
        }
    }
    out
}

// ---- blending (Photoshop's formulas, after photocraft) ----

fn color_burn(cb: f32, cs: f32) -> f32 {
    if cb >= 1.0 - 1e-4 {
        1.0
    } else if cs <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - cb) / cs).min(1.0)
    }
}

fn color_dodge(cb: f32, cs: f32) -> f32 {
    if cb <= 1e-4 {
        0.0
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (1.0 - cs)).min(1.0)
    }
}

fn hard_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb * 2.0 * cs
    } else {
        let s = 2.0 * cs - 1.0;
        cb + s - cb * s
    }
}

/// Photoshop's Vivid Light: the source extremes win.
fn vivid_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        if cs <= 0.0 { 0.0 } else { 1.0 - ((1.0 - cb) / (2.0 * cs)).min(1.0) }
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (2.0 * (1.0 - cs))).min(1.0)
    }
}

/// Hard Mix: the generic Vivid Light (backdrop extremes win) thresholded at a half.
fn hard_mix(cb: f32, cs: f32) -> f32 {
    let v = if cs <= 0.5 {
        if cb >= 1.0 - 1e-4 {
            1.0
        } else if cs <= 0.0 {
            0.0
        } else {
            1.0 - ((1.0 - cb) / (2.0 * cs)).min(1.0)
        }
    } else if cb <= 1e-4 {
        0.0
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (2.0 * (1.0 - cs))).min(1.0)
    };
    if v >= 0.5 - 1e-6 { 1.0 } else { 0.0 }
}

fn channel(mode: BlendMode, cb: f32, cs: f32) -> f32 {
    match mode {
        BlendMode::Darken => cb.min(cs),
        BlendMode::Multiply => cb * cs,
        BlendMode::ColorBurn => color_burn(cb, cs),
        BlendMode::LinearBurn => (cb + cs - 1.0).max(0.0),
        BlendMode::Lighten => cb.max(cs),
        BlendMode::Screen => cb + cs - cb * cs,
        BlendMode::ColorDodge => color_dodge(cb, cs),
        BlendMode::LinearDodge => (cb + cs).min(1.0),
        BlendMode::Overlay => hard_light(cs, cb),
        // Photoshop's Soft Light (not the W3C one in the upper half).
        BlendMode::SoftLight => {
            if cs <= 0.5 {
                2.0 * cb * cs + cb * cb * (1.0 - 2.0 * cs)
            } else {
                2.0 * cb * (1.0 - cs) + cb.max(0.0).sqrt() * (2.0 * cs - 1.0)
            }
        }
        BlendMode::HardLight => hard_light(cb, cs),
        BlendMode::VividLight => vivid_light(cb, cs),
        BlendMode::LinearLight => (cb + 2.0 * cs - 1.0).clamp(0.0, 1.0),
        BlendMode::PinLight => {
            if cs <= 0.5 {
                cb.min(2.0 * cs)
            } else {
                cb.max(2.0 * cs - 1.0)
            }
        }
        BlendMode::HardMix => hard_mix(cb, cs),
        BlendMode::Difference => (cb - cs).abs(),
        BlendMode::Exclusion => cb + cs - 2.0 * cb * cs,
        BlendMode::Subtract => (cb - cs).max(0.0),
        BlendMode::Divide => {
            if cs <= 0.0 {
                if cb <= 0.0 { 0.0 } else { 1.0 }
            } else {
                (cb / cs).min(1.0)
            }
        }
        _ => cs,
    }
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// Moves `c` toward its grey until it is within 0..1, keeping its luminosity.
fn clip_color(c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut out = c;
    if n < 0.0 {
        let d = l - n;
        out = out.map(|v| if l > 0.0 && d > 0.0 { l + (v - l) * l / d } else { l });
    }
    if x > 1.0 {
        let d = x - l;
        out = out.map(|v| if l < 1.0 && d > 0.0 { l + (v - l) * (1.0 - l) / d } else { l });
    }
    out
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
    let (lo, mid, hi) = (idx[0], idx[1], idx[2]);
    let mut out = [0.0f32; 3];
    if c[hi] > c[lo] {
        out[mid] = (c[mid] - c[lo]) * s / (c[hi] - c[lo]);
        out[hi] = s;
    }
    out
}

fn blend_rgb(mode: BlendMode, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
    match mode {
        BlendMode::Normal | BlendMode::PassThrough | BlendMode::Dissolve | BlendMode::Unknown(_) => cs,
        BlendMode::Hue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        BlendMode::Saturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        BlendMode::Color => set_lum(cs, lum(cb)),
        BlendMode::Luminosity => set_lum(cb, lum(cs)),
        BlendMode::DarkerColor => {
            if lum(cs) < lum(cb) {
                cs
            } else {
                cb
            }
        }
        BlendMode::LighterColor => {
            if lum(cs) > lum(cb) {
                cs
            } else {
                cb
            }
        }
        m => std::array::from_fn(|i| channel(m, cb[i], cs[i])),
    }
}

/// Source over backdrop (both straight alpha), W3C's general formula with `B` the blend.
fn composite(mode: BlendMode, backdrop: Px, source: Px, opacity: f32) -> Px {
    let ab = backdrop[3];
    let a = source[3] * opacity;
    if a <= 0.0 {
        return backdrop;
    }
    let ao = a + ab * (1.0 - a);
    if ao <= 0.0 {
        return [0.0; 4];
    }
    let (cb, cs) = ([backdrop[0], backdrop[1], backdrop[2]], [source[0], source[1], source[2]]);
    let b = if ab > 0.0 { blend_rgb(mode, cb, cs) } else { cs };
    let c = |i: usize| ((1.0 - a) * ab * cb[i] + (1.0 - ab) * a * cs[i] + a * ab * b[i]) / ao;
    [c(0), c(1), c(2), ao]
}

/// The modes whose Fill below 100% is not plain coverage: Photoshop blends at full strength a
/// source pulled toward the mode's neutral colour.
fn fill_is_special(mode: BlendMode) -> bool {
    matches!(
        mode,
        BlendMode::ColorBurn
            | BlendMode::LinearBurn
            | BlendMode::ColorDodge
            | BlendMode::LinearDodge
            | BlendMode::VividLight
            | BlendMode::LinearLight
            | BlendMode::HardMix
            | BlendMode::Difference
    )
}

/// [`composite`] for a layer with separate opacity and fill.
fn composite_fill(mode: BlendMode, backdrop: Px, source: Px, opacity: f32, fill: f32) -> Px {
    let f = fill.clamp(0.0, 1.0);
    if f >= 1.0 || !fill_is_special(mode) {
        return composite(mode, backdrop, source, opacity * f);
    }
    let ab = backdrop[3];
    let over = source[3] * opacity;
    let alone = over * f;
    if over <= 0.0 {
        return backdrop;
    }
    let ao = ab + (1.0 - ab) * alone;
    if ao <= 0.0 {
        return [0.0; 4];
    }
    let (cb, cs) = ([backdrop[0], backdrop[1], backdrop[2]], [source[0], source[1], source[2]]);
    let toward = |neutral: f32| -> [f32; 3] { std::array::from_fn(|i| neutral + (cs[i] - neutral) * f) };
    let b = match mode {
        BlendMode::HardMix => std::array::from_fn(|i| ((cb[i] - f * (1.0 - cs[i])) / (1.0 - f)).clamp(0.0, 1.0)),
        BlendMode::ColorBurn | BlendMode::LinearBurn => blend_rgb(mode, cb, toward(1.0)),
        BlendMode::VividLight | BlendMode::LinearLight => blend_rgb(mode, cb, toward(0.5)),
        _ => blend_rgb(mode, cb, toward(0.0)),
    };
    let (wb, wbs, ws) = (ab * (1.0 - over) / ao, ab * over / ao, (1.0 - ab) * alone / ao);
    let c = |i: usize| wb * cb[i] + wbs * b[i] + ws * cs[i];
    [c(0), c(1), c(2), ao]
}

// ---- resampling ----

/// Area-averages rows arriving top to bottom into an image of another size, premultiplied, so
/// transparent pixels lend no colour. Keeps only the output rows still being filled.
struct Resampler {
    w_in: usize,
    h_in: usize,
    w_out: usize,
    h_out: usize,
    /// Per input column, the output columns it covers and by how much (in output pixels).
    columns: Vec<Vec<(usize, f32)>>,
    /// Output rows being filled, from `first`.
    pending: std::collections::VecDeque<Vec<[f32; 4]>>,
    first: usize,
    out: Vec<u8>,
}

/// The output cells `[j, j + 1)` that input cell `i` covers when `n_in` cells map onto `n_out`.
fn cover(i: usize, n_in: usize, n_out: usize) -> Vec<(usize, f32)> {
    let (a, b) = (edge(i, n_in, n_out), edge(i + 1, n_in, n_out));
    let mut out = Vec::new();
    let mut j = a.floor() as usize;
    while (j as f64) < b && j < n_out {
        let w = b.min(j as f64 + 1.0) - a.max(j as f64);
        if w > 0.0 {
            out.push((j, w as f32));
        }
        j += 1;
    }
    out
}

/// Where input edge `i` falls among `n_out` cells, one formula for both `cover` and the rows
/// `Resampler::push` finishes: `i × s` with `s` rounded first put a row's end a hair past the
/// point that had already flushed the output row (3012 rows onto 256).
fn edge(i: usize, n_in: usize, n_out: usize) -> f64 {
    i as f64 * n_out as f64 / n_in as f64
}

impl Resampler {
    fn new(w_in: usize, h_in: usize, w_out: usize, h_out: usize) -> Self {
        let columns = if w_in == w_out { Vec::new() } else { (0..w_in).map(|i| cover(i, w_in, w_out)).collect() };
        Resampler { w_in, h_in, w_out, h_out, columns, pending: Default::default(), first: 0, out: Vec::with_capacity(w_out * h_out * 4) }
    }

    fn push(&mut self, y: usize, row: &[Px]) {
        if self.w_in == self.w_out && self.h_in == self.h_out {
            self.out.extend(row.iter().flat_map(|p| to_u8(*p)));
            return;
        }
        // The row resampled across, premultiplied.
        let mut across = vec![[0.0f32; 4]; self.w_out];
        for (x, p) in row.iter().enumerate() {
            let pre = [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]];
            if self.columns.is_empty() {
                across[x] = pre;
                continue;
            }
            for &(j, w) in &self.columns[x] {
                for k in 0..4 {
                    across[j][k] += pre[k] * w;
                }
            }
        }
        for (j, w) in cover(y, self.h_in, self.h_out) {
            if j < self.first {
                continue;
            }
            while self.first + self.pending.len() <= j {
                self.pending.push_back(vec![[0.0; 4]; self.w_out]);
            }
            if let Some(acc) = self.pending.get_mut(j - self.first) {
                for (a, p) in acc.iter_mut().zip(&across) {
                    for k in 0..4 {
                        a[k] += p[k] * w;
                    }
                }
            }
        }
        // Rows the next input row can no longer reach are finished.
        let reach = edge(y + 1, self.h_in, self.h_out).floor() as usize;
        while self.first < reach.min(self.h_out) {
            let Some(done) = self.pending.pop_front() else { break };
            self.flush(&done);
            self.first += 1;
        }
    }

    fn flush(&mut self, acc: &[[f32; 4]]) {
        // Weights are in output pixels, so a fully covered output pixel's total weight is 1.
        self.out.extend(acc.iter().flat_map(|p| {
            let a = p[3];
            if a <= 1e-7 { [0, 0, 0, 0] } else { to_u8([p[0] / a, p[1] / a, p[2] / a, a]) }
        }));
    }

    fn finish(mut self) -> Vec<u8> {
        if self.w_in == self.w_out && self.h_in == self.h_out {
            return self.out;
        }
        while self.first < self.h_out {
            let row = self.pending.pop_front().unwrap_or_else(|| vec![[0.0; 4]; self.w_out]);
            self.flush(&row);
            self.first += 1;
        }
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::builder::{GroupSpec, LayerSpec, MaskSpec, PixelData, PsdBuilder};

    fn grey(name: &str, v: u8, width: u32) -> LayerSpec {
        LayerSpec::new(name, 0, 0, width, 1, PixelData::Rgba8([v, v, v, 255].repeat(width as usize)))
    }

    fn close(got: &[u8], want: &[u8]) {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 1), "{got:?} vs {want:?}");
    }

    /// A Multiply layer with a pixel mask and a layer clipped to it: the clipped red takes the
    /// masked shape, then multiplies with the grey below.
    #[test]
    fn draws_blend_modes_masks_and_clipping() {
        let mut b = PsdBuilder::new(2, 1);
        b.push_layer(grey("Background", 128, 2));
        let mut m = grey("Multiply", 255, 2);
        m.blend_mode = BlendMode::Multiply;
        m.mask = Some(MaskSpec { rect: Rect::from_xywh(0, 0, 2, 1), data: vec![255, 0], default_color: 0, disabled: false });
        b.push_layer(m);
        let mut red = LayerSpec::new("Red", 0, 0, 2, 1, PixelData::Rgba8([255, 0, 0, 255].repeat(2)));
        red.clipping = true;
        b.push_layer(red);
        let drawn = b.build().unwrap().composite_layers().unwrap();
        close(&drawn.image.data, &[128, 0, 0, 255, 128, 128, 128, 255]);
        assert!(drawn.approximations.is_empty());
    }

    /// A pass-through group's Multiply reaches the layer below the group; an isolated group's
    /// does not (it multiplies with nothing, so its layer shows as it is).
    #[test]
    fn pass_through_groups_reach_below_and_isolated_ones_do_not() {
        for (mode, want) in [(BlendMode::PassThrough, [128, 0, 0, 255]), (BlendMode::Normal, [255, 0, 0, 255])] {
            let mut b = PsdBuilder::new(1, 1);
            b.push_layer(grey("Background", 128, 1));
            let mut g = GroupSpec::new("Group");
            g.blend_mode = mode;
            b.begin_group(g);
            let mut red = LayerSpec::new("Red", 0, 0, 1, 1, PixelData::Rgba8(vec![255, 0, 0, 255]));
            red.blend_mode = BlendMode::Multiply;
            b.push_layer(red);
            b.end_group().unwrap();
            close(&b.build().unwrap().composite_layers().unwrap().image.data, &want);
        }
    }

    /// Redrawing a region changes the saved composite there and nowhere else, and `flatten`
    /// takes the saved composite unless asked for the layers.
    #[test]
    fn redraw_composite_keeps_what_is_outside_the_region() {
        let mut b = PsdBuilder::new(2, 1);
        b.push_layer(grey("Layer", 200, 2));
        b.composite(PixelData::Rgba8([0, 0, 0, 255].repeat(2)));
        let mut file = b.build().unwrap();
        assert_eq!(file.flatten(2, 1, Source::Auto).unwrap().image.data, [0, 0, 0, 255].repeat(2));
        assert_eq!(file.flatten(2, 1, Source::Layers).unwrap().image.data, [200, 200, 200, 255].repeat(2));
        file.redraw_composite(Some(Rect::from_xywh(1, 0, 1, 1))).unwrap();
        let file = PsdFile::from_bytes(&file.to_bytes().unwrap()).unwrap();
        assert_eq!(file.composite_rgba8().unwrap().data, [0, 0, 0, 255, 200, 200, 200, 255]);
    }

    /// An `lfx2` block holding one hard black drop shadow 2 px straight down, Normal, 100%.
    fn drop_shadow_block() -> crate::tagged::TaggedBlock {
        use crate::descriptor::{Id, Value};
        let unit = |u: &[u8; 4], v: f64| Value::UnitFloat { unit: *u, value: v };
        let shadow = Descriptor::new("DrSh")
            .with("enab", Value::Boolean(true))
            .with("present", Value::Boolean(true))
            .with("Md  ", Value::Enumerated { type_id: Id::new("BlnM"), value: Id::new("Nrml") })
            .with(
                "Clr ",
                Value::Descriptor(Descriptor::new("RGBC").with("Rd  ", Value::Double(0.0)).with("Grn ", Value::Double(0.0)).with("Bl  ", Value::Double(0.0))),
            )
            .with("Opct", unit(b"#Prc", 100.0))
            .with("uglg", Value::Boolean(false))
            .with("lagl", unit(b"#Ang", 90.0))
            .with("Dstn", unit(b"#Pxl", 2.0))
            .with("Ckmt", unit(b"#Pxl", 0.0))
            .with("blur", unit(b"#Pxl", 0.0));
        let d = Descriptor::new("null").with("masterFXSwitch", Value::Boolean(true)).with("DrSh", Value::Descriptor(shadow));
        let mut data = 0u32.to_be_bytes().to_vec();
        data.extend(VersionedDescriptor::new(d).to_bytes());
        crate::tagged::TaggedBlock::new(*b"lfx2", data)
    }

    /// An `lfx2` block holding one red inside stroke of 1 px.
    fn inside_stroke_block() -> crate::tagged::TaggedBlock {
        use crate::descriptor::{Id, Value};
        let stroke = Descriptor::new("FrFX")
            .with("enab", Value::Boolean(true))
            .with("Styl", Value::Enumerated { type_id: Id::new("FStl"), value: Id::new("InsF") })
            .with("PntT", Value::Enumerated { type_id: Id::new("FrFl"), value: Id::new("SClr") })
            .with("Md  ", Value::Enumerated { type_id: Id::new("BlnM"), value: Id::new("Nrml") })
            .with("Opct", Value::UnitFloat { unit: *b"#Prc", value: 100.0 })
            .with("Sz  ", Value::UnitFloat { unit: *b"#Pxl", value: 1.0 })
            .with(
                "Clr ",
                Value::Descriptor(Descriptor::new("RGBC").with("Rd  ", Value::Double(255.0)).with("Grn ", Value::Double(0.0)).with("Bl  ", Value::Double(0.0))),
            );
        let d = Descriptor::new("null").with("masterFXSwitch", Value::Boolean(true)).with("FrFX", Value::Descriptor(stroke));
        let mut data = 0u32.to_be_bytes().to_vec();
        data.extend(VersionedDescriptor::new(d).to_bytes());
        crate::tagged::TaggedBlock::new(*b"lfx2", data)
    }

    /// An inside stroke on a layer the size of the canvas frames the canvas: beyond its edge is
    /// transparency, not more layer.
    #[test]
    fn an_inside_stroke_frames_a_canvas_sized_layer() {
        let mut b = PsdBuilder::new(6, 6);
        let mut layer = LayerSpec::new("Panel", 0, 0, 6, 6, PixelData::Rgba8([255, 255, 255, 255].repeat(36)));
        layer.extra_blocks.push(inside_stroke_block());
        b.push_layer(layer);
        let drawn = b.build().unwrap().composite_layers().unwrap();
        let px = |x: usize, y: usize| &drawn.image.data[(y * 6 + x) * 4..(y * 6 + x) * 4 + 4];
        assert_eq!((px(0, 0), px(5, 3), px(2, 5)), (&[255, 0, 0, 255][..], &[255, 0, 0, 255][..], &[255, 0, 0, 255][..]));
        assert_eq!(px(2, 2), [255, 255, 255, 255]);
    }

    /// Effects on a layer clipped to another are named, not drawn.
    #[test]
    fn effects_on_clipped_layers_are_named() {
        let mut b = PsdBuilder::new(4, 4);
        b.push_layer(grey("Base", 128, 4));
        let mut clipped = grey("Clipped", 200, 4);
        clipped.clipping = true;
        clipped.extra_blocks.push(drop_shadow_block());
        b.push_layer(clipped);
        let drawn = b.build().unwrap().composite_layers().unwrap();
        assert!(drawn.approximations.iter().any(|n| n == "layer effects on clipped layers not drawn: Clipped"), "{:?}", drawn.approximations);
    }

    /// A white square with a drop shadow over grey: the shadow shows below it, the square on top.
    #[test]
    fn a_layer_is_drawn_with_its_drop_shadow() {
        let mut b = PsdBuilder::new(8, 8);
        b.push_layer(LayerSpec::new("Background", 0, 0, 8, 8, PixelData::Rgba8([128, 128, 128, 255].repeat(64))));
        let mut square = LayerSpec::new("Square", 2, 1, 3, 3, PixelData::Rgba8([255, 255, 255, 255].repeat(9)));
        square.extra_blocks.push(drop_shadow_block());
        b.push_layer(square);
        let drawn = b.build().unwrap().composite_layers().unwrap();
        let px = |x: usize, y: usize| &drawn.image.data[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
        assert_eq!(px(3, 2), [255, 255, 255, 255]);
        assert_eq!(px(3, 5), [0, 0, 0, 255], "the shadow below the square");
        assert_eq!(px(6, 2), [128, 128, 128, 255]);
        assert!(drawn.approximations.is_empty(), "{:?}", drawn.approximations);
    }

    /// A redraw over a layer whose effects aren't drawn says the saved composite lost them there.
    #[test]
    fn a_redraw_over_undrawn_effects_says_so() {
        let mut b = PsdBuilder::new(4, 4);
        let mut layer = LayerSpec::new("Bevelled", 0, 0, 4, 4, PixelData::Rgba8([200, 200, 200, 255].repeat(16)));
        let bevel = Descriptor::new("ebbl").with("enab", Value::Boolean(true));
        let d = Descriptor::new("null").with("masterFXSwitch", Value::Boolean(true)).with("ebbl", Value::Descriptor(bevel));
        let mut data = 0u32.to_be_bytes().to_vec();
        data.extend(VersionedDescriptor::new(d).to_bytes());
        layer.extra_blocks.push(crate::tagged::TaggedBlock::new(*b"lfx2", data));
        b.push_layer(layer);
        b.composite(PixelData::Rgba8([0, 0, 0, 255].repeat(16)));
        let mut file = b.build().unwrap();
        let notes = file.redraw_composite(Some(Rect::from_xywh(0, 0, 2, 2))).unwrap();
        assert!(notes.iter().any(|n| n == "the saved composite lost layer effects where it was redrawn: Bevelled"), "{notes:?}");
        assert!(notes.iter().any(|n| n == "bevel and emboss effects not drawn: Bevelled"), "{notes:?}");
    }

    #[test]
    fn curves_and_levels_tables() {
        // A curve through (0, 0), (64, 128), (255, 255) lifts the quarter tone to a half.
        let t = spline(&[(0.0, 0.0), (64.0 / 255.0, 128.0 / 255.0), (1.0, 1.0)]);
        assert!((t[64] - 128.0 / 255.0).abs() < 1e-4);
        assert!(spline(&[]).iter().enumerate().all(|(k, v)| (v - level(k)).abs() < 1e-6));
        // Levels 0..255 → 0..255 at gamma 1 is the identity; input white at 128 doubles.
        assert!((levels(&[0.0, 255.0, 0.0, 255.0, 100.0], 0.4) - 0.4).abs() < 0.003);
        assert!((levels(&[0.0, 128.0, 0.0, 255.0, 100.0], 0.25) - 0.5).abs() < 0.005);
    }

    #[test]
    fn spans_combine_by_operation() {
        let a = [(0.0, 4.0)];
        let b = [(2.0, 6.0)];
        assert_eq!(boolean(&a, &b, |a, b| a || b), vec![(0.0, 6.0)]);
        assert_eq!(boolean(&a, &b, |a, b| a && !b), vec![(0.0, 2.0)]);
        assert_eq!(boolean(&a, &b, |a, b| a && b), vec![(2.0, 4.0)]);
        assert_eq!(boolean(&a, &b, |a, b| a != b), vec![(0.0, 2.0), (4.0, 6.0)]);
        let all = [(f64::NEG_INFINITY, f64::INFINITY)];
        assert_eq!(boolean(&all, &b, |a, b| a && !b), vec![(f64::NEG_INFINITY, 2.0), (6.0, f64::INFINITY)]);
    }

    #[test]
    fn halving_averages_premultiplied() {
        let mut r = Resampler::new(2, 2, 1, 1);
        r.push(0, &[[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0]]);
        r.push(1, &[[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0]]);
        // Two opaque red pixels and two transparent ones: half-covered red, no green or blue.
        assert_eq!(r.finish(), vec![255, 0, 0, 128]);
    }

    /// Every input row's weights land on output rows still open, for sizes where rounding the
    /// scale first put a row's end past a flushed row (3012 onto 256 panicked in debug builds).
    #[test]
    fn rows_never_reach_back_past_a_flushed_row() {
        for (n_in, n_out) in [(3012, 256), (3012, 1024), (3004, 1200), (28, 1200), (38, 1000), (7, 3)] {
            let mut r = Resampler::new(1, n_in, 1, n_out);
            for y in 0..n_in {
                r.push(y, &[[0.5, 0.5, 0.5, 1.0]]);
            }
            let out = r.finish();
            assert_eq!(out.len(), n_out * 4);
            assert!(out.as_chunks::<4>().0.iter().all(|p| *p == [128, 128, 128, 255]), "{n_in} onto {n_out}");
        }
    }

    #[test]
    fn thirds_cover_every_output_row() {
        let mut r = Resampler::new(3, 3, 2, 2);
        for y in 0..3 {
            r.push(y, &[[0.5, 0.5, 0.5, 1.0]; 3]);
        }
        assert_eq!(r.finish(), [128, 128, 128, 255].repeat(4));
    }

    #[test]
    fn fill_of_special_modes_matches_photoshop() {
        // photocraft's measurement (Photoshop 27.11): #c89664 under #64b4dc at Fill 50%.
        let px = |c: [u8; 3]| [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0];
        let got = composite_fill(BlendMode::LinearDodge, px([200, 150, 100]), px([100, 180, 220]), 1.0, 128.0 / 255.0);
        for (g, want) in got.iter().zip([250.0, 240.0, 210.0]) {
            assert!((g * 255.0 - want).abs() <= 1.5, "{got:?}");
        }
    }
}
