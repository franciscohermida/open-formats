//! The whole document's geometry as JSON, for callers that place or redraw artwork: every path
//! with its segments, fill, stroke style, pattern and gradient paints, groups with their clips,
//! embedded and placed images with their matrices, text frames, and the pattern and gradient
//! swatches themselves.
//!
//! Points come in one of two spaces: the document's own (y up, as Illustrator's scripting gives
//! them in document coordinates), or one artboard's, measured from its top left with y running
//! down, as on the page. Every matrix comes in one form: a point (x, y) lands at
//! (m0 x + m2 y + m4, m1 x + m3 y + m5) in the output space. A pattern's own artwork stays in the
//! pattern's coordinates; the paint's matrix takes it to the output space.

use std::fmt::Write as _;

use open_formats_ai::program::{Document, Gradient, GradientPaint, Item, Path, PatternPaint, Segment};
use serde_json::{Value, json};

/// From the document's space to the output's: identity, or an artboard's (x − left, top − y).
#[derive(Clone, Copy)]
pub struct Space {
    left: f32,
    top: f32,
    flip: bool,
}

impl Space {
    pub fn document() -> Self {
        Space { left: 0.0, top: 0.0, flip: false }
    }

    /// Artboard coordinates: from its top left, y down.
    pub fn artboard(rect: [f32; 4]) -> Self {
        Space { left: rect[0], top: rect[1], flip: true }
    }

    fn point(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        if self.flip { [x - self.left, self.top - y] } else { [x, y] }
    }

    /// A matrix into the document (out = (a x + c y + tx, b x + d y + ty)) carried into this space.
    fn matrix(&self, [a, b, c, d, tx, ty]: [f32; 6]) -> [f32; 6] {
        if self.flip { [a, -b, c, -d, tx - self.left, self.top - ty] } else { [a, b, c, d, tx, ty] }
    }
}

