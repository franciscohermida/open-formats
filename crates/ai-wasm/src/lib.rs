//! WebAssembly bindings for `open-formats-ai`: the document's structure as JSON, its PDF part as
//! SVG (through `hayro-svg`), and a drawing made from Illustrator's own data as SVG. `packages/ai`
//! gives them types.

use std::fmt::Write as _;

use hayro_svg::hayro_interpret::InterpreterSettings;
use hayro_svg::hayro_syntax::Pdf;
use hayro_svg::{RenderCache, SvgRenderSettings};
use open_formats_ai::AiFile;
use open_formats_ai::program::{self, Document, Item, Layer, Segment};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

mod geometry;

/// The most children listed per layer or group in the summary; the rest are counted.
const LISTED: usize = 200;
/// The most paths drawn from the editing data.
const DRAWN: usize = 200_000;

#[wasm_bindgen]
pub struct AiDocument {
    /// The file, shared with the PDF reader rather than copied for each page drawn.
    bytes: std::sync::Arc<Vec<u8>>,
    file: AiFile,
    doc: Document,
}

#[wasm_bindgen]
impl AiDocument {
    /// Opens a file. `max_bytes` is the most its editing data may decompress to (256 MB when
    /// zero): a guard against files built to inflate without end, which large plates pass.
    /// `cmyk_profile` (ICC) is how CMYK looks when the file embeds no profile of its own.
    pub fn open(bytes: Vec<u8>, max_bytes: f64, cmyk_profile: Option<Vec<u8>>) -> Result<AiDocument, JsError> {
        let bytes = std::sync::Arc::new(bytes);
        let options = if max_bytes > 0.0 { open_formats_ai::Options { max_data: max_bytes as u64 } } else { open_formats_ai::Options::default() };
        let file = AiFile::from_data(bytes.clone(), options).map_err(|e| JsError::new(&e.to_string()))?;
        if let Some(profile) = cmyk_profile.as_deref()
            && open_formats_ai::color::Cmyk::from_icc(profile).is_none()
        {
            return Err(JsError::new("cmykProfile is not an ICC profile of a CMYK space"));
        }
        let doc = program::read_with(&file.private, &file.cmyk_with(cmyk_profile.as_deref()));
        Ok(AiDocument { bytes, file, doc })
    }

    /// The CMYK profile the file embeds (ICC), if any.
    pub fn cmyk_profile(&self) -> Option<Vec<u8>> {
        self.file.cmyk_profile.clone()
    }

    /// The file and its layer tree, top first, as JSON.
    pub fn summary(&self) -> String {
        json!({
            "creatorVersion": self.file.creator_version,
            "pages": self.file.pages,
            "pdfContent": self.file.pdf_content,
            "privateSize": self.file.private.len(),
            "artboards": self.doc.artboards.iter().map(|a| json!({ "name": a.name, "rect": a.rect })).collect::<Vec<_>>(),
            "frame": self.doc.cropmarks,
            "artBox": self.doc.visible_bounds(),
            "layers": self.doc.layers.iter().rev().map(layer_json).collect::<Vec<_>>(),
        })
        .to_string()
    }

    /// Every layer's artwork with its full geometry, and the pattern swatches, as JSON (see
    /// `geometry.rs`): in artboard `artboard`'s coordinates (from its top left, y down), or the
    /// document's own (y up) when it is negative.
    pub fn geometry(&self, artboard: i32) -> Result<String, JsError> {
        let (space, chosen) = match usize::try_from(artboard) {
            Ok(k) => {
                let board = self.doc.artboards.get(k).ok_or_else(|| JsError::new(&format!("no artboard {k}")))?;
                (geometry::Space::artboard(board.rect), Some(k))
            }
            Err(_) => (geometry::Space::document(), None),
        };
        Ok(geometry::document_json(&self.doc, space, chosen).to_string())
    }

    /// The first raster in pattern `index`'s tile as a PNG (a texture swatch's picture), or empty
    /// when it has none.
    pub fn pattern_texture(&self, index: usize) -> Result<Vec<u8>, JsError> {
        let pattern = self.doc.patterns.get(index).ok_or_else(|| JsError::new(&format!("no pattern {index}")))?;
        fn first(items: &[Item]) -> Option<&program::Image> {
            items.iter().find_map(|item| match item {
                Item::Image(i) => Some(i),
                Item::Group(g) => first(&g.items),
                Item::Layer(l) => first(&l.items),
                _ => None,
            })
        }
        Ok(first(&pattern.items).and_then(|image| image_png(image, &self.file.private)).unwrap_or_default())
    }

