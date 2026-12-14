//! Layer effects (layer styles) in the drawing from layers: drop and inner shadows, outer and
//! inner glows, colour and gradient overlays, and strokes. Read and drawn after photocraft's
//! effect renderer (`crates/compose/src/effects.rs` and `crates/io/src/effects_map.rs`, MIT or
//! Apache-2.0), whose formulas are measured against Photoshop: the stack order, shadows as a
//! shifted, spread and tent-blurred shape, glows' Range, strokes measured with a 5 × 5 chamfer
//! metric from sub-pixel edges, and how the layer's Fill knocks out what is beneath it.
//!
//! Bevel and emboss, satin, pattern overlays and pattern strokes, and gradient glows are not drawn;
//! they are named in the drawing's notes. Precise glows use the chamfer metric where photocraft
//! uses an exact Euclidean one, and contours are smooth curves through their points (corners are
//! rounded). Gradients follow photocraft's fitted model of Photoshop's interpolation (Smoothness,
//! the four methods, stop midpoints).
//!
//! Checked against Photoshop 2026:
//! an inner shadow, softer and precise (centre) inner glows, a precise outer glow, and linear
//! outside and radial inside gradient strokes on an anti-aliased ellipse, each within 3 levels at
//! the 99th percentile. An inside stroke shares the shape's part of the pixel with the layer and
//! blends in its own mode, not the layer's.
//!
//! A layer with effects is drawn whole over its rectangle grown by the effects' reach (past the
//! canvas where the layer ends at its edge): its content with clipped layers and masks, the
//! effects' coverage maps, and the layer with its interior effects. The rows of the document then
//! take it from there, the exterior
//! effects blending onto each row's backdrop in their own modes.

use super::{Px, blend_rgb, composite};
use crate::blend::BlendMode;
use crate::descriptor::{Descriptor, Value, VersionedDescriptor};

/// The farthest an effect is drawn from its layer's shape, in pixels.
const MAX_REACH: f32 = 512.0;
/// Coverage below which a pixel is outside the shape.
const INSIDE_EPS: f32 = 0.5 / 255.0;

/// An effect's shared settings.
#[derive(Debug, Clone, Copy)]
struct Common {
    blend: BlendMode,
    opacity: f32,
}

#[derive(Debug, Clone)]
struct Gradient {
    /// Colour stops (location 0..1, RGB) and the midpoint of each segment after a stop.
    stops: Vec<(f32, [f32; 3])>,
    mids: Vec<f32>,
    /// Opacity stops (location, opacity); empty when all opaque.
    opacity: Vec<(f32, f32)>,
    style: Style,
    angle: f32,
    scale: f32,
    reverse: bool,
    offset: (f32, f32),
    /// Smoothness (`Intr`), 0 to 1, and the interpolation method.
    smooth: f32,
    method: Method,
}

/// How a gradient interpolates between stops (`gradientsInterpolationMethod`, else `gs99`):
/// Classic in sRGB, Linear in linear light, Perceptual and Smooth in Oklab.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Method {
    Classic,
    Linear,
    Perceptual,
    Smooth,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Style {
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

#[derive(Debug, Clone)]
enum Paint {
    Color([f32; 3]),
    Gradient(Gradient),
}

#[derive(Debug, Clone)]
struct Shadow {
    common: Common,
    color: [f32; 3],
    angle: f32,
    global: bool,
    distance: f32,
    spread: f32,
    size: f32,
    contour: Option<Vec<f32>>,
    noise: f32,
    knocks_out: bool,
}

#[derive(Debug, Clone)]
struct Glow {
    common: Common,
    color: [f32; 3],
    precise: bool,
    spread: f32,
    size: f32,
    contour: Option<Vec<f32>>,
    range: f32,
    noise: f32,
    center: bool,
}

#[derive(Debug, Clone)]
struct Stroke {
    common: Common,
    size: f32,
    /// Inside and outside widths.
    widths: (f32, f32),
    paint: Paint,
}

#[derive(Debug, Clone)]
enum Effect {
    DropShadow(Shadow),
    InnerShadow(Shadow),
    OuterGlow(Glow),
    InnerGlow(Glow),
    ColorOverlay(Common, [f32; 3]),
    GradientOverlay(Common, Gradient),
    Stroke(Stroke),
}

/// A layer's effects as read from its `lfx2` block: those drawn, in the descriptor's order (the
/// first of a kind is the top one), and the names of the kinds that are on but not drawn.
#[derive(Debug, Clone, Default)]
pub(super) struct Effects {
    items: Vec<Effect>,
    pub(super) undrawn: Vec<&'static str>,
}

impl Effects {
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Bytes drawing these effects holds per pixel of their region: the content and the layer
    /// (16 bytes each), the shape and the blur and distance scratch, a map per exterior effect, and
    /// for each stroke its distances, coverage and colours.
    pub(super) fn bytes_per_pixel(&self) -> usize {
        let strokes = self.items.iter().filter(|e| matches!(e, Effect::Stroke(_))).count();
        let maps = self.items.len() - strokes;
        48 + 4 * maps + if strokes > 0 { 8 + 20 * strokes } else { 0 }
    }

    /// Pixels the effects can reach beyond the shape.
    pub(super) fn margin(&self) -> i64 {
        let m = self
            .items
            .iter()
            .map(|e| match e {
                Effect::DropShadow(s) | Effect::InnerShadow(s) => s.distance + s.size,
                Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.size,
                Effect::Stroke(s) => s.size,
                _ => 0.0,
            })
            .filter(|v| v.is_finite())
            .fold(0.0f32, f32::max);
        m.clamp(0.0, MAX_REACH).ceil() as i64 + 2
    }
}

// ---- reading `lfx2` ----

fn num(v: Option<&Value>) -> Option<f32> {
    match v? {
        Value::Double(d) => Some(*d as f32),
        Value::UnitFloat { value, .. } => Some(*value as f32),
        Value::Integer(i) => Some(*i as f32),
        _ => None,
    }
}

fn f(d: &Descriptor, key: &str, default: f32) -> f32 {
    num(d.get(key)).filter(|v| v.is_finite()).unwrap_or(default)
}

fn pct(d: &Descriptor, key: &str, default: f32) -> f32 {
    f(d, key, default * 100.0) / 100.0
}

fn desc<'a>(d: &'a Descriptor, key: &str) -> Option<&'a Descriptor> {
    match d.get(key)? {
        Value::Descriptor(x) | Value::GlobalObject(x) => Some(x),
        _ => None,
    }
}

fn enum_of<'a>(d: &'a Descriptor, key: &str) -> Option<&'a [u8]> {
    match d.get(key)? {
        Value::Enumerated { value, .. } => Some(value.as_bytes()),
        _ => None,
    }
}

fn flag(d: &Descriptor, key: &str, default: bool) -> bool {
    match d.get(key) {
        Some(Value::Boolean(b)) => *b,
        _ => default,
    }
}

