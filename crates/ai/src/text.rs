//! Where text sits and how it looks: the text document's frames, layouts and styles.
//!
//! A text frame in the artwork is only a stub naming its story (`/StoryIndex`). The story's
//! characters, styles and layout are in the document's text data (`%AI11_BeginTextDocument`,
//! ASCII85 of nested dictionaries with numbers for keys). What is read here follows vectorcraft's
//! reader of the same data (storytold/vectorcraft `crates/eps/src/import/ate.rs`, MIT or
//! Apache-2.0), which checked each key against the page's own type in more than a thousand text
//! objects:
//!
//! - The document: `/0 /1 /0` the fonts (each `/0 /0 /0` a name), `/0 /8 /0` the frames, `/1 /1` the
//!   stories, `/1 /2` and `/1 /3` the default character and paragraph styles.
//! - A frame: `/0 /2 /0` its kind (0 point, 1 area, 2 on a path); point type's matrix in `/0 /2 /2`;
//!   area and path type's outline in `/0 /1 /0`, cubic segments of four points each.
//! - A story: `/0 /0` its characters (`\r` ends a paragraph, `\x03` a line), `/1 /0` its frames (each
//!   `/0` an index into the document's), `/0 /5` its paragraph runs and `/0 /6` its character runs
//!   (each `/1` a length, `/0 /0 /5` or `/0 /0 /6` the attributes). Its layout, when kept, is a node
//!   `F` in `/1 /2`: the anchor at `/0 /0`, each line a node `L` with its offset at `/0 /0` and a
//!   segment `S` whose `/0 /0` adds to it.
//! - Character attributes: `0` font (an index), `1` size, `4` auto leading and `5` leading, `8`
//!   tracking, `53` fill and `56` whether it fills.
//!
//! Layouts and frames are in the units of Illustrator's canvas: 16383 points a side, y down, its
//! centre (8191.5) the centre of the file's `%AI3_TemplateBox`. A canvas point (x, y) is the
//! artwork's (x − 8191.5 + cx, 8191.5 + cy − y).

use crate::color::Cmyk;
use crate::program::Val;

/// The centre of Illustrator's canvas, in the units of its text document.
pub const CANVAS_CENTRE: f64 = 8191.5;

/// Where a frame puts its story.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    /// Point type.
    Point,
    /// Area type, flowed inside `outline` (in the artwork's coordinates).
    Area { outline: Vec<[f64; 8]> },
    /// Type on `outline`, from `start` to `end` (a segment index and the place in that segment).
    OnPath { outline: Vec<[f64; 8]>, start: f64, end: f64 },
}

/// A run of characters in one style.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub font: Option<String>,
    /// In points, before the frame's matrix scales it.
    pub size: f64,
    /// `None` for auto leading.
    pub leading: Option<f64>,
    /// In thousandths of an em.
    pub tracking: f64,
    /// RGB, 0 to 1 (CMYK and grey converted plainly), or `None` when it is not filled.
    pub fill: Option<[f32; 3]>,
}

/// A story's place and look.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub frame: Frame,
    /// Takes the layout's coordinates (x along the line, y down, the anchor at the origin) into the
    /// artwork's (y up): a point (x, y) lands at (m0 x + m2 y + m4, m1 x + m3 y + m5). For area and
    /// path type it is the identity on the canvas.
    pub matrix: [f64; 6],
    /// Where the first line starts, in the artwork's coordinates.
    pub anchor: [f64; 2],
    /// Each laid-out line's characters and where it starts, in the artwork's coordinates (empty when
    /// the file keeps no layout).
    pub lines: Vec<(String, [f64; 2])>,
    pub runs: Vec<Run>,
    /// The first paragraph's alignment: 0 left, 1 right, 2 centre, then the justified ones.
    pub justify: u8,
}

impl Layout {
    /// The turn of the text's baseline in degrees, counter-clockwise in the artwork.
    pub fn turn(&self) -> f64 {
        let [a, b, ..] = self.matrix;
        b.atan2(a).to_degrees()
    }

    /// The scale the frame's matrix gives the type (1 when it only turns it).
    pub fn scale(&self) -> f64 {
        let [a, b, c, d, ..] = self.matrix;
        (a * d - b * c).abs().sqrt()
    }
}

fn num(v: Option<&Val>) -> Option<f64> {
    match v? {
        Val::Num(n) if n.is_finite() => Some(*n),
        _ => None,
    }
}

fn nums(v: Option<&Val>) -> Option<Vec<f64>> {
    match v? {
        Val::List(items) => items.iter().map(|i| num(Some(i))).collect(),
        _ => None,
    }
}