    /// Page `index` of the PDF part as SVG, drawn by hayro. Empty when the file has no PDF part.
    pub fn page_svg(&self, index: usize) -> Result<String, JsError> {
        let pdf = Pdf::new(std::sync::Arc::clone(&self.bytes)).map_err(|_| JsError::new("the PDF part does not parse"))?;
        let pages = pdf.pages();
        let page = pages.get(index).ok_or_else(|| JsError::new(&format!("no page {index}")))?;
        Ok(hayro_svg::convert(page, &RenderCache::new(), &InterpreterSettings::default(), &SvgRenderSettings::default()))
    }

    /// The visible artwork as SVG, drawn from Illustrator's own data by our reader: filled and
    /// stroked paths, embedded images, clip groups and opacity, framed by the active artboard.
    /// Text is not drawn yet. Big files stop at 200,000 paths and images.
    pub fn private_svg(&self) -> String {
        // Framed by `%AI3_Cropmarks` (left, bottom, right, top in the art's coordinates): the
        // artboard active when the file was saved.
        let [l, b, r, t] = self.doc.cropmarks.unwrap_or([0.0, -792.0, 612.0, 0.0]);
        let (left, top, width, height) = (l, t, (r - l).abs().max(1.0), (t - b).abs().max(1.0));
        let mut draw =
            Draw { data: &self.file.private, patterns: &self.doc.patterns, gradients: &self.doc.gradients, svg: String::new(), drawn: 0, defined: Vec::new() };
        // Document coordinates are y up; the SVG is y down, so y becomes -y.
        let _ = write!(draw.svg, r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{left} {} {width} {height}" width="{width}" height="{height}">"#, -top);
        for layer in &self.doc.layers {
            draw.layer(layer);
        }
        draw.svg.push_str("</svg>");
        draw.svg
    }
}

/// Drawing the editing data as SVG.
struct Draw<'a> {
    data: &'a [u8],
    patterns: &'a [program::Pattern],
    gradients: &'a [program::Gradient],
    svg: String,
    drawn: usize,
    /// Pattern swatches already written as SVG patterns, by index.
    defined: Vec<usize>,
}