/// Blend modes by their descriptor names, four-character and long.
fn blend_of(d: &Descriptor, default: BlendMode) -> BlendMode {
    const NAMES: [(&str, BlendMode); 45] = [
        ("Nrml", BlendMode::Normal),
        ("normal", BlendMode::Normal),
        ("Dslv", BlendMode::Dissolve),
        ("dissolve", BlendMode::Dissolve),
        ("Drkn", BlendMode::Darken),
        ("darken", BlendMode::Darken),
        ("Mltp", BlendMode::Multiply),
        ("multiply", BlendMode::Multiply),
        ("CBrn", BlendMode::ColorBurn),
        ("colorBurn", BlendMode::ColorBurn),
        ("linearBurn", BlendMode::LinearBurn),
        ("darkerColor", BlendMode::DarkerColor),
        ("Lghn", BlendMode::Lighten),
        ("lighten", BlendMode::Lighten),
        ("Scrn", BlendMode::Screen),
        ("screen", BlendMode::Screen),
        ("CDdg", BlendMode::ColorDodge),
        ("colorDodge", BlendMode::ColorDodge),
        ("linearDodge", BlendMode::LinearDodge),
        ("lighterColor", BlendMode::LighterColor),
        ("Ovrl", BlendMode::Overlay),
        ("overlay", BlendMode::Overlay),
        ("SftL", BlendMode::SoftLight),
        ("softLight", BlendMode::SoftLight),
        ("HrdL", BlendMode::HardLight),
        ("hardLight", BlendMode::HardLight),
        ("vividLight", BlendMode::VividLight),
        ("linearLight", BlendMode::LinearLight),
        ("pinLight", BlendMode::PinLight),
        ("hardMix", BlendMode::HardMix),
        ("Dfrn", BlendMode::Difference),
        ("difference", BlendMode::Difference),
        ("Xclu", BlendMode::Exclusion),
        ("exclusion", BlendMode::Exclusion),
        ("blendSubtraction", BlendMode::Subtract),
        ("blendDivide", BlendMode::Divide),
        ("H   ", BlendMode::Hue),
        ("hue", BlendMode::Hue),
        ("Strt", BlendMode::Saturation),
        ("saturation", BlendMode::Saturation),
        ("Clr ", BlendMode::Color),
        ("color", BlendMode::Color),
        ("Lmns", BlendMode::Luminosity),
        ("luminosity", BlendMode::Luminosity),
        ("passThrough", BlendMode::PassThrough),
    ];
    enum_of(d, "Md  ").and_then(|v| NAMES.iter().find(|(n, _)| n.as_bytes() == v)).map_or(default, |(_, m)| *m)
}

fn common(d: &Descriptor, blend: BlendMode, opacity: f32) -> Common {
    Common { blend: blend_of(d, blend), opacity: pct(d, "Opct", opacity).clamp(0.0, 1.0) }
}

/// A colour descriptor as RGB 0..1: `RGBC` (0..255, or 0..1 `redFloat`…), `Grsc`, `CMYC`, `HSBC`.
fn color_of(d: &Descriptor) -> Option<[f32; 3]> {
    let g = |k: &str| num(d.get(k));
    if d.get("redFloat").is_some() {
        return Some([g("redFloat")?, g("greenFloat")?, g("blueFloat")?]);
    }
    Some(match d.class_id.as_bytes() {
        b"Grsc" => [1.0 - g("Gry ")? / 100.0; 3],
        b"CMYC" => {
            let k = 1.0 - g("Blck")? / 100.0;
            [(1.0 - g("Cyn ")? / 100.0) * k, (1.0 - g("Mgnt")? / 100.0) * k, (1.0 - g("Ylw ")? / 100.0) * k]
        }
        b"HSBC" => {
            let (h, s, v) = (g("H   ")? / 360.0, g("Strt")? / 100.0, g("Brgh")? / 100.0);
            let i = (h * 6.0).floor();
            let ff = h * 6.0 - i;
            let (p, q, t) = (v * (1.0 - s), v * (1.0 - ff * s), v * (1.0 - (1.0 - ff) * s));
            match (i as i32).rem_euclid(6) {
                0 => [v, t, p],
                1 => [q, v, p],
                2 => [p, v, t],
                3 => [p, q, v],
                4 => [t, p, v],
                _ => [v, p, q],
            }
        }
        _ => [g("Rd  ")? / 255.0, g("Grn ")? / 255.0, g("Bl  ")? / 255.0],
    })
}

fn color(d: &Descriptor, key: &str) -> [f32; 3] {
    desc(d, key).and_then(color_of).unwrap_or([0.0; 3])
}

/// A contour (`ShpC` with `Crv ` points, 0..255 both ways) as a 256-entry table; `None` for the
/// linear one.
fn contour(d: &Descriptor, key: &str) -> Option<Vec<f32>> {
    let c = desc(d, key)?;
    let Some(Value::List(items)) = c.get("Crv ") else { return None };
    let points: Vec<(f32, f32)> = items
        .iter()
        .filter_map(|p| match p {
            Value::Descriptor(p) => Some((f(p, "Hrzn", 0.0) / 255.0, f(p, "Vrtc", 0.0) / 255.0)),
            _ => None,
        })
        .collect();
    let linear = points.len() == 2 && points[0] == (0.0, 0.0) && points[1] == (1.0, 1.0);
    (points.len() >= 2 && !linear).then(|| super::spline(&points).to_vec())
}

fn gradient(d: &Descriptor) -> Gradient {
    let mut stops = Vec::new();
    let mut mids = Vec::new();
    let mut opacity = Vec::new();
    let method = match enum_of(d, "gradientsInterpolationMethod").or_else(|| enum_of(d, "gs99")) {
        Some(b"Perc") => Method::Perceptual,
        Some(b"Lnr ") => Method::Linear,
        Some(b"Smoo") => Method::Smooth,
        _ => Method::Classic,
    };
    let smooth = desc(d, "Grad").map_or(0.0, |g| (f(g, "Intr", 0.0) / 4096.0).clamp(0.0, 1.0));
    if let Some(g) = desc(d, "Grad") {
        if let Some(Value::List(items)) = g.get("Clrs") {
            let mut raw: Vec<(f32, [f32; 3], f32)> = items
                .iter()
                .filter_map(|s| match s {
                    Value::Descriptor(s) => Some((f(s, "Lctn", 0.0) / 4096.0, desc(s, "Clr ").and_then(color_of)?, f(s, "Mdpn", 50.0) / 100.0)),
                    _ => None,
                })
                .collect();
            raw.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Midpoint k belongs to the segment after stop k.
            mids = raw.iter().skip(1).map(|s| s.2).collect();
            stops = raw.into_iter().map(|(l, c, _)| (l, c)).collect();
        }
        if let Some(Value::List(items)) = g.get("Trns") {
            for s in items {
                if let Value::Descriptor(s) = s {
                    opacity.push((f(s, "Lctn", 0.0) / 4096.0, f(s, "Opct", 100.0) / 100.0));
                }
            }
            opacity.sort_by(|a, b| a.0.total_cmp(&b.0));
            if opacity.iter().all(|o| o.1 >= 1.0) {
                opacity.clear();
            }
        }
    }
    if stops.len() < 2 {
        stops = vec![(0.0, [0.0; 3]), (1.0, [1.0; 3])];
        mids = vec![0.5];
    }
    let style = match enum_of(d, "Type") {
        Some(b"Rdl ") => Style::Radial,
        Some(b"Angl") => Style::Angle,
        Some(b"Rflc") => Style::Reflected,
        Some(b"Dmnd") => Style::Diamond,
        _ => Style::Linear,
    };
    let offset = desc(d, "Ofst").map_or((0.0, 0.0), |o| (pct(o, "Hrzn", 0.0), pct(o, "Vrtc", 0.0)));
    Gradient { stops, mids, opacity, style, angle: f(d, "Angl", 90.0), scale: pct(d, "Scl ", 1.0), reverse: flag(d, "Rvrs", false), offset, smooth, method }
}