fn list(v: Option<&Val>) -> &[Val] {
    match v {
        Some(Val::List(items)) => items,
        _ => &[],
    }
}

/// A string of the text data: UTF-16 behind a byte order mark, else one byte a character.
fn string(v: Option<&Val>) -> Option<String> {
    let Val::Str(bytes) = v? else { return None };
    Some(match bytes.strip_prefix(&[0xfe, 0xff]) {
        Some(rest) => String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|p| u16::from_be_bytes(*p)).collect::<Vec<_>>()),
        None => bytes.iter().map(|&b| char::from(b)).collect(),
    })
}

fn is_node(v: &Val, name: &str) -> bool {
    matches!(v.get("99"), Some(Val::Word(w)) if w.trim_start_matches('/') == name)
}

fn find_nodes<'a>(v: &'a Val, name: &str, out: &mut Vec<&'a Val>) {
    match v {
        Val::Dict(entries) => {
            if is_node(v, name) {
                out.push(v);
            }
            for (_, x) in entries {
                find_nodes(x, name, out);
            }
        }
        Val::List(items) => items.iter().for_each(|x| find_nodes(x, name, out)),
        _ => {}
    }
}

/// A colour of the text data: kind 0 grey (`[alpha, level]`, 1 white), 1 RGB, 2 CMYK.
fn paint(p: Option<&Val>, cmyk: &Cmyk) -> Option<[f32; 3]> {
    let p = p?.get("0")?;
    let v = nums(p.get("1"))?;
    let unit = |i: usize| v.get(i).map(|c| c.clamp(0.0, 1.0) as f32);
    match num(p.get("0"))? as i64 {
        0 => {
            let g = unit(1)?;
            Some([g, g, g])
        }
        1 => Some([unit(1)?, unit(2)?, unit(3)?]),
        2 => Some(cmyk.rgb([unit(1)?, unit(2)?, unit(3)?, unit(4)?])),
        _ => None,
    }
}

