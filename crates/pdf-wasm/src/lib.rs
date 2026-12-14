//! WebAssembly bindings for `open-formats-pdf`: a page's vector art as JSON. `packages/pdf` gives
//! it types.
//!
//! The JSON is written straight into a string, each path's geometry once (SVG path data): a
//! plate's 100,000 paths took 16 s through `serde_json::Value`s with the geometry twice.

use std::fmt::Write as _;

use open_formats_pdf::{Color, PdfFile, Segment, flatten};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct PdfDocument {
    file: PdfFile,
}

/// A number rounded to a thousandth of a point, written short (no trailing zeros).
fn num(out: &mut String, v: f64) {
    let r = (v * 1000.0).round() / 1000.0;
    if !r.is_finite() {
        out.push('0');
    } else if r == r.trunc() && r.abs() < 1e15 {
        let _ = write!(out, "{}", r as i64);
    } else {
        let _ = write!(out, "{r}");
    }
}

fn string(out: &mut String, s: &str) {
    out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()));
}

fn list<T>(out: &mut String, items: &[T], mut each: impl FnMut(&mut String, &T)) {
    out.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        each(out, item);
    }
    out.push(']');
}

fn color(out: &mut String, c: &Color) {
    out.push_str("{\"space\":");
    string(out, &c.space);
    out.push_str(",\"names\":");
    list(out, &c.names, |o, n| string(o, n));
    out.push_str(",\"components\":");
    list(out, &c.components, |o, v| num(o, f64::from(*v)));
    out.push_str(",\"rgb\":");
    match c.rgb {
        Some(rgb) => list(out, &rgb, |o, v| num(o, f64::from(*v))),
        None => out.push_str("null"),
    }
    out.push_str(",\"alpha\":");
    num(out, f64::from(c.alpha));
    out.push('}');
}

/// SVG path data in page space.
fn path_data(out: &mut String, segments: &[Segment]) {
    out.push('"');
    for s in segments {
        match *s {
            Segment::Move([x, y]) | Segment::Line([x, y]) => {
                out.push(if matches!(s, Segment::Move(_)) { 'M' } else { 'L' });
                num(out, x);
                out.push(' ');
                num(out, y);
            }
            Segment::Curve(a, b, p) => {
                out.push('C');
                for (i, v) in [a[0], a[1], b[0], b[1], p[0], p[1]].into_iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    num(out, v);
                }
            }
            Segment::Close => out.push('Z'),
        }
    }
    out.push('"');
}

#[wasm_bindgen]
impl PdfDocument {
    /// Opens a PDF (an `.ai` file saved PDF compatible is one too). `cmyk_profile` (ICC) is how
    /// DeviceCMYK looks when the document names no output intent.
    pub fn open(bytes: Vec<u8>, cmyk_profile: Option<Vec<u8>>) -> Result<PdfDocument, JsError> {
        if let Some(profile) = cmyk_profile.as_deref()
            && open_formats_color::Cmyk::from_icc(profile).is_none()
        {
            return Err(JsError::new("cmykProfile is not an ICC profile of a CMYK space"));
        }
        let file = PdfFile::from_data_with(std::sync::Arc::new(bytes), cmyk_profile.as_deref()).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(PdfDocument { file })
    }

    /// The output intent's CMYK profile (ICC), when the document names one.
    pub fn output_profile(&self) -> Option<Vec<u8>> {
        self.file.output_profile.clone()
    }

    pub fn page_count(&self) -> usize {
        self.file.page_count()
    }

    /// Page `page`'s vector art as JSON; with `tolerance` above zero, curves are flattened to
    /// lines within that many points.
    pub fn geometry(&self, page: usize, tolerance: f64) -> Result<String, JsError> {
        let g = self.file.geometry(page).map_err(|e| JsError::new(&e.to_string()))?;
        let mut out = String::with_capacity(256 + g.paths.len() * 160);
        let _ = write!(out, "{{\"page\":{},\"boxes\":{{", g.page);
        for (i, (key, b)) in [("media", g.media), ("crop", g.crop), ("trim", g.trim), ("bleed", g.bleed), ("art", g.art)].into_iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{key}\":");
            list(&mut out, &b, |o, v| num(o, *v));
        }
        let _ = write!(out, "}},\"rotate\":{},\"layers\":", g.rotate);
        list(&mut out, &g.layers, |o, l| {
            o.push_str("{\"name\":");
            string(o, &l.name);
            let _ = write!(o, ",\"on\":{},\"parent\":", l.on);
            match l.parent {
                Some(p) => {
                    let _ = write!(o, "{p}");
                }
                None => o.push_str("null"),
            }
            o.push('}');
        });
        out.push_str(",\"paths\":");
        list(&mut out, &g.paths, |o, p| {
            o.push_str("{\"layers\":");
            list(o, &p.layers, |o, i| {
                let _ = write!(o, "{i}");
            });
            let _ = write!(o, ",\"visible\":{},\"d\":", p.visible);
            if tolerance > 0.0 {
                path_data(o, &flatten(&p.segments, tolerance));
            } else {
                path_data(o, &p.segments);
            }
            let _ = write!(o, ",\"closed\":{},\"fill\":", p.segments.last() == Some(&Segment::Close));
            match &p.fill {
                Some(c) => color(o, c),
                None => o.push_str("null"),
            }
            let _ = write!(o, ",\"fillRule\":\"{}\",\"stroke\":", if p.even_odd { "evenodd" } else { "nonzero" });
            match &p.stroke {
                Some(s) => {
                    o.push_str("{\"color\":");
                    color(o, &s.color);
                    o.push_str(",\"width\":");
                    num(o, s.width);
                    o.push_str(",\"dash\":");
                    list(o, &s.dash, |o, v| num(o, *v));
                    o.push_str(",\"dashPhase\":");
                    num(o, s.dash_phase);
                    let cap = ["butt", "round", "square"].get(s.cap as usize).copied().unwrap_or("butt");
                    let join = ["miter", "round", "bevel"].get(s.join as usize).copied().unwrap_or("miter");
                    let _ = write!(o, ",\"cap\":\"{cap}\",\"join\":\"{join}\",\"miterLimit\":");
                    num(o, s.miter_limit);
                    o.push('}');
                }
                None => o.push_str("null"),
            }
            o.push('}');
        });
        let _ = write!(out, ",\"images\":{},\"warnings\":", g.images);
        list(&mut out, &g.warnings, |o, w| string(o, w));
        out.push('}');
        Ok(out)
    }
}