fn shadow(d: &Descriptor, inner: bool) -> Shadow {
    Shadow {
        common: common(d, BlendMode::Multiply, 0.75),
        color: color(d, "Clr "),
        angle: f(d, "lagl", 120.0),
        global: flag(d, "uglg", true),
        distance: f(d, "Dstn", 5.0),
        spread: pct(d, "Ckmt", 0.0).clamp(0.0, 1.0),
        size: f(d, "blur", 5.0),
        contour: contour(d, "TrnS"),
        noise: pct(d, "Nose", 0.0),
        knocks_out: !inner && flag(d, "layerConceals", true),
    }
}

fn glow(d: &Descriptor, inner: bool) -> Glow {
    Glow {
        common: common(d, BlendMode::Screen, 0.75),
        color: color(d, "Clr "),
        precise: enum_of(d, "GlwT") == Some(b"PrBL"),
        spread: pct(d, "Ckmt", 0.0).clamp(0.0, 1.0),
        size: f(d, "blur", 5.0),
        contour: contour(d, "TrnS"),
        range: pct(d, "Inpr", 0.5),
        noise: pct(d, "Nose", 0.0),
        center: inner && enum_of(d, "glwS") == Some(b"SrcC"),
    }
}

/// Reads an `lfx2` block's data (a version, then a versioned descriptor); `None` when it cannot
/// be read.
pub(super) fn read(data: &[u8]) -> Option<Effects> {
    let mut out = Effects::default();
    let (vd, _) = VersionedDescriptor::parse_prefix(data.get(4..)?).ok()?;
    let d = vd.descriptor;
    if !flag(&d, "masterFXSwitch", true) {
        return Some(out);
    }
    const KINDS: [(&str, &str); 10] = [
        ("DrSh", "dropShadowMulti"),
        ("IrSh", "innerShadowMulti"),
        ("OrGl", ""),
        ("IrGl", ""),
        ("ebbl", ""),
        ("ChFX", ""),
        ("SoFi", "solidFillMulti"),
        ("GrFl", "gradientFillMulti"),
        ("patternFill", ""),
        ("FrFX", "frameFXMulti"),
    ];
    for (single, multi) in KINDS {
        let list: Vec<&Descriptor> = match (!multi.is_empty()).then(|| d.get(multi)).flatten() {
            Some(Value::List(items)) => items
                .iter()
                .filter_map(|v| match v {
                    Value::Descriptor(x) => Some(x),
                    _ => None,
                })
                .collect(),
            _ => desc(&d, single).into_iter().collect(),
        };
        for e in list {
            if !flag(e, "enab", false) || !flag(e, "present", true) {
                continue;
            }
            let effect = match single {
                "DrSh" => Effect::DropShadow(shadow(e, false)),
                "IrSh" => Effect::InnerShadow(shadow(e, true)),
                "OrGl" | "IrGl" if e.get("Grad").is_some() && !matches!(enum_of(e, "GlwC"), Some(b"SClr")) => {
                    out.undrawn.push("gradient glows not drawn");
                    continue;
                }
                "OrGl" => Effect::OuterGlow(glow(e, false)),
                "IrGl" => Effect::InnerGlow(glow(e, true)),
                "SoFi" => Effect::ColorOverlay(common(e, BlendMode::Normal, 1.0), color(e, "Clr ")),
                "GrFl" => Effect::GradientOverlay(common(e, BlendMode::Normal, 1.0), gradient(e)),
                "FrFX" => {
                    let paint = match enum_of(e, "PntT") {
                        Some(b"GrFl") => Paint::Gradient(gradient(e)),
                        Some(b"Ptrn") => {
                            out.undrawn.push("pattern strokes not drawn");
                            continue;
                        }
                        _ => Paint::Color(color(e, "Clr ")),
                    };
                    let size = f(e, "Sz  ", 3.0).max(0.0);
                    let widths = match enum_of(e, "Styl") {
                        Some(b"InsF") => (size, 0.0),
                        Some(b"CtrF") => (size / 2.0, size / 2.0),
                        _ => (0.0, size),
                    };
                    Effect::Stroke(Stroke { common: common(e, BlendMode::Normal, 1.0), size, widths, paint })
                }
                "ebbl" => {
                    out.undrawn.push("bevel and emboss effects not drawn");
                    continue;
                }
                "ChFX" => {
                    out.undrawn.push("satin effects not drawn");
                    continue;
                }
                _ => {
                    out.undrawn.push("pattern overlays not drawn");
                    continue;
                }
            };
            out.items.push(effect);
        }
    }
    Some(out)
}

/// Reads a legacy `lrFX` block (layers saved without `lfx2`): a version and count, then per
/// effect `8BIM`, a key, a size and fixed fields (offsets after photocraft's reader). Shadows,
/// glows and the colour overlay are drawn; a bevel is named.
pub(super) fn read_legacy(data: &[u8]) -> Effects {
    let mut out = Effects::default();
    let be16 = |at: usize| data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let be32 = |at: usize| data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let fixed = |at: usize| be32(at).map(|v| v as i32 as f32 / 65536.0);
    // Colour space (2 bytes), then four 16-bit components (RGB uses the first three).
    let color_at = |at: usize| -> Option<[f32; 3]> { Some(std::array::from_fn(|k| be16(at + 2 + k * 2).map_or(0.0, |v| f32::from(v >> 8) / 255.0))) };
    let blend_at = |at: usize| -> BlendMode { data.get(at + 4..at + 8).map_or(BlendMode::Normal, |k| BlendMode::from_key([k[0], k[1], k[2], k[3]])) };
    let flag_at = |at: usize| data.get(at).is_some_and(|&b| b != 0);
    let byte_at = |at: usize| data.get(at).map_or(1.0, |&b| f32::from(b) / 255.0);
    let Some(count) = be16(2) else { return out };
    let mut at = 4usize;
    for _ in 0..count {
        if data.get(at..at + 4) != Some(b"8BIM") {
            break;
        }
        let (Some(key), Some(size)) = (data.get(at + 4..at + 8), be32(at + 8)) else { break };
        let b = at + 12;
        match key {
            // The common state (`cmnS`): a version, then whether the effects are visible.
            b"cmnS" if !flag_at(b + 4) => return Effects::default(),
            b"dsdw" | b"isdw" if flag_at(b + 38) => {
                let s = Shadow {
                    common: Common { blend: blend_at(b + 30), opacity: byte_at(b + 40) },
                    color: color_at(b + 20).unwrap_or([0.0; 3]),
                    angle: fixed(b + 12).unwrap_or(120.0),
                    global: flag_at(b + 39),
                    distance: fixed(b + 16).unwrap_or(0.0),
                    spread: 0.0,
                    size: fixed(b + 4).unwrap_or(0.0),
                    contour: None,
                    noise: 0.0,
                    knocks_out: key == b"dsdw",
                };
                out.items.push(if key == b"dsdw" { Effect::DropShadow(s) } else { Effect::InnerShadow(s) });
            }
            b"oglw" | b"iglw" if flag_at(b + 30) => {
                let g = Glow {
                    common: Common { blend: blend_at(b + 22), opacity: byte_at(b + 31) },
                    color: color_at(b + 12).unwrap_or([1.0; 3]),
                    precise: false,
                    spread: 0.0,
                    size: fixed(b + 4).unwrap_or(0.0),
                    contour: None,
                    range: 0.5,
                    noise: 0.0,
                    center: false,
                };
                out.items.push(if key == b"oglw" { Effect::OuterGlow(g) } else { Effect::InnerGlow(g) });
            }
            b"sofi" if flag_at(b + 23) => {
                out.items.push(Effect::ColorOverlay(Common { blend: blend_at(b + 4), opacity: byte_at(b + 22) }, color_at(b + 12).unwrap_or([0.0; 3])));
            }
            // Version, angle, strength, blur, two blend modes, two colours, style, two
            // opacities, then the enabled flag.
            b"bevl" if flag_at(b + 55) => out.undrawn.push("bevel and emboss effects not drawn"),
            _ => {}
        }
        let Some(next) = b.checked_add(size as usize) else { break };
        at = next;
    }
    out
}