impl Draw<'_> {
    fn layer(&mut self, layer: &Layer) {
        if layer.visible {
            self.items(&layer.items);
        }
    }

    /// Writes a clip path for `path` and returns its id (numbered by the document's length so far).
    fn clip_id(&mut self, path: &program::Path) -> String {
        let id = format!("c{}", self.svg.len());
        let _ = write!(self.svg, r#"<clipPath id="{id}"><path d="{}"/></clipPath>"#, path_data(path));
        id
    }

    /// A pattern paint as an SVG pattern: the swatch's tile once (its artwork in the pattern's
    /// own coordinates, y negated as everywhere here), then one pattern per use that inherits it
    /// and carries the paint's matrix. Returns the use's id.
    fn pattern(&mut self, paint: &program::PatternPaint) -> Option<String> {
        let index = self.patterns.iter().position(|p| p.name == paint.name)?;
        let base = format!("p{index}");
        if !self.defined.contains(&index) {
            self.defined.push(index);
            let swatch = &self.patterns[index];
            let [l, b, r, t] = swatch.bounds;
            let _ = write!(
                self.svg,
                r#"<pattern id="{base}" patternUnits="userSpaceOnUse" x="{l}" y="{}" width="{}" height="{}">"#,
                -t,
                (r - l).abs(),
                (t - b).abs()
            );
            self.items(&swatch.items);
            self.svg.push_str("</pattern>");
        }
        // The matrix takes pattern coordinates to the document's; with y negated on both sides
        // it becomes (a, −b, −c, d, tx, −ty).
        let [a, b, c, d, tx, ty] = paint.matrix;
        let id = format!("u{}", self.svg.len());
        let _ = write!(self.svg, r##"<pattern id="{id}" href="#{base}" patternTransform="matrix({a} {} {} {d} {tx} {})"/>"##, -b, -c, -ty);
        Some(id)
    }

    /// A gradient paint as an SVG gradient in user space, its matrix carried into the SVG's y-down
    /// space. Returns its id.
    fn gradient(&mut self, paint: &program::GradientPaint) -> Option<String> {
        let gradient = self.gradients.iter().find(|g| g.name == paint.name)?;
        let [a, b, c, d, tx, ty] = paint.matrix;
        let id = format!("g{}", self.svg.len());
        let transform = format!("matrix({a} {} {c} {} {tx} {})", -b, -d, -ty);
        if paint.radial {
            // The highlight in the unit space: the matrix's inverse applied to it.
            let focal = paint.focal.and_then(|[fx, fy]| {
                let det = a * d - b * c;
                (det.abs() > 1e-12).then(|| {
                    let (x, y) = (fx - tx, fy - ty);
                    ((d * x - c * y) / det, (a * y - b * x) / det)
                })
            });
            let f = focal.map_or(String::new(), |(x, y)| format!(r#" fx="{x}" fy="{y}""#));
            let _ = write!(self.svg, r#"<radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="1"{f} gradientTransform="{transform}">"#);
        } else {
            let _ =
                write!(self.svg, r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="1" y2="0" gradientTransform="{transform}">"#);
        }
        self.svg.push_str(&svg_stops(gradient));
        self.svg.push_str(if paint.radial { "</radialGradient>" } else { "</linearGradient>" });
        Some(id)
    }

    fn items(&mut self, items: &[Item]) {
        for item in items {
            if self.drawn >= DRAWN {
                return;
            }
            match item {
                Item::Path(p) if p.fill.is_some() || p.stroke.is_some() => {
                    self.drawn += 1;
                    let rgb = |c: [f32; 3]| format!("rgb({} {} {})", (c[0] * 255.0).round(), (c[1] * 255.0).round(), (c[2] * 255.0).round());
                    let fill = match (&p.fill_gradient, &p.fill_pattern, p.fill) {
                        (Some(paint), _, Some(c)) => self.gradient(paint).map_or(rgb(c), |id| format!("url(#{id})")),
                        (_, Some(paint), Some(_)) => self.pattern(paint).map_or("none".to_string(), |id| format!("url(#{id})")),
                        (_, _, fill) => fill.map_or("none".to_string(), rgb),
                    };
                    let mut stroke = String::new();
                    if let Some((c, w)) = p.stroke {
                        let paint = match (&p.stroke_gradient, &p.stroke_pattern) {
                            (Some(g), _) => self.gradient(g),
                            (_, Some(paint)) => self.pattern(paint),
                            _ => None,
                        };
                        let paint = paint.map_or(rgb(c), |id| format!("url(#{id})"));
                        let _ = write!(stroke, r#" stroke="{paint}" stroke-width="{w}""#);
                        if let Some(style) = &p.stroke_style {
                            let cap = ["butt", "round", "square"].get(style.cap as usize).copied().unwrap_or("butt");
                            let join = ["miter", "round", "bevel"].get(style.join as usize).copied().unwrap_or("miter");
                            let _ = write!(stroke, r#" stroke-linecap="{cap}" stroke-linejoin="{join}" stroke-miterlimit="{}""#, style.miter);
                            if !style.dash.is_empty() {
                                let dash: Vec<String> = style.dash.iter().map(f32::to_string).collect();
                                let _ = write!(stroke, r#" stroke-dasharray="{}" stroke-dashoffset="{}""#, dash.join(" "), style.dash_offset);
                            }
                        }
                    }
                    let opacity = if p.opacity < 1.0 { format!(r#" opacity="{}""#, p.opacity) } else { String::new() };
                    let rule = if p.even_odd { "evenodd" } else { "nonzero" };
                    let _ = write!(self.svg, r#"<path d="{}" fill="{fill}" fill-rule="{rule}"{stroke}{opacity}/>"#, path_data(p));
                }
                Item::Group(g) => match &g.clip {
                    Some(clip) => {
                        let id = self.clip_id(clip);
                        let _ = write!(self.svg, r#"<g clip-path="url(#{id})">"#);
                        self.items(&g.items);
                        self.svg.push_str("</g>");
                    }
                    None => self.items(&g.items),
                },
                Item::Layer(l) => self.layer(l),
                Item::Image(image) => {
                    self.drawn += 1;
                    draw_image(image, self.data, &mut self.svg);
                }
                _ => {}
            }
        }
    }
}

/// A gradient's stops as SVG `<stop>`s. SVG mixes two stops evenly; Illustrator's midpoint moves
/// the half-and-half point, so a stop pair whose midpoint is not 0.5 gets samples between them
/// along the curve t^(ln 0.5 / ln midpoint), which puts the even mix at the midpoint.
fn svg_stops(gradient: &program::Gradient) -> String {
    let mut out = String::new();
    let stop = |out: &mut String, offset: f32, rgb: [f32; 3], opacity: f32| {
        let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round());
        let _ = write!(out, r#"<stop offset="{offset}" stop-color="rgb({r} {g} {b})" stop-opacity="{opacity}"/>"#);
    };
    let stops = &gradient.stops;
    for (i, s) in stops.iter().enumerate() {
        stop(&mut out, s.offset, s.ink.rgb, s.opacity);
        let Some(next) = stops.get(i + 1) else { continue };
        if (s.midpoint - 0.5).abs() < 1e-3 || next.offset - s.offset < 1e-4 {
            continue;
        }
        let power = 0.5f32.ln() / s.midpoint.ln();
        for k in 1..16 {
            let t = k as f32 / 16.0;
            let w = t.powf(power);
            let mix = |a: f32, b: f32| a + (b - a) * w;
            let rgb = [0, 1, 2].map(|c| mix(s.ink.rgb[c], next.ink.rgb[c]));
            stop(&mut out, s.offset + (next.offset - s.offset) * t, rgb, mix(s.opacity, next.opacity));
        }
    }
    out
}

fn path_data(path: &program::Path) -> String {
    let mut d = String::new();
    for s in &path.segments {
        let _ = match *s {
            Segment::Move(a) => write!(d, "M{} {}", a[0], -a[1]),
            Segment::Line(a) => write!(d, "L{} {}", a[0], -a[1]),
            Segment::Curve(a, b, c) => write!(d, "C{} {} {} {} {} {}", a[0], -a[1], b[0], -b[1], c[0], -c[1]),
            Segment::Close => write!(d, "Z"),
        };
    }
    d
}

/// An embedded raster as an SVG `<image>`: its pixels as a PNG, placed by its matrix. Pixel
/// (x, y) lands at the artwork's `(a x + c y + tx, ty − (b x + d y))`, which in the SVG's y-down
/// space is `matrix(a b c d tx −ty)`. CMYK is shown as RGB without a colour profile.
fn draw_image(image: &program::Image, data: &[u8], svg: &mut String) {
    let Some(png) = image_png(image, data) else { return };
    let [a, b, c, d, tx, ty] = image.matrix;
    let _ = write!(
        svg,
        r#"<image width="{}" height="{}" transform="matrix({a} {b} {c} {d} {tx} {})" preserveAspectRatio="none" style="image-rendering:pixelated" href="data:image/png;base64,{}"/>"#,
        image.width,
        image.height,
        -ty,
        base64(&png)
    );
}

/// An embedded raster's pixels as a PNG: 8-bit grey or RGB as they are, CMYK as RGB without a
/// colour profile.
fn image_png(image: &program::Image, data: &[u8]) -> Option<Vec<u8>> {
    if image.bits != 8 {
        return None;
    }
    let pixels = data.get(image.data.clone())?;
    let count = (image.width * image.height) as usize;
    let (channels, rgb): (u32, std::borrow::Cow<[u8]>) = match image.channels {
        1 | 3 => (image.channels, pixels.into()),
        4 => (
            3,
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .take(count)
                .flat_map(|p| {
                    let k = 255 - u16::from(p[3]);
                    [0, 1, 2].map(|i| ((255 - u16::from(p[i])) * k / 255) as u8)
                })
                .collect::<Vec<u8>>()
                .into(),
        ),
        _ => return None,
    };
    open_formats_ai::png::encode(image.width, image.height, channels, &rgb)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn layer_json(layer: &Layer) -> Value {
    json!({
        "kind": "layer",
        "name": layer.name,
        "visible": layer.visible,
        "locked": layer.locked,
        "color": layer.color,
        "count": layer.items.len(),
        "items": layer.items.iter().rev().take(LISTED).map(item_json).collect::<Vec<_>>(),
    })
}

fn item_json(item: &Item) -> Value {
    match item {
        Item::Path(p) => json!({
            "kind": "path",
            "name": p.name,
            "anchors": p.anchors(),
            "bounds": p.bounds(),
            "fill": p.fill,
            "stroke": p.stroke.map(|(c, w)| json!({ "color": c, "width": w })),
        }),
        Item::Group(g) => json!({
            "kind": "group",
            "name": g.name,
            "count": g.items.len(),
            "items": g.items.iter().rev().take(LISTED).map(item_json).collect::<Vec<_>>(),
        }),
        Item::Text(t) => json!({ "kind": "text", "name": t.name, "text": t.text, "area": t.area.as_ref().and_then(|a| a.bounds()) }),
        Item::Image(i) => json!({ "kind": "image", "name": i.name, "width": i.width, "height": i.height, "channels": i.channels, "matrix": i.matrix }),
        Item::Placed(p) => json!({
            "kind": "placed",
            "name": p.name,
            "path": p.path,
            "relative": p.relative,
            "matrix": p.matrix,
            "bounds": p.bounds,
            "artBounds": p.art_bounds(),
            "mirrored": p.mirrored(),
            "turn": p.turn(),
            "rotation": p.rotation,
        }),
        Item::Layer(l) => layer_json(l),
    }
}