fn round(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// SVG path data for segments, in `space`.
pub fn path_data(segments: &[Segment], space: Space) -> String {
    let mut d = String::new();
    let p = |q: [f32; 2]| {
        let [x, y] = space.point(q);
        format!("{} {}", round(x), round(y))
    };
    for s in segments {
        let _ = match *s {
            Segment::Move(a) => write!(d, "M{}", p(a)),
            Segment::Line(a) => write!(d, "L{}", p(a)),
            Segment::Curve(a, b, c) => write!(d, "C{} {} {}", p(a), p(b), p(c)),
            Segment::Close => write!(d, "Z"),
        };
    }
    d
}

fn paint(paint: &PatternPaint, space: Space) -> Value {
    json!({ "name": paint.name, "matrix": space.matrix(paint.matrix), "params": paint.params })
}

/// A gradient paint: its swatch (in `gradients`), and the matrix from its unit space (the ramp
/// from (0, 0) to (1, 0); a radial's unit circle) to the output space.
fn gradient_paint(paint: &GradientPaint, space: Space) -> Value {
    json!({
        "name": paint.name,
        "type": if paint.radial { "radial" } else { "linear" },
        "matrix": space.matrix(paint.matrix),
        "focal": paint.focal.map(|f| space.point(f)),
    })
}

/// A gradient swatch with its stops in order along the ramp.
pub fn gradient_json(g: &Gradient) -> Value {
    json!({
        "name": g.name,
        "type": if g.radial { "radial" } else { "linear" },
        "stops": g.stops.iter().map(|s| json!({ "offset": s.offset, "midpoint": s.midpoint, "color": s.ink.rgb, "ink": ink_json(&s.ink), "opacity": s.opacity })).collect::<Vec<_>>(),
    })
}

/// A colour as the file defines it: RGB as seen, and CMYK, grey or a named custom colour.
pub fn ink_json(ink: &open_formats_ai::program::Ink) -> Value {
    json!({
        "rgb": ink.rgb,
        "cmyk": ink.cmyk,
        "gray": ink.gray,
        "spot": ink.spot.as_ref().map(|(name, tint)| json!({ "name": name, "tint": tint })),
    })
}

fn path_json(p: &Path, space: Space) -> Value {
    json!({
        "kind": "path",
        "name": p.name,
        "d": path_data(&p.segments, space),
        "closed": p.segments.last() == Some(&Segment::Close),
        "fillRule": if p.even_odd { "evenodd" } else { "nonzero" },
        "fill": p.fill,
        "fillInk": p.fill_ink.as_ref().map(ink_json),
        "fillPattern": p.fill_pattern.as_ref().map(|f| paint(f, space)),
        "fillGradient": p.fill_gradient.as_ref().map(|g| gradient_paint(g, space)),
        "stroke": p.stroke.map(|(color, width)| {
            let style = p.stroke_style.clone().unwrap_or_default();
            let cap = ["butt", "round", "projecting"].get(style.cap as usize).copied().unwrap_or("butt");
            let join = ["miter", "round", "bevel"].get(style.join as usize).copied().unwrap_or("miter");
            json!({
                "color": color,
                "ink": p.stroke_ink.as_ref().map(ink_json),
                "width": width,
                "cap": cap,
                "join": join,
                "miterLimit": style.miter,
                "dash": style.dash,
                "dashOffset": style.dash_offset,
                "pattern": p.stroke_pattern.as_ref().map(|f| paint(f, space)),
                "gradient": p.stroke_gradient.as_ref().map(|g| gradient_paint(g, space)),
            })
        }),
        "opacity": p.opacity,
    })
}

/// Cubic segments of the text data (four points each, in the document's coordinates) as SVG
/// path data.
fn outline_data(segments: &[[f64; 8]], space: Space) -> String {
    let mut path = Vec::new();
    for (k, s) in segments.iter().enumerate() {
        let p = |i: usize| [s[2 * i] as f32, s[2 * i + 1] as f32];
        if k == 0 {
            path.push(Segment::Move(p(0)));
        }
        path.push(Segment::Curve(p(1), p(2), p(3)));
    }
    if let (Some(f), Some(l)) = (segments.first(), segments.last())
        && (f[0] - l[6]).abs() < 1e-3
        && (f[1] - l[7]).abs() < 1e-3
    {
        path.push(Segment::Close);
    }
    path_data(&path, space)
}

/// A text frame: its words, and when the text data has its layout, where it sits (the anchor,
/// each line's start, the matrix from its layout's coordinates: x along the line, y down) and its
/// runs' fonts and sizes (scaled by the frame's matrix, as Illustrator reports them).
fn text_json(t: &open_formats_ai::program::TextFrame, space: Space) -> Value {
    use open_formats_ai::text::Frame;
    let mut out = json!({
        "kind": "text",
        "name": t.name,
        "text": t.text,
        "area": t.area.as_ref().map(|a| path_data(&a.segments, space)),
    });
    let Some(l) = &t.layout else { return out };
    let point = |p: [f64; 2]| space.point([p[0] as f32, p[1] as f32]);
    let [a, b, c, d, e, f] = l.matrix.map(|v| v as f32);
    let scale = l.scale();
    out["frame"] = json!(match l.frame {
        Frame::Point => "point",
        Frame::Area { .. } => "area",
        Frame::OnPath { .. } => "onPath",
    });
    if let Frame::Area { outline } | Frame::OnPath { outline, .. } = &l.frame {
        out["outline"] = json!(outline_data(outline, space));
    }
    out["anchor"] = json!(point(l.anchor));
    out["matrix"] = json!(space.matrix([a, b, c, d, e, f]));
    out["turn"] = json!(l.turn());
    out["justify"] = json!(["left", "right", "center", "justify", "justify", "justify", "justify"].get(l.justify as usize).copied().unwrap_or("left"));
    out["lines"] = json!(l.lines.iter().map(|(words, at)| json!({ "text": words, "at": point(*at) })).collect::<Vec<_>>());
    out["runs"] = json!(
        l.runs
            .iter()
            .map(|r| json!({
                "text": r.text,
                "font": r.font,
                "size": r.size * scale,
                "leading": r.leading.map(|v| v * scale),
                "tracking": r.tracking,
                "fill": r.fill,
            }))
            .collect::<Vec<_>>()
    );
    out
}

/// Live effects with their parameters by key, colours by key, and the blend mode by name.
fn effects_json(effects: &[open_formats_ai::program::Effect]) -> Vec<Value> {
    effects
        .iter()
        .map(|e| {
            json!({
                "filter": e.filter,
                "title": e.title,
                "params": e.params.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
                "colors": e.colors.iter().map(|(k, c)| (k.clone(), json!(c))).collect::<serde_json::Map<_, _>>(),
                "blend": e.blend(),
            })
        })
        .collect()
}

pub fn items_json(items: &[Item], space: Space) -> Vec<Value> {
    items.iter().rev().map(|item| item_json(item, space)).collect()
}

fn item_json(item: &Item, space: Space) -> Value {
    match item {
        Item::Path(p) => path_json(p, space),
        Item::Group(g) => json!({
            "kind": "group",
            "name": g.name,
            "clip": g.clip.as_ref().map(|c| path_data(&c.segments, space)),
            "style": g.style,
            "effects": effects_json(&g.effects),
            "items": items_json(&g.items, space),
        }),
        Item::Layer(l) => json!({
            "kind": "layer",
            "name": l.name,
            "visible": l.visible,
            "locked": l.locked,
            "printing": l.printing,
            "style": l.style,
            "effects": effects_json(&l.effects),
            "items": items_json(&l.items, space),
        }),
        Item::Text(t) => text_json(t, space),
        // Pixel (x, y), rows running down, lands in the document at (a x + c y + tx, ty − (b x + d y)).
        Item::Image(i) => {
            let [a, b, c, d, tx, ty] = i.matrix;
            json!({
                "kind": "image",
                "name": i.name,
                "path": i.path,
                "width": i.width,
                "height": i.height,
                "channels": i.channels,
                "matrix": space.matrix([a, -b, c, -d, tx, ty]),
            })
        }
        Item::Placed(p) => json!({
            "kind": "placed",
            "name": p.name,
            "path": p.path,
            "relative": p.relative,
            "bounds": p.bounds,
            "matrix": space.matrix(p.matrix),
            "mirrored": p.mirrored(),
            "turn": p.turn(),
            "rotation": p.rotation,
        }),
    }
}

/// The whole document in `space`.
pub fn document_json(doc: &Document, space: Space, artboard: Option<usize>) -> Value {
    json!({
        "space": if artboard.is_some() { "artboard" } else { "document" },
        "artboard": artboard,
        "artboards": doc.artboards.iter().map(|a| json!({ "name": a.name, "rect": a.rect })).collect::<Vec<_>>(),
        "patterns": doc.patterns.iter().enumerate().map(|(index, p)| json!({
            "index": index,
            "name": p.name,
            "bounds": p.bounds,
            "tile": [p.bounds[2] - p.bounds[0], p.bounds[3] - p.bounds[1]],
            "items": items_json(&p.items, Space::document()),
        })).collect::<Vec<_>>(),
        "gradients": doc.gradients.iter().map(gradient_json).collect::<Vec<_>>(),
        "layers": doc.layers.iter().rev().map(|l| json!({
            "name": l.name,
            "visible": l.visible,
            "locked": l.locked,
            "printing": l.printing,
            "style": l.style,
            "effects": effects_json(&l.effects),
            "items": items_json(&l.items, space),
        })).collect::<Vec<_>>(),
    })
}