// ---- coverage maps ----

/// A single-channel map over the effect region.
#[derive(Clone)]
struct Map {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Map {
    /// Shifted copy (bilinear); outside reads `outside`.
    fn shifted(&self, dx: f32, dy: f32, outside: f32) -> Map {
        let (fx, fy) = (dx.floor(), dy.floor());
        let (ax, ay) = (dx - fx, dy - fy);
        let s = |x: i64, y: i64| if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 { outside } else { self.v[y as usize * self.w + x as usize] };
        let mut out = Map { w: self.w, h: self.h, v: vec![0.0; self.v.len()] };
        for y in 0..self.h as i64 {
            for x in 0..self.w as i64 {
                let (sx, sy) = (x - fx as i64, y - fy as i64);
                let top = s(sx, sy) * (1.0 - ax) + s(sx - 1, sy) * ax;
                let bottom = s(sx, sy - 1) * (1.0 - ax) + s(sx - 1, sy - 1) * ax;
                out.v[y as usize * self.w + x as usize] = top * (1.0 - ay) + bottom * ay;
            }
        }
        out
    }

    fn map(mut self, f: impl Fn(f32) -> f32) -> Map {
        self.v.iter_mut().for_each(|v| *v = f(*v));
        self
    }
}

const CHAMFER_INF: f32 = 1e20;

/// Two-pass 5 × 5 chamfer distances from per-pixel start values (`CHAMFER_INF`: not a seed).
fn chamfer(mut d: Vec<f32>, w: usize, h: usize) -> Vec<f32> {
    const S2: f32 = std::f32::consts::SQRT_2;
    const S5: f32 = 2.236_068;
    const FWD: [(i64, i64, f32); 8] = [(-1, 0, 1.0), (-1, -1, S2), (0, -1, 1.0), (1, -1, S2), (-1, -2, S5), (1, -2, S5), (-2, -1, S5), (2, -1, S5)];
    let (wi, hi) = (w as i64, h as i64);
    let relax = |x: i64, y: i64, sign: i64, d: &mut [f32]| {
        let i = (y * wi + x) as usize;
        let mut best = d[i];
        for &(ox, oy, wt) in &FWD {
            let (nx, ny) = (x + ox * sign, y + oy * sign);
            if nx >= 0 && ny >= 0 && nx < wi && ny < hi {
                best = best.min(d[(ny * wi + nx) as usize] + wt);
            }
        }
        d[i] = best;
    };
    for y in 0..hi {
        for x in 0..wi {
            relax(x, y, 1, &mut d);
        }
    }
    for y in (0..hi).rev() {
        for x in (0..wi).rev() {
            relax(x, y, -1, &mut d);
        }
    }
    d
}

/// Distance from each pixel centre outside the shape to its edge (the edge inside a partly
/// covered pixel placed by its coverage); −0.5 inside.
fn dist_outside(s: &Map) -> Vec<f32> {
    let start = s.v.iter().map(|&a| if a > INSIDE_EPS { 1.0 - a.min(1.0) } else { CHAMFER_INF }).collect();
    chamfer(start, s.w, s.h).iter().zip(&s.v).map(|(d, &a)| if a > INSIDE_EPS { -0.5 } else { d - 0.5 }).collect()
}

/// Alpha relative to its 3 × 3 neighbourhood's largest: an edge pixel's coverage apart from the
/// fill's own opacity.
fn local_coverage(s: &Map) -> Map {
    let get = |x: i64, y: i64| if x < 0 || y < 0 || x >= s.w as i64 || y >= s.h as i64 { 0.0 } else { s.v[y as usize * s.w + x as usize] };
    let mut out = s.clone();
    for y in 0..s.h as i64 {
        for x in 0..s.w as i64 {
            let a = get(x, y);
            if a <= INSIDE_EPS {
                continue;
            }
            let mut mx = a;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    mx = mx.max(get(x + dx, y + dy));
                }
            }
            out.v[y as usize * s.w + x as usize] = (a / mx).min(1.0);
        }
    }
    out
}

/// Distance from each pixel centre inside the shape to its edge; −0.5 outside.
fn dist_inside(s: &Map) -> Vec<f32> {
    let cov = local_coverage(s);
    let start =
        s.v.iter()
            .zip(&cov.v)
            .map(|(&a, &c)| {
                if a <= INSIDE_EPS {
                    0.0
                } else if c < 1.0 - INSIDE_EPS {
                    c
                } else {
                    CHAMFER_INF
                }
            })
            .collect();
    chamfer(start, s.w, s.h).iter().zip(&s.v).map(|(d, &a)| if a <= INSIDE_EPS { -0.5 } else { d - 0.5 }).collect()
}

/// Grows the shape by `r` whole pixels, keeping its soft edge.
fn dilate(s: &Map, r: f32) -> Map {
    if r <= 0.0 {
        return s.clone();
    }
    let d = dist_outside(s);
    let mut out = s.clone();
    for (o, d) in out.v.iter_mut().zip(d) {
        *o = if d < 0.0 { (*o + r).min(1.0) } else { o.max((r + 0.5 - d).clamp(0.0, 1.0)) };
    }
    out
}

/// Normalised taps of a centred box of fractional width `w` (at least 1).
fn box_weights(w: f32) -> Vec<f32> {
    let w = if w.is_nan() { 1.0 } else { w.clamp(1.0, MAX_REACH) };
    let half = w / 2.0;
    let r = (half - 0.5).ceil().max(0.0) as i64;
    let v: Vec<f32> = (-r..=r).map(|i| ((i as f32 + 0.5).min(half) - (i as f32 - 0.5).max(-half)).max(0.0)).collect();
    let sum: f32 = v.iter().sum();
    v.iter().map(|x| x / sum).collect()
}