/// The layouts of the stories of `document` (the text data's top-level dictionary), by story index,
/// with `template` the centre of the file's template box.
pub(crate) fn layouts(document: &Val, template: [f64; 2], cmyk: &Cmyk) -> Vec<Option<Layout>> {
    let to_art = |x: f64, y: f64| [x - CANVAS_CENTRE + template[0], CANVAS_CENTRE + template[1] - y];
    let fonts: Vec<String> = list(document.get("0").and_then(|v| v.get("1")).and_then(|v| v.get("0")))
        .iter()
        .map(|f| string(f.get("0").and_then(|f| f.get("0")).and_then(|f| f.get("0"))).unwrap_or_default())
        .collect();
    let frames = list(document.get("0").and_then(|v| v.get("8")).and_then(|v| v.get("0")));
    let Some(main) = document.get("1") else { return Vec::new() };
    let defaults = main.get("2");
    let para_defaults = main.get("3");
    let art_outline = |segments: Vec<[f64; 8]>| -> Vec<[f64; 8]> {
        segments
            .into_iter()
            .map(|s| {
                let mut out = [0.0; 8];
                for k in 0..4 {
                    let [x, y] = to_art(s[2 * k], s[2 * k + 1]);
                    out[2 * k] = x;
                    out[2 * k + 1] = y;
                }
                out
            })
            .collect()
    };
    // A frame: its kind, and point type's matrix on the canvas.
    let frame = |i: usize| -> Option<(Frame, [f64; 6])> {
        let f = frames.get(i)?.get("0")?;
        let carries = f.get("2")?;
        let segments = || -> Option<Vec<[f64; 8]>> {
            let n = nums(f.get("1").and_then(|v| v.get("0")))?;
            let (chunks, rest) = n.as_chunks::<8>();
            (rest.is_empty() && !chunks.is_empty()).then(|| chunks.to_vec())
        };
        let identity = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        match num(carries.get("0")).unwrap_or(0.0) as i64 {
            // An unturned frame leaves its matrix out (text-30: Plain, Scaled, Centred).
            0 => Some((Frame::Point, nums(carries.get("2")).and_then(|m| m.try_into().ok()).unwrap_or(identity))),
            1 => Some((Frame::Area { outline: art_outline(segments()?) }, identity)),
            2 => {
                let range = nums(carries.get("6")).unwrap_or_default();
                let outline = segments()?;
                let n = outline.len() as f64;
                let start = range.first().copied().unwrap_or(0.0).clamp(0.0, n);
                let end = range.get(1).copied().unwrap_or(n).clamp(start, n);
                Some((Frame::OnPath { outline: art_outline(outline), start, end }, identity))
            }
            _ => None,
        }
    };
    let style = |s: Option<&Val>, text: String| -> Run {
        let pick = |k: &str| s.and_then(|s| s.get(k)).or_else(|| defaults.and_then(|d| d.get(k)));
        let on = |k: &str| !matches!(pick(k), Some(Val::Word(w)) if w == "false");
        Run {
            text,
            font: num(pick("0")).and_then(|i| fonts.get(i as usize)).filter(|f| !f.is_empty()).cloned(),
            size: num(pick("1")).filter(|v| *v > 0.0 && *v < 1e5).unwrap_or(12.0),
            leading: if on("4") { None } else { num(pick("5")).filter(|v| *v > 0.0) },
            tracking: num(pick("8")).unwrap_or(0.0),
            fill: if on("56") { Some(paint(pick("53"), cmyk).unwrap_or([0.0, 0.0, 0.0])) } else { None },
        }
    };
    list(main.get("1"))
        .iter()
        .map(|s| {
            let text = string(s.get("0")?.get("0"))?;
            let view = s.get("1")?;
            let first = list(view.get("0")).first().and_then(|f| num(f.get("0")))? as usize;
            let (kind, m) = frame(first)?;
            // The layout: the anchor, and where each line starts from it.
            let (mut anchor, mut offsets) = ((0.0, 0.0), Vec::new());
            let mut found = Vec::new();
            if let Some(layout) = view.get("2") {
                find_nodes(layout, "F", &mut found);
            }
            if let Some(f) = found.first() {
                if let Some([x, y, ..]) = nums(f.get("0").and_then(|a| a.get("0"))).as_deref() {
                    anchor = (*x, *y);
                }
                let mut lines = Vec::new();
                find_nodes(f, "L", &mut lines);
                for l in lines {
                    let off = nums(l.get("0").and_then(|o| o.get("0"))).unwrap_or_else(|| vec![0.0, 0.0]);
                    let Some(seg) = list(l.get("6")).iter().find(|c| is_node(c, "S")) else { continue };
                    let so = nums(seg.get("0").and_then(|o| o.get("0"))).unwrap_or_else(|| vec![0.0, 0.0]);
                    if let (Some(ox), Some(oy), Some(sx)) = (off.first(), off.get(1), so.first()) {
                        offsets.push((ox + sx, *oy));
                    }
                }
            }
            let [a, b, c, d, e, f] = m;
            let canvas = |x: f64, y: f64| (a * x + c * y + e, b * x + d * y + f);
            let place = |x: f64, y: f64| {
                let (cx, cy) = canvas(x, y);
                to_art(cx, cy)
            };
            let words: Vec<&str> = text.split(['\r', '\x03']).collect();
            // Each line's words when the story breaks into as many lines as are laid out (point type);
            // area type wraps lines the text data does not mark, so its lines carry no words here.
            let named = words.len() == offsets.len();
            let lines = offsets
                .iter()
                .enumerate()
                .map(|(i, (lx, ly))| (if named { words[i].to_string() } else { String::new() }, place(anchor.0 + lx, anchor.1 + ly)))
                .collect();
            // Canvas to the artwork flips y and moves the origin; composed with the frame's matrix.
            let matrix = [a, -b, c, -d, e - CANVAS_CENTRE + template[0], CANVAS_CENTRE + template[1] - f];
            let chars: Vec<char> = text.chars().collect();
            let mut runs = Vec::new();
            let mut at = 0usize;
            let character_runs = list(s.get("0")?.get("6").and_then(|p| p.get("0")));
            for run in character_runs {
                let n = num(run.get("1")).unwrap_or(0.0).max(0.0) as usize;
                let to = at.saturating_add(n).min(chars.len());
                let piece: String = chars.get(at..to).unwrap_or_default().iter().collect();
                at = to;
                runs.push(style(run.get("0").and_then(|r| r.get("0")).and_then(|r| r.get("6")), piece));
            }
            if runs.is_empty() {
                runs.push(style(None, text.clone()));
            }
            let first_para =
                list(s.get("0")?.get("5").and_then(|p| p.get("0"))).first().and_then(|r| r.get("0")).and_then(|r| r.get("0")).and_then(|r| r.get("5"));
            let justify = num(first_para.and_then(|p| p.get("0")).or_else(|| para_defaults.and_then(|p| p.get("0")))).map_or(0, |v| v.clamp(0.0, 6.0) as u8);
            Some(Layout { frame: kind, matrix, anchor: place(anchor.0, anchor.1), lines, runs, justify })
        })
        .collect()
}