/// One box pass of fractional width `bw` over `src` (zero outside it) into `dst`, as running
/// sums: the taps of [`box_weights`] are `r - 1` whole ones each side of the centre and the two
/// end taps at `f`, normalised by the width.
fn box_line(src: &[f32], dst: &mut [f32], bw: f32, prefix: &mut Vec<f64>) {
    let bw = if bw.is_nan() { 1.0 } else { bw.clamp(1.0, MAX_REACH) };
    let half = bw / 2.0;
    let r = (half - 0.5).ceil().max(0.0) as usize;
    if r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let f = f64::from((half - (r as f32 - 0.5)).clamp(0.0, 1.0));
    let norm = 1.0 / (2.0 * (r as f64 - 1.0) + 1.0 + 2.0 * f);
    let n = src.len();
    prefix.clear();
    prefix.push(0.0);
    let mut acc = 0.0f64;
    for &v in src {
        acc += f64::from(v);
        prefix.push(acc);
    }
    for (x, out) in dst.iter_mut().enumerate() {
        // Whole taps from x − (r − 1) to x + (r − 1).
        let (a, b) = ((x + 1).saturating_sub(r), (x + r).min(n));
        let mut sum = prefix[b] - prefix[a];
        if x >= r {
            sum += f * f64::from(src[x - r]);
        }
        if x + r < n {
            sum += f * f64::from(src[x + r]);
        }
        *out = (sum * norm) as f32;
    }
}

/// Two box passes of width `w` each way (a tent), as Photoshop softens shadows and glows.
fn tent(m: &mut Map, w: f32) {
    let taps = box_weights(w).len();
    if !w.is_finite() || taps < 2 {
        return;
    }
    // Each line is padded by the two boxes' reach, so what the first pass spreads past an end
    // still reaches the second, as in one convolution with the tent.
    let pad = taps - 1;
    let mut prefix = Vec::new();
    let mut line = Vec::new();
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let mut blur = |values: &mut dyn Iterator<Item = f32>, n: usize, out: &mut dyn FnMut(usize, f32)| {
        line.clear();
        line.resize(n + 2 * pad, 0.0);
        for (i, v) in values.enumerate() {
            line[pad + i] = v;
        }
        a.resize(line.len(), 0.0);
        b.resize(line.len(), 0.0);
        box_line(&line, &mut a, w, &mut prefix);
        box_line(&a, &mut b, w, &mut prefix);
        for i in 0..n {
            out(i, b[pad + i]);
        }
    };
    let (mw, mh) = (m.w, m.h);
    for y in 0..mh {
        let row: Vec<f32> = m.v[y * mw..(y + 1) * mw].to_vec();
        blur(&mut row.into_iter(), mw, &mut |x, v| m.v[y * mw + x] = v);
    }
    for x in 0..mw {
        let column: Vec<f32> = (0..mh).map(|y| m.v[y * mw + x]).collect();
        blur(&mut column.into_iter(), mh, &mut |y, v| m.v[y * mw + x] = v);
    }
}

/// [`tent`] as a direct convolution with the two boxes' kernel, to test the running sums by.
#[cfg(test)]
fn tent_direct(m: &mut Map, w: f32) {
    if !w.is_finite() {
        return;
    }
    let b = box_weights(w);
    if b.len() < 2 {
        return;
    }
    let mut kernel = vec![0.0f32; b.len() * 2 - 1];
    for (i, x) in b.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            kernel[i + j] += x * y;
        }
    }
    let r = (kernel.len() as i64 - 1) / 2;
    let (w, h) = (m.w as i64, m.h as i64);
    let mut tmp = vec![0.0f32; m.v.len()];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (i, k) in kernel.iter().enumerate() {
                let xx = x + i as i64 - r;
                if xx >= 0 && xx < w {
                    acc += m.v[(y * w + xx) as usize] * k;
                }
            }
            tmp[(y * w + x) as usize] = acc;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (i, k) in kernel.iter().enumerate() {
                let yy = y + i as i64 - r;
                if yy >= 0 && yy < h {
                    acc += tmp[(yy * w + x) as usize] * k;
                }
            }
            m.v[(y * w + x) as usize] = acc;
        }
    }
}

fn lut(table: &[f32], v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0) * (table.len() - 1) as f32;
    let i = x.floor() as usize;
    let j = (i + 1).min(table.len() - 1);
    table[i] + (table[j] - table[i]) * (x - i as f32)
}

/// Deterministic per-pixel noise from document coordinates (photocraft's hash).
fn hash_noise(x: i64, y: i64) -> f32 {
    let mut h = (x as i32 as u32).wrapping_mul(0x8da6_b343) ^ (y as i32 as u32).wrapping_mul(0xd816_3841) ^ 0x9e37_79b9;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0xffff) as f32 / 65536.0
}

fn noise(m: &mut Map, amount: f32, origin: (i64, i64)) {
    if !amount.is_finite() || amount <= 0.0 {
        return;
    }
    for y in 0..m.h {
        for x in 0..m.w {
            let v = &mut m.v[y * m.w + x];
            if *v > 0.0 {
                let n = hash_noise(origin.0 + x as i64, origin.1 + y as i64);
                *v = (*v + (n - 0.5) * 2.0 * amount).clamp(0.0, 1.0);
            }
        }
    }
}

/// Offset of an effect lit from `angle` at `distance`, in whole pixels (the shadow falls away).
fn offset(angle: f32, distance: f32) -> (f32, f32) {
    let a = angle.to_radians();
    ((-a.cos() * distance).round(), (a.sin() * distance).round())
}

fn shadow_map(shape: &Map, s: &Shadow, light: f32, inner: bool, origin: (i64, i64)) -> Map {
    let (dx, dy) = offset(if s.global { light } else { s.angle }, s.distance);
    let src = if inner { shape.clone().map(|a| 1.0 - a) } else { shape.clone() };
    let mut m = src.shifted(dx, dy, if inner { 1.0 } else { 0.0 });
    // Spread: whole pixels of growth, the rest softened.
    m = dilate(&m, (s.size * s.spread).round());
    tent(&mut m, s.size * (1.0 - s.spread));
    if let Some(c) = &s.contour {
        m = m.map(|v| lut(c, v));
    }
    noise(&mut m, s.noise, origin);
    if inner {
        m.v.iter_mut().zip(&shape.v).for_each(|(v, a)| *v *= a);
    }
    m
}

fn glow_map(shape: &Map, g: &Glow, inner: bool, origin: (i64, i64)) -> Map {
    let src = if inner { shape.clone().map(|a| 1.0 - a) } else { shape.clone() };
    let mut m = if g.precise {
        // Falls from 0.5 at the edge to 0 at `size + 1`, solid within the spread.
        let d = if inner { dist_inside(shape) } else { dist_outside(&src) };
        let solid = g.size * g.spread;
        let soft = (g.size + 1.0 - solid).max(1e-3);
        Map {
            w: shape.w,
            h: shape.h,
            v: d.iter()
                .map(|d| {
                    let d = d + 0.5;
                    if d <= solid { 1.0 } else { 0.5 * (1.0 - (d - solid) / soft).clamp(0.0, 1.0) }
                })
                .collect(),
        }
    } else {
        let mut m = dilate(&src, (g.size * g.spread).round());
        tent(&mut m, g.size * (1.0 - g.spread));
        m
    };
    // Range stretches the coverage (`min(v / range, 1)`) before the contour.
    let range = if g.range.is_finite() { g.range.clamp(0.01, 1.0) } else { 1.0 };
    m = m.map(|v| {
        let v = (v / range).min(1.0);
        g.contour.as_ref().map_or(v, |c| lut(c, v))
    });
    if inner && g.center {
        m = m.map(|v| 1.0 - v);
    }
    noise(&mut m, g.noise, origin);
    if inner {
        m.v.iter_mut().zip(&shape.v).for_each(|(v, a)| *v *= a);
    }
    m
}

// ---- gradients ----

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(to_linear);
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn from_oklab(p: [f32; 3]) -> [f32; 3] {
    let l = (p[0] + 0.396_337_78 * p[1] + 0.215_803_76 * p[2]).powi(3);
    let m = (p[0] - 0.105_561_346 * p[1] - 0.063_854_17 * p[2]).powi(3);
    let s = (p[0] - 0.089_484_18 * p[1] - 1.291_485_5 * p[2]).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(to_srgb)
}

/// Smooth's progress across a segment at u = 0, 1/16, …, 1 (photocraft's measurement on
/// Photoshop 27.11).
const SMOOTH_EASE: [f32; 17] = [0.0, 0.0438, 0.099, 0.1644, 0.2303, 0.2988, 0.3667, 0.433, 0.4974, 0.5642, 0.6302, 0.6985, 0.7656, 0.8333, 0.8945, 0.9517, 1.0];

/// The gradient's colour at `t` as Photoshop interpolates it (photocraft's fitted model): stop
/// midpoints remap each segment; Smoothness blends a straight line with a Catmull-Rom curve
/// through the stops (end tangents at half the chord's slope), in the method's space; Smooth
/// eases straight across in Oklab.
fn sample(g: &Gradient, t: f32) -> [f32; 4] {
    let into = |c: [f32; 3]| match g.method {
        Method::Classic => c,
        Method::Linear => c.map(to_linear),
        Method::Perceptual | Method::Smooth => to_oklab(c),
    };
    let out = |c: [f32; 3]| match g.method {
        Method::Classic => c.map(|v| v.clamp(0.0, 1.0)),
        Method::Linear => c.map(to_srgb),
        Method::Perceptual | Method::Smooth => from_oklab(c),
    };
    let stops: Vec<(f32, [f32; 3])> = g.stops.iter().map(|(p, c)| (*p, into(*c))).collect();
    let n = stops.len();
    let c = if t <= stops[0].0 {
        stops[0].1
    } else if t >= stops[n - 1].0 {
        stops[n - 1].1
    } else {
        let i = stops.windows(2).position(|w| t >= w[0].0 && t <= w[1].0).unwrap_or(0);
        let (t0, t1) = (stops[i].0, stops[i + 1].0);
        let h = (t1 - t0).max(1e-6);
        let mut u = (t - t0) / h;
        let mid = g.mids.get(i).copied().unwrap_or(0.5).clamp(0.05, 0.95);
        u = if u <= mid { 0.5 * u / mid } else { 0.5 + 0.5 * (u - mid) / (1.0 - mid) };
        let (p0, p1) = (stops[i].1, stops[i + 1].1);
        if g.method == Method::Smooth {
            let x = u.clamp(0.0, 1.0) * 16.0;
            let k = (x.floor() as usize).min(15);
            let e = SMOOTH_EASE[k] + (SMOOTH_EASE[k + 1] - SMOOTH_EASE[k]) * (x - k as f32);
            std::array::from_fn(|c| p0[c] + (p1[c] - p0[c]) * e)
        } else {
            let tangent = |k: usize| -> [f32; 3] {
                let (a, b) = match k {
                    0 => (0, 1),
                    k if k == n - 1 => (n - 2, n - 1),
                    k => (k - 1, k + 1),
                };
                let d = (stops[b].0 - stops[a].0).max(1e-6);
                let half = if k == 0 || k == n - 1 { 0.5 } else { 1.0 };
                std::array::from_fn(|c| (stops[b].1[c] - stops[a].1[c]) / d * half)
            };
            let (m0, m1) = (tangent(i), tangent(i + 1));
            let (u2, u3) = (u * u, u * u * u);
            let (h00, h10, h01, h11) = (2.0 * u3 - 3.0 * u2 + 1.0, u3 - 2.0 * u2 + u, -2.0 * u3 + 3.0 * u2, u3 - u2);
            std::array::from_fn(|c| {
                let linear = p0[c] + (p1[c] - p0[c]) * u;
                let spline = h00 * p0[c] + h10 * h * m0[c] + h01 * p1[c] + h11 * h * m1[c];
                (linear + (spline - linear) * g.smooth).clamp(p0[c].min(p1[c]), p0[c].max(p1[c]))
            })
        }
    };
    let c = out(c);
    let alpha = match &g.opacity[..] {
        [] => 1.0,
        o if t <= o[0].0 => o[0].1,
        o => o.windows(2).find(|w| t <= w[1].0).map_or(o[o.len() - 1].1, |w| {
            let u = if w[1].0 > w[0].0 { (t - w[0].0) / (w[1].0 - w[0].0) } else { 0.0 };
            w[0].1 + (w[1].1 - w[0].1) * u
        }),
    };
    [c[0], c[1], c[2], alpha]
}

/// The gradient parameter at pixel centre `(x, y)` with the gradient laid over `frame`
/// (left, top, right, bottom).
fn gradient_t(g: &Gradient, frame: [f32; 4], x: f32, y: f32) -> f32 {
    let w = (frame[2] - frame[0]).max(1.0);
    let h = (frame[3] - frame[1]).max(1.0);
    let cx = frame[0] + w / 2.0 + g.offset.0 * w;
    let cy = frame[1] + h / 2.0 + g.offset.1 * h;
    let (s, c) = g.angle.to_radians().sin_cos();
    let (dx, dy) = (x - cx, y - cy);
    let along = dx * c - dy * s;
    let across = dx * s + dy * c;
    let scale = g.scale.max(1e-3);
    let chord = (w / c.abs().max(1e-6)).min(h / s.abs().max(1e-6)).max(1.0) * scale;
    let len = ((c * w).powi(2) + (s * h).powi(2)).sqrt().max(1.0) * scale;
    let corner = 0.5 * (c - s);
    let t = match g.style {
        Style::Linear => (along - corner) / chord + 0.5,
        Style::Reflected => ((along - corner) / (chord / 2.0)).abs(),
        Style::Radial => (dx * dx + dy * dy).sqrt() / (len / 2.0),
        Style::Diamond => (along.abs() + across.abs()) / (len / 2.0),
        Style::Angle => ((g.angle.to_radians() - (-dy).atan2(dx)) / std::f32::consts::TAU).rem_euclid(1.0),
    }
    .clamp(0.0, 1.0);
    if g.reverse { 1.0 - t } else { t }
}

// ---- the layer drawn with its effects ----

/// An exterior effect's coverage and paint, blended onto the backdrop row by row.
struct Exterior {
    map: Vec<f32>,
    color: [f32; 3],
    common: Common,
}

/// An outside stroke: its share of each pixel and its colours.
struct OutsideStroke {
    share: Vec<f32>,
    colors: Vec<[f32; 4]>,
    blend: BlendMode,
}

/// A layer drawn with its effects over `rect` (document pixels: left, top, width, height).
pub(super) struct Drawn {
    left: i64,
    top: i64,
    w: usize,
    h: usize,
    /// The layer's Fill, for the blend modes whose Fill is not plain coverage.
    fill: f32,
    exterior: Vec<Exterior>,
    strokes: Vec<OutsideStroke>,
    /// The layer with its interior effects, straight alpha, Fill applied.
    lay: Vec<Px>,
    /// Inside parts of strokes, laid over the composited layer.
    inner: Vec<InsideStroke>,
    /// The shape's coverage, kept when there are inside strokes.
    shape: Vec<f32>,
}

/// An inside stroke: its coverage (the shape's alpha applied) and colours.
struct InsideStroke {
    cover: Vec<f32>,
    colors: Vec<[f32; 4]>,
    common: Common,
}

/// Draws a layer's effects. `content` is the layer over the region (masks and clipped layers
/// applied), row-major `w` × `h`, at document `(left, top)`; `fill` its Fill; `light` the
/// document's global light angle.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(effects: &Effects, content: Vec<Px>, w: usize, h: usize, left: i64, top: i64, fill: f32, light: f32) -> Drawn {
    let shape = Map { w, h, v: content.iter().map(|p| p[3]).collect() };
    let origin = (left, top);
    let inside = |a: f32| a > INSIDE_EPS;
    // Exterior effects, drawn bottom first: drop shadows, then outer glows; of each kind the
    // last listed is lowest.
    let knock_out = |m: &mut Vec<f32>| {
        let see_through = 1.0 - fill.clamp(0.0, 1.0);
        m.iter_mut().zip(&shape.v).for_each(|(c, a)| *c *= 1.0 - a * see_through);
    };
    let mut exterior = Vec::new();
    for e in effects.items.iter().rev() {
        if let Effect::DropShadow(s) = e {
            let mut m = shadow_map(&shape, s, light, false, origin).v;
            if s.knocks_out {
                knock_out(&mut m);
            }
            exterior.push(Exterior { map: m, color: s.color, common: s.common });
        }
    }
    for e in effects.items.iter().rev() {
        if let Effect::OuterGlow(g) = e {
            let mut m = glow_map(&shape, g, false, origin).v;
            knock_out(&mut m);
            exterior.push(Exterior { map: m, color: g.color, common: g.common });
        }
    }

    // The layer at its Fill, then its interior effects painted within the shape (coverage 1
    // inside it, the shape's alpha applied at the end).
    let bounds = shape_bounds(&shape, left, top);
    let mut lay: Vec<Px> = content.iter().map(|p| [p[0], p[1], p[2], if inside(p[3]) { fill } else { 0.0 }]).collect();
    let rel = |m: &Map| -> Vec<f32> { m.v.iter().zip(&shape.v).map(|(m, a)| if inside(*a) { (m / a).min(1.0) } else { 0.0 }).collect() };
    let paint_lay = |lay: &mut Vec<Px>, cover: &dyn Fn(usize) -> f32, color: &dyn Fn(usize) -> [f32; 4], c: Common| {
        for (i, p) in lay.iter_mut().enumerate() {
            let a = cover(i) * c.opacity;
            if a > 0.0 {
                let s = color(i);
                *p = composite(c.blend, *p, [s[0], s[1], s[2], s[3] * a], 1.0);
            }
        }
    };
    let at = |i: usize| ((left + (i % w) as i64) as f32 + 0.5, (top + (i / w) as i64) as f32 + 0.5);
    let full = |i: usize| if inside(shape.v[i]) { 1.0 } else { 0.0 };
    for e in effects.items.iter().rev() {
        if let Effect::GradientOverlay(c, g) = e {
            paint_lay(
                &mut lay,
                &full,
                &|i| {
                    let (x, y) = at(i);
                    sample(g, gradient_t(g, bounds, x, y))
                },
                *c,
            );
        }
    }
    for e in effects.items.iter().rev() {
        if let Effect::ColorOverlay(c, color) = e {
            paint_lay(&mut lay, &full, &|_| [color[0], color[1], color[2], 1.0], *c);
        }
    }
    for e in effects.items.iter().rev() {
        if let Effect::InnerGlow(g) = e {
            let m = rel(&glow_map(&shape, g, true, origin));
            paint_lay(&mut lay, &|i| m[i], &|_| [g.color[0], g.color[1], g.color[2], 1.0], g.common);
        }
    }
    for e in effects.items.iter().rev() {
        if let Effect::InnerShadow(s) = e {
            let m = rel(&shadow_map(&shape, s, light, true, origin));
            paint_lay(&mut lay, &|i| m[i], &|_| [s.color[0], s.color[1], s.color[2], 1.0], s.common);
        }
    }
    // Strokes: inside parts over the layer, bottom instance first.
    let strokes: Vec<&Stroke> = effects
        .items
        .iter()
        .filter_map(|e| match e {
            Effect::Stroke(s) => Some(s),
            _ => None,
        })
        .collect();
    let (din, dout) = if strokes.is_empty() { (Vec::new(), Vec::new()) } else { (dist_inside(&shape), dist_outside(&shape)) };
    let paint_color = |p: &Paint, frame: [f32; 4], i: usize| -> [f32; 4] {
        match p {
            Paint::Color(c) => [c[0], c[1], c[2], 1.0],
            Paint::Gradient(g) => {
                let (x, y) = at(i);
                sample(g, gradient_t(g, frame, x, y))
            }
        }
    };
    let frame_of = |st: &Stroke| {
        let grow = (st.widths.1.min(MAX_REACH).ceil() - 1.0).max(0.0);
        [bounds[0] - grow, bounds[1] - grow, bounds[2] + grow, bounds[3] + grow]
    };
    // Inside parts blend in the stroke's own mode over the layer as composited, not in the
    // layer's mode: a red inside stroke on a Multiply layer stays red (pwa-ios-install-1).
    let mut inner = Vec::new();
    for st in strokes.iter().rev() {
        let (in_w, _) = st.widths;
        if in_w <= 0.0 {
            continue;
        }
        let frame = frame_of(st);
        let cover: Vec<f32> = (0..w * h).map(|i| if inside(shape.v[i]) { (in_w + 0.5 - din[i]).clamp(0.0, 1.0) } else { 0.0 }).collect();
        let colors = (0..w * h).map(|i| if cover[i] > 0.0 { paint_color(&st.paint, frame, i) } else { [0.0; 4] }).collect();
        inner.push(InsideStroke { cover, colors, common: st.common });
    }
    for (p, a) in lay.iter_mut().zip(&shape.v) {
        p[3] *= a.min(1.0);
    }
    // Outside parts lie beneath the layer; a higher stroke covers the ones below it.
    let mut outside = Vec::new();
    let mut cover = vec![0.0f32; w * h];
    for st in strokes.iter() {
        let (_, out_w) = st.widths;
        if out_w <= 0.0 {
            continue;
        }
        let frame = frame_of(st);
        let mut share = vec![0.0f32; w * h];
        for (i, sh) in share.iter_mut().enumerate() {
            let band = (out_w + 0.5 - dout[i]).clamp(0.0, 1.0);
            let k = if inside(shape.v[i]) {
                // Beneath the layer the stroke shows only through the part of the pixel the shape
                // doesn't cover, against what the layer covers on top.
                let c = lay[i][3].clamp(0.0, 1.0);
                if c >= 1.0 { 1.0 } else { ((1.0 - shape.v[i].clamp(0.0, 1.0)) / (1.0 - c)).clamp(0.0, 1.0) }
            } else {
                band
            };
            *sh = k * st.common.opacity * (1.0 - cover[i]);
            cover[i] += *sh;
        }
        let colors = (0..w * h).map(|i| if share[i] > 0.0 { paint_color(&st.paint, frame, i) } else { [0.0; 4] }).collect();
        outside.push(OutsideStroke { share, colors, blend: st.common.blend });
    }
    let shape = if inner.is_empty() { Vec::new() } else { shape.v };
    Drawn { left, top, w, h, fill, exterior, strokes: outside, lay, inner, shape }
}

/// The shape's pixel bounds in document coordinates (left, top, right, bottom); the whole region
/// when it is empty.
fn shape_bounds(shape: &Map, left: i64, top: i64) -> [f32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..shape.h {
        for x in 0..shape.w {
            if shape.v[y * shape.w + x] > INSIDE_EPS {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x0 == usize::MAX {
        return [left as f32, top as f32, (left + shape.w as i64) as f32, (top + shape.h as i64) as f32];
    }
    let (x0, y0, x1, y1) = (x0 as i64, y0 as i64, x1 as i64, y1 as i64);
    [(left + x0) as f32, (top + y0) as f32, (left + x1) as f32, (top + y1) as f32]
}

fn mix_premul(a: Px, b: Px, k: f32) -> Px {
    let alpha = a[3] + (b[3] - a[3]) * k;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let c = |i: usize| (a[i] * a[3] + (b[i] * b[3] - a[i] * a[3]) * k) / alpha;
    [c(0), c(1), c(2), alpha]
}

impl Drawn {
    /// Draws document row `y` of the layer and its effects onto `row`: the exterior effects in
    /// their own modes, the outside strokes beneath the layer, the layer in `mode`, and the
    /// layer's opacity over all of it.
    pub(super) fn row(&self, y: usize, row: &mut [Px], mode: BlendMode, opacity: f32) {
        let y = y as i64;
        if y < self.top || y >= self.top + self.h as i64 {
            return;
        }
        let r = (y - self.top) as usize;
        let mode = if mode == BlendMode::PassThrough { BlendMode::Normal } else { mode };
        for x in 0..self.w {
            let column = self.left + x as i64;
            if column < 0 {
                continue;
            }
            let Some(target) = row.get_mut(column as usize) else { break };
            let i = r * self.w + x;
            let before = *target;
            let mut work = before;
            for e in &self.exterior {
                let a = e.map[i] * e.common.opacity;
                if a > 0.0 {
                    work = composite(e.common.blend, work, [e.color[0], e.color[1], e.color[2], a], 1.0);
                }
            }
            if !self.strokes.is_empty() {
                let base = work;
                let (mut acc, mut cover) = ([0.0f32; 4], 0.0f32);
                for s in &self.strokes {
                    let share = s.share[i];
                    if share <= 0.0 {
                        continue;
                    }
                    let c = s.colors[i];
                    let b = if base[3] > 0.0 { blend_rgb(s.blend, [base[0], base[1], base[2]], [c[0], c[1], c[2]]) } else { [c[0], c[1], c[2]] };
                    // The stroke blended over the backdrop at full coverage (its own alpha kept).
                    let blended = composite(BlendMode::Normal, base, [b[0], b[1], b[2], c[3]], 1.0);
                    for k in 0..3 {
                        acc[k] += share * blended[k] * blended[3];
                    }
                    acc[3] += share * blended[3];
                    cover += share;
                }
                if cover > 0.0 {
                    let k = 1.0 - cover.min(1.0);
                    let alpha = work[3] * k + acc[3];
                    if alpha > 0.0 {
                        work = [
                            (work[0] * work[3] * k + acc[0]) / alpha,
                            (work[1] * work[3] * k + acc[1]) / alpha,
                            (work[2] * work[3] * k + acc[2]) / alpha,
                            alpha.min(1.0),
                        ];
                    }
                }
            }
            let l = self.lay[i];
            // The special eight blend at full strength a source pulled toward their neutral colour
            // below 100% Fill, as the plain path does (`composite_fill`).
            let layer = |work: Px, l: Px| {
                if self.fill > 0.0 && self.fill < 1.0 && super::fill_is_special(mode) {
                    super::composite_fill(mode, work, [l[0], l[1], l[2], (l[3] / self.fill).min(1.0)], 1.0, self.fill)
                } else {
                    composite(mode, work, l, 1.0)
                }
            };
            let stroked = self.inner.iter().any(|s| s.cover[i] > 0.0);
            if stroked {
                // An inside stroke shares the shape's part of the pixel with the layer: the layer
                // and the stroke over it (in the stroke's own mode, not the layer's: a red stroke on
                // a Multiply layer stays red) at full coverage, then mixed in by the shape's
                // coverage. Laid over the layer's own partial coverage instead, its anti-aliased
                // edge let the layer through (fx-stroke-gradient-inside-radial: 32 levels).
                let a = self.shape[i].min(1.0);
                let mut x = layer(work, [l[0], l[1], l[2], (l[3] / a.max(1e-6)).min(1.0)]);
                for s in &self.inner {
                    let k = s.cover[i] * s.common.opacity;
                    if k > 0.0 {
                        let c = s.colors[i];
                        x = composite(s.common.blend, x, [c[0], c[1], c[2], c[3] * k], 1.0);
                    }
                }
                work = mix_premul(work, x, a);
            } else if l[3] > 0.0 {
                work = layer(work, l);
            }
            *target = if opacity >= 1.0 { work } else { mix_premul(before, work, opacity.max(0.0)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The running-sum tent equals the direct convolution, for whole and fractional widths.
    #[test]
    fn the_tent_by_running_sums_matches_the_direct_one() {
        let base = Map { w: 23, h: 17, v: (0..23 * 17).map(|i| if (i * 7919) % 13 < 5 { 1.0 } else { 0.0 }).collect() };
        for w in [1.0, 2.0, 2.5, 3.7, 9.0, 30.0] {
            let (mut fast, mut direct) = (base.clone(), base.clone());
            tent(&mut fast, w);
            tent_direct(&mut direct, w);
            for (a, b) in fast.v.iter().zip(&direct.v) {
                assert!((a - b).abs() < 1e-5, "width {w}: {a} vs {b}");
            }
        }
    }

    /// A 4 × 4 opaque square in a 20 × 20 region with a black drop shadow (distance 3 at 90°, no
    /// blur): the shadow lies 3 px below the square, Multiply at 75%, and not under it.
    #[test]
    fn a_hard_drop_shadow_falls_below() {
        let fx = Effects {
            items: vec![Effect::DropShadow(Shadow {
                common: Common { blend: BlendMode::Multiply, opacity: 0.75 },
                color: [0.0; 3],
                angle: 90.0,
                global: false,
                distance: 3.0,
                spread: 0.0,
                size: 0.0,
                contour: None,
                noise: 0.0,
                knocks_out: true,
            })],
            undrawn: Vec::new(),
        };
        let (w, h) = (20, 20);
        let content: Vec<Px> =
            (0..w * h).map(|i| if (8..12).contains(&(i % w)) && (8..12).contains(&(i / w)) { [1.0, 0.0, 0.0, 1.0] } else { [0.0; 4] }).collect();
        let drawn = draw(&fx, content, w, h, 0, 0, 1.0, 120.0);
        let mut row = vec![[1.0, 1.0, 1.0, 1.0]; w];
        drawn.row(14, &mut row, BlendMode::Normal, 1.0);
        assert!((row[9][0] - 0.25).abs() < 0.01, "{:?}", row[9]);
        assert_eq!(row[3], [1.0, 1.0, 1.0, 1.0]);
        let mut row = vec![[1.0, 1.0, 1.0, 1.0]; w];
        drawn.row(9, &mut row, BlendMode::Normal, 1.0);
        assert_eq!(row[9], [1.0, 0.0, 0.0, 1.0]);
    }
}
