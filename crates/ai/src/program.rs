//! The structure of Illustrator's editing program: artboards, layers, groups, paths and text
//! frames. Every reading is checked against what Illustrator's own scripting reports of the same file.
//!
//! The artwork runs from `%%EndSetup` to `%%PageTrailer`. It is a PostScript-like program of
//! operands then an operator per line; comment lines starting `%_` hold dictionaries (an object's
//! name follows it as `%_/XMLUID : (name) ; (AI10_ArtUID)`), and other `%` lines are structure
//! comments. Operators the reader does not know are skipped with their operands.

use crate::color::Cmyk;

/// The document as the editing data describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub artboards: Vec<Artboard>,
    /// `%AI3_Cropmarks`: the artboard that was active when the file was saved, as left, bottom,
    /// right, top in the artwork's own coordinates (16BST - T1 2 Bed: -1364 -392 2200 2778, the
    /// size of its PDF page).
    pub cropmarks: Option<[f32; 4]>,
    /// Bottom first, as the program lists them (Illustrator's Layers panel shows the last first).
    pub layers: Vec<Layer>,
    /// The document's pattern swatches, in the order the setup defines them.
    pub patterns: Vec<Pattern>,
    /// The document's gradient swatches, in the order the setup defines them.
    pub gradients: Vec<Gradient>,
}

/// A gradient swatch (`%AI5_BeginGradient: (name)` … `%AI5_EndGradient`): `(name) type count Bd`
/// (type 0 linear, 1 radial), a stop per `… Bs` line, `BD`. After vectorcraft's
/// `crates/eps/src/import/ai/paint.rs` (storytold, MIT OR Apache-2.0), checked against
/// Illustrator's scripting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gradient {
    pub name: String,
    pub radial: bool,
    /// In order along the ramp.
    pub stops: Vec<GradientStop>,
}

/// A gradient's stop: `colour… style [opacity 6] midpoint ramp Bs`. Style 0 is grey, 1 CMYK, 2 RGB
/// after its CMYK, 3 and 4 a named colour.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GradientStop {
    /// Where it sits along the ramp, 0 to 1.
    pub offset: f32,
    /// Where between this stop and the next the colours are mixed half and half, 0 to 1 of the
    /// way (Illustrator keeps it within 0.13 and 0.87).
    pub midpoint: f32,
    pub ink: Ink,
    pub opacity: f32,
}

/// A gradient used as a fill or stroke (`Bb` … `Bg` … `BB` around the path's painting).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GradientPaint {
    /// The swatch in `Document::gradients`.
    pub name: String,
    pub radial: bool,
    /// Takes the gradient's unit space into the artwork's: (0, 0) is where the ramp starts and
    /// (1, 0) where it ends; colours stay the same along the unit y axis. A radial gradient's unit
    /// circle is its outer ring. A point (x, y) lands at (a x + c y + tx, b x + d y + ty).
    pub matrix: [f32; 6],
    /// A radial gradient's highlight, where its first stop sits, when it is off the centre.
    pub focal: Option<[f32; 2]>,
}

/// A pattern swatch (`%AI3_BeginPattern: (name)` … `%AI3_EndPattern`): its tile and the artwork
/// in it, which the setup stores as comment lines (`%_` before each). A tile can hold a raster:
/// A plan set's timber floors are a 2048 × 2048 picture, its source file named in `Image::path`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pattern {
    pub name: String,
    /// The tile: left, bottom, right, top in the pattern's own coordinates (y up); it repeats at
    /// its width and height.
    pub bounds: [f32; 4],
    /// The tile's artwork, bottom first, in the pattern's own coordinates.
    pub items: Vec<Item>,
}

/// A pattern used as a fill or stroke: `(name) x y sx sy angle reflect reflectAngle shear
/// shearAxis [a b c d tx ty] p` (`P` for a stroke). The matrix takes the pattern's own
/// coordinates into the artwork's: a tile point (x, y) repeats at (a x + c y + tx, b x + d y + ty)
/// plus whole tiles. The numbers before it are Illustrator's own record of the same moves.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatternPaint {
    pub name: String,
    pub matrix: [f32; 6],
    /// x, y, scale x, scale y, angle, reflect, reflect angle, shear, shear axis, as stored.
    pub params: Vec<f32>,
}

/// How a stroke is drawn: `J` cap (0 butt, 1 round, 2 projecting), `j` join (0 miter, 1 round, 2
/// bevel), `M` miter limit, and `[dash …] offset d` (empty for a solid line).
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    pub cap: u8,
    pub join: u8,
    pub miter: f32,
    pub dash: Vec<f32>,
    pub dash_offset: f32,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        StrokeStyle { cap: 0, join: 0, miter: 10.0, dash: Vec::new(), dash_offset: 0.0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Artboard {
    pub name: String,
    /// Left, top, right, bottom in Illustrator's document coordinates (y up), as scripting's
    /// `artboardRect` gives them.
    pub rect: [f32; 4],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layer {
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub printing: bool,
    /// The layer's highlight colour, 0 to 255.
    pub color: [u8; 3],
    /// Bottom first.
    pub items: Vec<Item>,
    /// The art style on the layer's appearance (`3 (style) XW` before `LB`) when it holds live
    /// effects, and those effects.
    pub style: Option<String>,
    pub effects: Vec<Effect>,
}

/// A live effect in an art style (`%AI9_BeginArtStyles`): a `/BasicFilter` that is not one of the
/// appearance's own fill, stroke and blend parts. A plan set's Assets and Walls layers carry `Adobe Outer
/// Glow` (title Outer Glow, plug-in `DropShadow.aip`): `opac` 0.3, `blur` 2 (points), `blnd` 1
/// (Multiply), colour `sclr` black.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effect {
    /// The filter's name (`Adobe Outer Glow`, `Adobe Drop Shadow`, `Adobe Stroke Offset`…).
    pub filter: String,
    /// What Illustrator's Appearance panel calls it (`Outer Glow`).
    pub title: String,
    /// Its numbers and switches by key, as stored: `opac`, `blur`, `blnd`, `horz`, `vert`…
    pub params: Vec<(String, f64)>,
    /// Its colours by key (`sclr`), RGB 0 to 1.
    pub colors: Vec<(String, [f32; 3])>,
}

impl Effect {
    pub fn param(&self, key: &str) -> Option<f64> {
        self.params.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
    }

    /// The `blnd` parameter as a blend mode's name, in Illustrator's order (0 normal, 1 multiply…).
    pub fn blend(&self) -> Option<&'static str> {
        const MODES: [&str; 16] = [
            "normal",
            "multiply",
            "screen",
            "overlay",
            "soft-light",
            "hard-light",
            "color-dodge",
            "color-burn",
            "darken",
            "lighten",
            "difference",
            "exclusion",
            "hue",
            "saturation",
            "color",
            "luminosity",
        ];
        self.param("blnd").and_then(|v| MODES.get(v as usize).copied())
    }
}

/// The art styles that hold live effects, by name: from `%AI9_BeginArtStyles` to its end, each
/// `/KnownStyle :` with `(name) /Name ,`, its filters as `/BasicFilter :` then `(filter) a b /Filter ,`
/// and, for a plug-in effect, `(title) /Title ,` and a dictionary of `value /Real (key) ,` (also
/// `/Int`, `/Bool`) and colours (`… r g b Xa`, then `/Def ;` and `(key) ,`).
fn art_styles(data: &[u8], setup_end: usize) -> Vec<(String, Vec<Effect>)> {
    const PARTS: [&str; 6] = ["Stroke Style Filter", "Fill Style Filter", "Conduit Filter", "Blend Style Filter", "Chain Style Filter", "Stack Style Filter"];
    let find = |needle: &[u8], from: usize| data[from..setup_end].windows(needle.len()).position(|w| w == needle).map(|i| from + i);
    let Some(start) = find(b"%AI9_BeginArtStyles", 0) else { return Vec::new() };
    let end = find(b"%AI9_EndArtStyles", start).unwrap_or(setup_end);
    let text = String::from_utf8_lossy(&data[start..end]);
    let mut out = Vec::new();
    for block in text.split("/KnownStyle :").skip(1) {
        let mut name = None;
        let mut effects: Vec<Effect> = Vec::new();
        let mut current: Option<Effect> = None;
        // An effect switched off in the Appearance panel (`0 /Visible ,` after its filter line)
        // draws nothing and is left out.
        let mut shown = true;
        let mut color: Option<[f32; 3]> = None;
        for line in block.lines().map(str::trim) {
            if name.is_none()
                && let Some(n) = line.strip_suffix(") /Name ,").and_then(|l| l.strip_prefix('('))
            {
                name = Some(unescape(n));
                continue;
            }
            if let Some(filter) = line.strip_suffix(" /Filter ,").and_then(|l| l.strip_prefix('(')).and_then(|l| l.rsplit_once(')')).map(|(f, _)| f) {
                effects.extend(current.take().filter(|_| shown));
                shown = true;
                if !PARTS.contains(&filter) {
                    current = Some(Effect { filter: filter.to_string(), ..Effect::default() });
                }
                continue;
            }
            let Some(effect) = &mut current else { continue };
            if line == "0 /Visible ," && effect.params.is_empty() && effect.title.is_empty() {
                shown = false;
            } else if let Some(title) = line.strip_suffix(") /Title ,").and_then(|l| l.strip_prefix('(')) {
                effect.title = unescape(title);
            } else if let Some((value, key)) = ["/Real (", "/Int (", "/Bool ("].iter().find_map(|kind| line.split_once(&format!(" {kind}"))) {
                if let (Ok(v), Some(k)) = (value.trim().parse::<f64>(), key.strip_suffix(") ,")) {
                    effect.params.push((k.to_string(), v));
                }
            } else if line.ends_with(" Xa") || line.ends_with(" XA") {
                let n: Vec<f32> = line[..line.len() - 3].split_whitespace().filter_map(|t| t.parse().ok()).collect();
                if n.len() >= 3 {
                    color = Some([n[n.len() - 3], n[n.len() - 2], n[n.len() - 1]]);
                }
            } else if let Some(key) = line.strip_suffix(") ,").and_then(|l| l.strip_prefix('('))
                && let Some(c) = color.take()
            {
                effect.colors.push((key.to_string(), c));
            }
        }
        effects.extend(current.filter(|_| shown));
        if let Some(name) = name
            && !effects.is_empty()
        {
            out.push((name, effects));
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Path(Path),
    Group(Group),
    Text(TextFrame),
    /// An embedded raster image.
    Image(Image),
    /// A linked file placed in the artwork (a PSD, a PNG…), drawn from the file it names.
    Placed(Placed),
    /// A sublayer.
    Layer(Layer),
}

/// An embedded raster (`%AI5_BeginRaster` … `%AI5_EndRaster`). Its pixels are kept in the
/// program; `data` is where they sit in the bytes `read` was given.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Image {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub bits: u32,
    /// Colour channels: 1 grey, 3 RGB, 4 CMYK.
    pub channels: u32,
    /// From pixels to the artwork: column `x` and row `y` (rows run down the picture) land at
    /// `(a x + c y + tx, ty − (b x + d y))` for `[a, b, c, d, tx, ty]` (16BST plates: tiles of a plan
    /// stacked 876 rows × 0.8477 apart, inside the artboard).
    pub matrix: [f32; 6],
    pub data: std::ops::Range<usize>,
    /// The file the pixels came from, when the raster names one (`(path) 0 XG`), as pattern
    /// tiles made from a PSD do.
    pub path: Option<String>,
}

/// A linked file placed in the artwork (`%AI5_BeginPlace` … `%AI5_EndPlace`): what it names and
/// how it is placed, as the file stores them. The matrix is the one the program gives
/// (`[a b c d tx ty] left top right bottom …`): a point (x, y) of the placed file's own bounds,
/// whose y runs down as an image's rows do, lands in the artwork (y up) at (a x + c y + tx,
/// b x + d y + ty). So a placement that is neither turned nor mirrored has a negative determinant
/// (`[s 0 0 -s]`), and a mirrored one a positive determinant, turned or not (placed files checked
/// against Illustrator's scripting: plain, turned 90°, mirrored, mirrored and turned; the file stores scripting's
/// `PlacedItem.matrix` with b and c negated, the same determinant).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placed {
    pub name: String,
    /// The linked file's path as saved (usually absolute, on the machine that saved it).
    pub path: String,
    /// The path relative to the document, when Illustrator recorded one (2022 and later).
    pub relative: Option<String>,
    pub matrix: [f32; 6],
    /// The placed file's own bounds, in its own units before the matrix (y down): left, top,
    /// right, bottom.
    pub bounds: [f32; 4],
    /// The turn Illustrator accumulated on the object, in radians (`BBAccumRotation`), when
    /// recorded.
    pub rotation: Option<f32>,
    /// The small preview Illustrator saved of what it drew (`%AI26_BeginPlacedObjectPreview`):
    /// width, height, bytes per row, and where its pixels sit in the bytes `read` was given, four
    /// bytes each.
    pub preview: Option<Preview>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub row_bytes: u32,
    pub data: std::ops::Range<usize>,
}

impl Placed {
    /// Whether the placement mirrors the file: a positive determinant, since the file's y runs
    /// down and the artwork's up.
    pub fn mirrored(&self) -> bool {
        let [a, b, c, d, ..] = self.matrix;
        a * d - b * c > 0.0
    }

    /// The turn, in degrees counter-clockwise, after any mirror across the file's vertical axis
    /// (Plain 0, Turned 90; Mirrored 0, MirroredTurned 90 in `placed.jsx`).
    pub fn turn(&self) -> f32 {
        let [a, b, ..] = self.matrix;
        // The file's x axis lands along (a, b); unmirrored or mirrored first, its direction is the
        // turn (a mirror reverses x, so its axis points the other way).
        let (x, y) = if self.mirrored() { (-a, -b) } else { (a, b) };
        y.atan2(x).to_degrees().rem_euclid(360.0)
    }

    /// Left, top, right, bottom of the placed file in the artwork (y up).
    pub fn art_bounds(&self) -> [f32; 4] {
        let [a, b, c, d, tx, ty] = self.matrix;
        let [l, t, r, bo] = self.bounds;
        let corners = [[l, t], [r, t], [r, bo], [l, bo]].map(|[x, y]| [a * x + c * y + tx, b * x + d * y + ty]);
        let xs = corners.map(|p| p[0]);
        let ys = corners.map(|p| p[1]);
        let min = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
        let max = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
        [min(xs), max(ys), max(xs), min(ys)]
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub name: String,
    /// For a clip group (`q` … `W` … `Q`), the path that clips the rest; it is not drawn.
    pub clip: Option<Path>,
    /// Bottom first.
    pub items: Vec<Item>,
    /// An art style with live effects on the group (`1 (style) XW` after it), and its effects. A
    /// drawn look already shows them: it is the object as Illustrator drew it.
    pub style: Option<String>,
    pub effects: Vec<Effect>,
}

/// One drawing command of a path, in document coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Move([f32; 2]),
    Line([f32; 2]),
    /// Two control points, then the end point.
    Curve([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    pub name: String,
    pub segments: Vec<Segment>,
    /// The fill colour (RGB, 0 to 1) when the path is filled.
    pub fill: Option<[f32; 3]>,
    /// The stroke colour (RGB, 0 to 1) and width when it is stroked.
    pub stroke: Option<([f32; 3], f32)>,
    /// 0 to 1, from the `Xy` before it (`mode opacity … Xy`).
    pub opacity: f32,
    /// The pattern the fill paints with instead of its colour, when it is filled with one.
    pub fill_pattern: Option<PatternPaint>,
    /// The pattern the stroke paints with, when stroked with one.
    pub stroke_pattern: Option<PatternPaint>,
    /// Cap, join, miter limit and dash, when stroked.
    pub stroke_style: Option<StrokeStyle>,
    /// The fill rule (`XR`: 0 non-zero, 1 even-odd), which decides a compound path's holes.
    pub even_odd: bool,
    /// The fill's and stroke's colours as the file defines them (process CMYK, grey, or a named
    /// custom colour with its tint), beside the RGB in `fill` and `stroke`.
    pub fill_ink: Option<Ink>,
    pub stroke_ink: Option<Ink>,
    /// The gradient the fill paints with instead of its colour (`fill` is then its first stop).
    pub fill_gradient: Option<GradientPaint>,
    /// The gradient the stroke paints with.
    pub stroke_gradient: Option<GradientPaint>,
}

/// A colour as Illustrator's program sets it: `c m y k r g b Xa` (process, with its RGB),
/// `c m y k k`, `gray g`, or a custom colour `c m y k [r g b] (name) tint [type] Xk` (also `x`,
/// `Xx`), which is a spot colour when the swatch is one. A plan set's plates stroke their CAD linework
/// in custom colours named `AutoCAD Color 15` and so on; dielines are often `Cut`, `Crease`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ink {
    /// What it looks like, RGB 0 to 1 (a tint mixed toward white).
    pub rgb: [f32; 3],
    /// Process values, 0 to 1, when the line carries them. In an RGB document `Xa` lines carry
    /// both, the CMYK being Illustrator's conversion of the RGB rather than values chosen.
    pub cmyk: Option<[f32; 4]>,
    /// A grey level (0 black, 1 white), for `g`.
    pub gray: Option<f32>,
    /// The custom colour's name and tint (1 full strength, 0 none).
    pub spot: Option<(String, f32)>,
}

impl Ink {
    fn process(cmyk: [f32; 4], rgb: [f32; 3]) -> Self {
        Ink { rgb, cmyk: Some(cmyk), gray: None, spot: None }
    }

    fn from_cmyk(c: [f32; 4], cmyk: &Cmyk) -> Self {
        Self::process(c, cmyk.rgb(c))
    }

    /// A custom colour line, `numbers… (name) after… op`: four CMYK values and maybe three RGB,
    /// or three RGB alone (`Xx` of type 1); the name; then the tint (0 full colour, 1 none) and
    /// maybe a type.
    fn custom(line: &str, cmyk: &Cmyk) -> Option<Self> {
        let open = line.find('(')?;
        let close = open + line[open..].rfind(')')?;
        let before: Vec<f32> = line[..open].split_whitespace().filter_map(|t| t.parse().ok()).collect();
        let after: Vec<f32> = line[close + 1..].split_whitespace().filter_map(|t| t.parse().ok()).collect();
        let (cmyk, full) = match before[..] {
            [r, g, b] => (None, [r, g, b]),
            [c, m, y, k, r, g, b, ..] => (Some([c, m, y, k]), [r, g, b]),
            [c, m, y, k, ..] => (Some([c, m, y, k]), Self::from_cmyk([c, m, y, k], cmyk).rgb),
            _ => return None,
        };
        let tint = 1.0 - after.first().copied().unwrap_or(0.0).clamp(0.0, 1.0);
        Some(Ink { rgb: full.map(|v| 1.0 - (1.0 - v) * tint), cmyk, gray: None, spot: Some((unescape(&line[open + 1..close]), tint)) })
    }
}

impl Path {
    /// Left, top, right, bottom of the anchor and control points.
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let mut points = self.segments.iter().flat_map(|s| match *s {
            Segment::Move(p) | Segment::Line(p) => vec![p],
            Segment::Curve(a, b, p) => vec![a, b, p],
            Segment::Close => vec![],
        });
        let first = points.next()?;
        let (mut min, mut max) = (first, first);
        for p in points {
            min = [min[0].min(p[0]), min[1].min(p[1])];
            max = [max[0].max(p[0]), max[1].max(p[1])];
        }
        Some([min[0], max[1], max[0], min[1]])
    }

    /// Anchor points, as scripting's `pathPoints` counts them: a closing point that repeats the
    /// first is not counted again.
    pub fn anchors(&self) -> usize {
        let mut count = 0;
        let mut first = None;
        let mut last = None;
        for s in &self.segments {
            match *s {
                Segment::Move(p) => {
                    first = Some(p);
                    last = Some(p);
                    count += 1;
                }
                Segment::Line(p) | Segment::Curve(_, _, p) => {
                    last = Some(p);
                    count += 1;
                }
                Segment::Close => {}
            }
        }
        if count > 1 && first.is_some() && first == last {
            count -= 1;
        }
        count
    }
}

impl Image {
    /// Left, top, right, bottom of the placed picture.
    pub fn bounds(&self) -> [f32; 4] {
        let [a, b, c, d, tx, ty] = self.matrix;
        let (w, h) = (self.width as f32, self.height as f32);
        let xs = [tx, tx + a * w, tx + c * h, tx + a * w + c * h];
        let ys = [ty, ty - b * w, ty - d * h, ty - b * w - d * h];
        let fold = |v: &[f32; 4], f: fn(f32, f32) -> f32, start: f32| v.iter().copied().fold(start, f);
        [fold(&xs, f32::min, f32::MAX), fold(&ys, f32::max, f32::MIN), fold(&xs, f32::max, f32::MIN), fold(&ys, f32::min, f32::MAX)]
    }
}

impl Document {
    /// Left, top, right, bottom around every painted path and image in visible layers: where the
    /// drawing has something to show, which can be a small part of a large artboard.
    pub fn visible_bounds(&self) -> Option<[f32; 4]> {
        fn walk(items: &[Item], out: &mut Option<[f32; 4]>) {
            for item in items {
                let bounds = match item {
                    Item::Path(p) if p.fill.is_some() || p.stroke.is_some() => p.bounds(),
                    Item::Image(i) => Some(i.bounds()),
                    Item::Group(g) => {
                        walk(&g.items, out);
                        None
                    }
                    Item::Layer(l) if l.visible => {
                        walk(&l.items, out);
                        None
                    }
                    _ => None,
                };
                if let Some([l, t, r, b]) = bounds {
                    *out = Some(match *out {
                        Some([ol, ot, or, ob]) => [ol.min(l), ot.max(t), or.max(r), ob.min(b)],
                        None => [l, t, r, b],
                    });
                }
            }
        }
        let mut out = None;
        for layer in self.layers.iter().filter(|l| l.visible) {
            walk(&layer.items, &mut out);
        }
        out
    }
}

/// A text frame. Its words live in the document's text data, as story `story`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextFrame {
    pub name: String,
    pub story: usize,
    /// The story's words, paragraphs separated by `\r`.
    pub text: Option<String>,
    /// The path that holds area text, when it is area text.
    pub area: Option<Path>,
    /// Where the story sits and how it looks, from the text data.
    pub layout: Option<crate::text::Layout>,
}

/// Reads the structure of a decompressed editing program, with CMYK seen by the naive formula.
pub fn read(data: &[u8]) -> Document {
    read_with(data, &Cmyk::default())
}

/// Reads the structure of a decompressed editing program, with CMYK seen through `cmyk` (the
/// file's own profile: [`crate::AiFile::cmyk`]).
pub fn read_with(data: &[u8], cmyk: &Cmyk) -> Document {
    // Only the parts that hold them are read as text: a plate's program runs to 500 MB, and copies
    // of all of it would not fit beside it in WebAssembly's 4 GB.
    let find = |needle: &[u8], from: usize| data[from..].windows(needle.len()).position(|w| w == needle).map(|i| from + i);
    let head = String::from_utf8_lossy(&data[..data.len().min(1 << 16)]);
    let cropmarks = head.lines().take(200).find_map(|l| l.strip_prefix("%AI3_Cropmarks:")).and_then(|v| {
        let n: Vec<f32> = v.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        (n.len() == 4).then(|| [n[0], n[1], n[2], n[3]])
    });
    // The artboard list: from the `/Array :` that opens it to its `(ArtboardArray)` key.
    let boards = find(b"(ArtboardArray)", 0).map_or_else(Vec::new, |end| {
        let start = data[..end].windows(8).rposition(|w| w == b"/Array :").unwrap_or(0);
        artboards(&String::from_utf8_lossy(&data[start..end + "(ArtboardArray)".len()]))
    });
    let mut doc = Document { artboards: boards, cropmarks, layers: Vec::new(), patterns: Vec::new(), gradients: Vec::new() };
    let start = find(b"%%EndSetup", 0).map_or(0, |i| i + "%%EndSetup".len());
    let end = find(b"%%PageTrailer", start).unwrap_or(data.len());
    // The centre of `%AI3_TemplateBox`, the centre of Illustrator's canvas.
    let template = head.lines().take(200).find_map(|l| l.strip_prefix("%AI3_TemplateBox:")).and_then(|v| {
        let n: Vec<f64> = v.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        (n.len() == 4).then(|| [(n[0] + n[2]) / 2.0, (n[1] + n[3]) / 2.0])
    });
    doc.gradients = gradients(data, start, cmyk);
    doc.patterns = patterns(data, start, template, cmyk, &doc.gradients);
    let mut reader = Reader { styles: art_styles(data, start), cmyk: cmyk.clone(), gradients: doc.gradients.clone(), ..Reader::default() };
    walk(data, start, end, &mut reader, &mut doc, false);
    let words = stories(data);
    let layouts = match (template, text_document(data)) {
        (Some(t), Some(d)) => crate::text::layouts(&d, t, cmyk),
        _ => Vec::new(),
    };
    for layer in &mut doc.layers {
        fill_text(&mut layer.items, &words, &layouts);
    }
    doc
}

/// Walks a stretch of the program a line at a time, as bytes: binary blocks (`%%BeginData: n`,
/// then n bytes, which hold a raster's pixels; a placed file's preview) are stepped over whole.
/// With `commented`, each line's `%_` is dropped first, as in a pattern's artwork.
fn walk(data: &[u8], start: usize, end: usize, reader: &mut Reader, doc: &mut Document, commented: bool) {
    let mut at = start;
    while at < end {
        let stop = data[at..end].iter().position(|&b| b == b'\n' || b == b'\r').map_or(end, |i| at + i);
        let raw = String::from_utf8_lossy(&data[at..stop]);
        let line = if commented { raw.strip_prefix("%_").unwrap_or(&raw) } else { &raw[..] };
        let mut next = stop + 1;
        if stop + 1 < end && data[stop] == b'\r' && data[stop + 1] == b'\n' {
            next += 1;
        }
        // Art Illustrator keeps as comments (`%_` before each line: one level plate holds eight
        // units' sublayers so inside its Assets layer) can hold a placed file's preview whose
        // pixels are not commented. Read as lines, they opened groups that swallowed every later
        // layer; they are stepped over, and kept when that art is read (see `Reader::source_line`).
        let commented_preview = !commented && line.trim_end() == "%_%AI26_BeginPlacedObjectPreview";
        if line.trim_end() == "%AI26_BeginPlacedObjectPreview" || commented_preview {
            // `width height rowbytes 32 17 ` and then the pixels on the same line, rowbytes ×
            // height bytes: they may hold line breaks, so they are cut out by length.
            let mut cursor = next;
            if commented_preview && data[cursor.min(end)..end].starts_with(b"%_") {
                cursor += 2;
            }
            let mut numbers = Vec::new();
            while numbers.len() < 5 && cursor < end {
                let from = cursor;
                while cursor < end && data[cursor].is_ascii_digit() {
                    cursor += 1;
                }
                numbers.push(std::str::from_utf8(&data[from..cursor]).ok().and_then(|t| t.parse::<u32>().ok()).unwrap_or(0));
                cursor += 1;
            }
            if let [width, height, row_bytes, ..] = numbers[..] {
                let body = cursor.min(end)..cursor.saturating_add((row_bytes as usize).saturating_mul(height as usize)).min(end);
                if !commented_preview || reader.source.is_some() {
                    reader.preview(Preview { width, height, row_bytes, data: body.clone() });
                }
                next = body.end;
            }
            at = next;
            continue;
        }
        if let Some(n) = line.strip_prefix("%%BeginData:").and_then(|n| n.trim().parse::<usize>().ok()) {
            // The block opens with the operator's own line (`XI`), then the pixels.
            // A count past the end (or past usize) runs to the end: it never wraps backwards.
            let body = next.min(end)..next.saturating_add(n).min(end);
            let pixels = data[body.clone()].iter().position(|&b| b == b'\n').map_or(body.start, |i| body.start + i + 1);
            reader.raster_data(pixels..body.end);
            next = body.end;
        } else if let Some(n) = line.strip_prefix("%_%%BeginData:").filter(|_| !commented).and_then(|n| n.trim().parse::<usize>().ok()) {
            // A commented raster's data, stepped over (its layout there is not known; none of
            // the plan set's commented copies holds one).
            next = next.saturating_add(n).min(end);
        } else {
            reader.line(line, doc);
        }
        at = next;
    }
}

/// The pattern swatches the setup defines before `setup_end`: `%AI3_BeginPattern: (name)`, a line
/// `(name) left bottom right top`, then the tile's artwork as comment lines, to
/// `%AI3_EndPattern`.
/// The gradient swatches the setup defines. Their stops are on comment lines (`%_… Bs`), each
/// after a line Illustrator's older readers take (`… %_BS`); stops listed from the ramp's end are
/// put back in order.
fn gradients(data: &[u8], setup_end: usize, cmyk: &Cmyk) -> Vec<Gradient> {
    let find = |needle: &[u8], from: usize| data[from..setup_end].windows(needle.len()).position(|w| w == needle).map(|i| from + i);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(begin) = find(b"%AI5_BeginGradient:", at) {
        let Some(stop) = find(b"%AI5_EndGradient", begin) else { break };
        at = stop + 1;
        let mut gradient: Option<Gradient> = None;
        for line in String::from_utf8_lossy(&data[begin..stop]).lines() {
            let line = line.trim_end();
            if let Some(rest) = line.strip_suffix(" Bd")
                && let Some((name, numbers)) = rest.strip_prefix('(').and_then(|r| r.rsplit_once(')'))
            {
                let radial = numbers.split_whitespace().next() == Some("1");
                gradient = Some(Gradient { name: unescape(name), radial, stops: Vec::new() });
            } else if let Some(stop) = line.strip_prefix("%_").and_then(|l| l.strip_suffix(" Bs"))
                && let Some(g) = &mut gradient
                && let Some(s) = gradient_stop(stop, cmyk)
            {
                g.stops.push(s);
            }
        }
        if let Some(mut g) = gradient.filter(|g| !g.stops.is_empty()) {
            if g.stops.first().zip(g.stops.last()).is_some_and(|(first, last)| first.offset > last.offset) {
                g.stops.reverse();
            }
            g.stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
            out.push(g);
        }
    }
    out
}

/// A stop's operands: `colour… style [opacity 6] midpoint ramp`.
fn gradient_stop(line: &str, cmyk: &Cmyk) -> Option<GradientStop> {
    // A named colour's name may hold spaces: the numbers after it are read apart.
    let (colour, numbers) = match line.rfind(')') {
        Some(close) => (&line[..=close], &line[close + 1..]),
        None => ("", line),
    };
    let mut n: Vec<f32> = numbers.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    let ramp = n.pop()?;
    let midpoint = n.pop()?;
    let opacity = if n.len() >= 3 && n[n.len() - 1] == 6.0 {
        n.pop();
        n.pop()?
    } else {
        1.0
    };
    let style = n.pop()? as i64;
    let unit = |v: f32| v.clamp(0.0, 1.0);
    let tail = |k: usize| n.get(n.len().checked_sub(k)?..);
    let ink = match style {
        0 => {
            // A grey stop is its level, as `g`'s operand: 1 white (10 % black is stored as 0.9).
            let level = unit(*n.last()?);
            Ink { rgb: [level; 3], gray: Some(level), ..Ink::default() }
        }
        1 => {
            let [c, m, y, k] = tail(4)? else { return None };
            Ink::from_cmyk([unit(*c), unit(*m), unit(*y), unit(*k)], cmyk)
        }
        2 => {
            let ([c, m, y, k], [r, g, b]) = (tail(7)?.first_chunk::<4>()?, tail(3)?.first_chunk::<3>()?);
            Ink::process([*c, *m, *y, *k], [unit(*r), unit(*g), unit(*b)])
        }
        // A named colour: `c m y k [r g b] (name) tint`.
        _ => Ink::custom(&format!("{colour} {}", n.iter().map(f32::to_string).collect::<Vec<_>>().join(" ")), cmyk)?,
    };
    Some(GradientStop { offset: unit(ramp / 100.0), midpoint: (midpoint / 100.0).clamp(0.13, 0.87), ink, opacity: unit(opacity) })
}

fn patterns(data: &[u8], setup_end: usize, template: Option<[f64; 2]>, cmyk: &Cmyk, gradients: &[Gradient]) -> Vec<Pattern> {
    let find = |needle: &[u8], from: usize| data[from..setup_end].windows(needle.len()).position(|w| w == needle).map(|i| from + i);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(begin) = find(b"%AI3_BeginPattern:", at) {
        let Some(stop) = find(b"%AI3_EndPattern", begin) else { break };
        at = stop + 1;
        // The header line after the marker: `(name) left bottom right top`.
        let Some(header_start) = data[begin..stop].iter().position(|&b| b == b'\n' || b == b'\r').map(|i| begin + i + 1) else { continue };
        let header_start = if data.get(header_start) == Some(&b'\n') { header_start + 1 } else { header_start };
        let header_end = data[header_start..stop].iter().position(|&b| b == b'\n' || b == b'\r').map_or(stop, |i| header_start + i);
        let header = String::from_utf8_lossy(&data[header_start..header_end]);
        let Some((name, numbers)) = header.strip_prefix('(').and_then(|h| h.rsplit_once(')')) else { continue };
        let n: Vec<f32> = numbers.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        if n.len() < 4 {
            continue;
        }
        let mut reader = Reader { cmyk: cmyk.clone(), gradients: gradients.to_vec(), ..Reader::default() };
        reader.layers.push(Layer { visible: true, ..Layer::default() });
        let mut scratch = Document::default();
        walk(data, header_end, stop, &mut reader, &mut scratch, true);
        while !reader.groups.is_empty() {
            if let Some(group) = reader.groups.pop() {
                reader.push(Item::Group(group));
            }
        }
        let mut items = reader.layers.pop().map(|l| l.items).unwrap_or_default();
        match template {
            Some(centre) => canvas_rasters(&mut items, centre),
            None => anchor_rasters(&mut items, [n[0], n[3]]),
        }
        out.push(Pattern { name: unescape(name), bounds: [n[0], n[1], n[2], n[3]], items });
    }
    out
}

/// Rasters in the setup's definitions are written on Illustrator's canvas (y down, centred on the
/// template box's centre at 8191.5): the pattern's own point (x, y) is the canvas's
/// (x − 8191.5 + cx, 8191.5 + cy − y). Their matrices are carried back accordingly, which turns the
/// rows over and moves them by the canvas's offset (a ground-floor plate: (3991, 11161), its template box
/// centred at (4200.5, 2969.5)).
fn canvas_rasters(items: &mut [Item], [cx, cy]: [f64; 2]) {
    let (dx, dy) = ((crate::text::CANVAS_CENTRE - cx) as f32, (crate::text::CANVAS_CENTRE + cy) as f32);
    for item in items {
        match item {
            Item::Image(i) => {
                let m = &mut i.matrix;
                m[1] = -m[1];
                m[3] = -m[3];
                m[4] += dx;
                m[5] = dy - m[5];
            }
            Item::Group(g) => canvas_rasters(&mut g.items, [cx, cy]),
            _ => {}
        }
    }
}

/// Without a template box: rasters in the setup's definitions are not written in the tile's coordinates: within one
/// document, every one has the top left of its extent at the same point, wherever its tile is
/// (a ground-floor plate: (−3991, 11161) for six pattern textures and the symbols' rasters; a theme file:
/// (−7231, 7651)). The vector art beside them is in tile coordinates. So a pattern's rasters are
/// moved, together, until the top left of their extent meets the tile's top left (`corner`: left,
/// top); every texture seen is exactly its tile's size, so it then fills the tile. The point is art
/// space's origin on Illustrator's canvas (y down, centred on `%AI3_TemplateBox`'s centre at
/// 8191.5, as vectorcraft reads placed files). Checked against the PDF part: a theme file's seven swatches land
/// exactly; in a ground-floor plate the timber is still a few points out of phase, so the rule is not the
/// whole story.
fn anchor_rasters(items: &mut [Item], corner: [f32; 2]) {
    fn extent(items: &[Item], out: &mut Option<[f32; 2]>) {
        for item in items {
            match item {
                Item::Image(i) => {
                    let [l, t, ..] = i.bounds();
                    let e = out.get_or_insert([l, t]);
                    *e = [e[0].min(l), e[1].max(t)];
                }
                Item::Group(g) => extent(&g.items, out),
                _ => {}
            }
        }
    }
    fn shift(items: &mut [Item], d: [f32; 2]) {
        for item in items {
            match item {
                Item::Image(i) => {
                    i.matrix[4] += d[0];
                    i.matrix[5] += d[1];
                }
                Item::Group(g) => shift(&mut g.items, d),
                _ => {}
            }
        }
    }
    // Their matrices also run the rows up (d negative) where Illustrator draws them down: each is
    // turned over within its own extent (a theme file: the timber swatch's plank ends land where the
    // PDF part has them only so).
    fn flip(items: &mut [Item]) {
        for item in items {
            match item {
                Item::Image(i) => {
                    let [_, top, _, bottom] = i.bounds();
                    let m = &mut i.matrix;
                    m[1] = -m[1];
                    m[3] = -m[3];
                    m[5] = top + bottom - m[5];
                }
                Item::Group(g) => flip(&mut g.items),
                _ => {}
            }
        }
    }
    flip(items);
    let mut top_left = None;
    extent(items, &mut top_left);
    if let Some([l, t]) = top_left {
        shift(items, [corner[0] - l, corner[1] - t]);
    }
}

fn fill_text(items: &mut [Item], words: &[String], layouts: &[Option<crate::text::Layout>]) {
    for item in items {
        match item {
            Item::Text(t) => {
                t.text = words.get(t.story).cloned();
                t.layout = layouts.get(t.story).cloned().flatten();
            }
            Item::Group(g) => fill_text(&mut g.items, words, layouts),
            Item::Layer(l) => fill_text(&mut l.items, words, layouts),
            Item::Path(_) | Item::Image(_) | Item::Placed(_) => {}
        }
    }
}

/// What the reader is in the middle of.
#[derive(Default)]
struct Reader {
    /// Open layers, innermost last: sublayers nest `Lb` … `LB` inside their parent's.
    layers: Vec<Layer>,
    /// Open groups, innermost last.
    groups: Vec<Group>,
    path: Vec<Segment>,
    fill: [f32; 3],
    stroke: [f32; 3],
    fill_ink: Ink,
    stroke_ink: Ink,
    /// How CMYK looks: through the document's profile.
    cmyk: Cmyk,
    /// The document's gradient swatches, and the gradient instance being read (`Bb` to `BB`).
    gradients: Vec<Gradient>,
    gradient: Option<Instance>,
    width: f32,
    opacity: Option<f32>,
    /// The next painted path clips (`W` came before its painting operator).
    clipping: bool,
    /// The last finished item, which a following `%_/XMLUID` names.
    named: Option<Named>,
    /// Inside an `/AI11Text : … ;` block, and the story index it gave.
    text: Option<usize>,
    /// The area text's frame path, read inside the text block.
    text_area: Option<Path>,
    in_text_art: bool,
    /// Inside `%AI5_BeginRaster` … `%AI5_EndRaster`: the image so far.
    raster: Option<Image>,
    /// Inside `%AI5_BeginPlace` … `%AI5_EndPlace`: the placed file so far.
    placed: Option<Placed>,
    /// The next line inside a placed block is its relative path.
    relative_next: bool,
    /// `BBAccumRotation` from the dictionary just before a placed block.
    rotation: Option<f32>,
    fill_pattern: Option<PatternPaint>,
    stroke_pattern: Option<PatternPaint>,
    style: StrokeStyle,
    /// Inside a compound path (`*u` … `*U`): its parts so far, and whether they clip.
    compound: Option<Vec<Path>>,
    compound_clips: bool,
    even_odd: bool,
    /// Inside the editable copy of a look (see [`Reader::source_line`]): where the look sits.
    source: Option<Source>,
    /// A line of that copy is being read as art; a `%_` on it is a dictionary's again.
    in_source_line: bool,
    /// The document's art styles that hold live effects.
    styles: Vec<(String, Vec<Effect>)>,
}

/// Art with an appearance plain art can't hold (a plan set's Assets layers, under an effect) is written
/// twice, as vectorcraft's reader documents: its drawn look first, a group, then the art itself
/// on `%_` lines, ended by `n (style) XW` with n other than 9. When that copy holds layers, it is
/// what Illustrator shows as the layer's sublayers (another level plate: A401 and A402, their rooms,
/// 49 placed files), so it is read as art, and the look keeps only what the copy doesn't draw
/// (the effect's raster).
struct Source {
    /// How many layers were open where it began, and the look's index among the items there.
    layers: usize,
    look: Option<usize>,
}

/// Where the last finished item sits, so its name can be set when it follows.
enum Named {
    Item,
    Layer,
}

impl Reader {
    fn line(&mut self, line: &str, doc: &mut Document) {
        let line = line.trim_end();
        if !self.in_source_line && self.source_line(line, doc) {
            return;
        }
        if line == "%AI5_BeginPlace" {
            self.placed = Some(Placed { rotation: self.rotation.take(), ..Placed::default() });
            return;
        }
        if line == "%AI5_EndPlace" {
            if let Some(placed) = self.placed.take() {
                self.push(Item::Placed(placed));
            }
            return;
        }
        if let Some(placed) = &mut self.placed {
            // `[a b c d tx ty] left bottom right top …`, then the path as a string, and from 2022
            // a relative path between `%AI28_BeginPlacedRelativePath` and its end.
            if line == "%AI28_BeginPlacedRelativePath" {
                self.relative_next = true;
            } else if let Some(rest) = line.strip_prefix('(') {
                let text = unescape(rest.rsplit_once(')').map_or(rest, |(t, _)| t));
                if std::mem::take(&mut self.relative_next) {
                    placed.relative = Some(text);
                } else if placed.path.is_empty() {
                    placed.path = text;
                }
            } else if let Some((matrix, rest)) = line.strip_prefix('[').and_then(|l| l.split_once(']')) {
                let m: Vec<f32> = matrix.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let n: Vec<f32> = rest.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                if m.len() == 6 && n.len() >= 4 {
                    placed.matrix = [m[0], m[1], m[2], m[3], m[4], m[5]];
                    placed.bounds = [n[0], n[1], n[2], n[3]];
                }
            }
            return;
        }
        if line == "%AI5_BeginRaster" {
            self.raster = Some(Image::default());
            return;
        }
        if line == "%AI5_EndRaster" {
            if let Some(image) = self.raster.take().filter(|i| i.width > 0 && !i.data.is_empty()) {
                self.push(Item::Image(image));
            }
            return;
        }
        if let Some(image) = &mut self.raster {
            if let Some(path) =
                line.strip_suffix(" XG").and_then(|l| l.rsplit_once(' ')).map(|(l, _)| l).and_then(|l| l.strip_prefix('(')).and_then(|l| l.strip_suffix(')'))
            {
                image.path = Some(unescape(path));
                return;
            }
            // `[a b c d tx ty] left top right bottom width height bits channels …` before the
            // pixels (the `XI` operator opens the data block).
            if let Some((matrix, rest)) = line.strip_prefix('[').and_then(|l| l.split_once(']')) {
                let m: Vec<f32> = matrix.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let n: Vec<f32> = rest.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                if m.len() == 6 && n.len() >= 8 {
                    image.matrix = [m[0], m[1], m[2], m[3], m[4], m[5]];
                    (image.width, image.height, image.bits, image.channels) = (n[4] as u32, n[5] as u32, n[6] as u32, n[7] as u32);
                }
            }
            return;
        }
        if let Some(angle) = line.strip_prefix("%_(").and_then(|l| l.split_once(") /String (BBAccumRotation)")).and_then(|(v, _)| v.parse().ok()) {
            self.rotation = Some(angle);
            return;
        }
        if let Some(dict) = line.strip_prefix("%_") {
            if let Some(name) = dict.strip_prefix("/XMLUID : (").and_then(|r| r.split_once(") ; (AI10_ArtUID)")).map(|(n, _)| unescape(n)) {
                self.name_last(name);
            }
            return;
        }
        if line.starts_with('%') {
            return;
        }
        if self.text.is_some() && !self.in_text_art {
            // Inside /AI11Text : … ; the story index, and an area text's frame under /Art.
            let words: Vec<&str> = line.split_whitespace().collect();
            if words.len() >= 2 && words[1] == "/StoryIndex" {
                self.text = words[0].parse().ok();
            }
            if line.trim() == "/Art :" {
                self.in_text_art = true;
            }
            if line.trim() == ";" {
                self.finish_text();
            }
            return;
        }
        if self.in_text_art && line.trim_start().starts_with("; /ConfiningPath") {
            self.in_text_art = false;
            return;
        }
        if line.trim() == "/AI11Text :" {
            self.text = Some(0);
            self.text_area = None;
            return;
        }
        // A layer's name: `(name) Ln`.
        if let Some(name) = line.strip_suffix(" Ln").and_then(|n| n.strip_prefix('(')).and_then(|n| n.strip_suffix(')')) {
            if let Some(layer) = self.layers.last_mut() {
                layer.name = unescape(name);
            }
            return;
        }
        // `n (style) XW` after an object: `3` names its layer's style (before `LB`), `1` the style
        // of the object just finished (its drawn look, when the object itself is on `%_` lines).
        if let Some((code, style)) = line.strip_suffix(" XW").and_then(|l| l.split_once(' '))
            && let Some(style) = style.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
        {
            let style = unescape(style);
            if let Some(effects) = self.styles.iter().find(|(name, _)| *name == style).map(|(_, e)| e.clone()) {
                match code {
                    "3" => {
                        if let Some(layer) = self.layers.last_mut() {
                            (layer.style, layer.effects) = (Some(style), effects);
                        }
                    }
                    "1" => {
                        let items = match self.groups.last_mut() {
                            Some(group) => &mut group.items,
                            None => match self.layers.last_mut() {
                                Some(layer) => &mut layer.items,
                                None => return,
                            },
                        };
                        if let Some(Item::Group(g)) = items.last_mut() {
                            (g.style, g.effects) = (Some(style), effects);
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        // A highlight of `--` (undefined): the gradient has none.
        if line.ends_with(" Bh") && line.contains("--") {
            return;
        }
        // A gradient instance's swatch and place: `flag (name) x y angle length a b c d tx ty Bg`.
        if let Some(rest) = line.strip_suffix(" Bg")
            && let Some((name, numbers)) = rest.split_once('(').and_then(|(_, r)| r.rsplit_once(')'))
        {
            if let Some(instance) = &mut self.gradient {
                instance.name = Some(unescape(name));
                let n: Vec<f64> = numbers.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                if let [x, y, angle, length, m @ ..] = n.as_slice() {
                    (instance.origin, instance.angle, instance.length) = ([*x, *y], *angle, *length);
                    instance.bg = affine(m).unwrap_or(IDENTITY);
                }
            }
            return;
        }
        // A custom colour: `c m y k [r g b] (name) tint [type] Xk` (`XK` for the stroke; also
        // `x`/`X` and `Xx`/`XX`).
        for (suffix, fill) in [(" Xk", true), (" XK", false), (" Xx", true), (" XX", false), (" x", true), (" X", false)] {
            if line.ends_with(suffix)
                && line.contains('(')
                && let Some(ink) = Ink::custom(&line[..line.len() - suffix.len()], &self.cmyk)
            {
                self.set_ink(fill, ink);
                return;
            }
        }
        // A pattern paint: `(name) numbers… [matrix] p` (or `P`); the name may hold spaces.
        if line.starts_with('(') && (line.ends_with(" p") || line.ends_with(" P")) {
            if let Some(paint) = pattern_paint(line) {
                if line.ends_with(" p") {
                    self.fill_pattern = Some(paint);
                } else {
                    self.stroke_pattern = Some(paint);
                }
            }
            return;
        }
        // A dash, `[on off …] offset d`, shares its line with other operators (`0 J 0 j 1 w 10 M
        // []0 d0 XR`): it is read here and taken out, and the operators around it are read after.
        let mut rest = std::borrow::Cow::Borrowed(line);
        if let Some(open) = line.rfind('[')
            && let Some(close) = line[open..].find(']').map(|i| open + i)
            && let Some(d) = line[close + 1..].find('d').map(|i| close + 1 + i)
            && let Ok(offset) = line[close + 1..d].trim().parse::<f32>()
        {
            self.style.dash = line[open + 1..close].split_whitespace().filter_map(|t| t.parse().ok()).collect();
            self.style.dash_offset = offset;
            rest = std::borrow::Cow::Owned(format!("{} {}", &line[..open], &line[d + 1..]));
        }
        // Operands then operators; a line can hold several (`1 w260 -60 m` is `1 w 260 -60 m`).
        let mut operands: Vec<f32> = Vec::new();
        for token in tokens(&rest) {
            if let Ok(n) = token.parse::<f32>() {
                operands.push(n);
                continue;
            }
            self.operator(&token, &operands, doc);
            operands.clear();
        }
    }

    fn operator(&mut self, op: &str, args: &[f32], doc: &mut Document) {
        let point = |k: usize| -> Option<[f32; 2]> { Some([*args.get(k)?, *args.get(k + 1)?]) };
        match op {
            // `visible preview enabled printing dimmed masks … index r g b … Lb`.
            "Lb" => {
                let flag = |k: usize| args.get(k).is_some_and(|&v| v != 0.0);
                let byte = |k: usize| args.get(k).map_or(0, |&v| v.clamp(0.0, 255.0) as u8);
                self.layers.push(Layer { visible: flag(0), locked: !flag(2), printing: flag(3), color: [byte(8), byte(9), byte(10)], ..Layer::default() });
                self.named = Some(Named::Layer);
            }
            "LB" => {
                if let Some(layer) = self.layers.pop() {
                    match self.layers.last_mut() {
                        Some(parent) => parent.items.push(Item::Layer(layer)),
                        None => doc.layers.push(layer),
                    }
                }
                self.named = None;
            }
            "u" | "q" => self.groups.push(Group::default()),
            // A compound path: its parts are painted one by one and drawn as one shape, holes
            // and all; a compound that clips (a third level plate's unit bakes) clips by all its parts.
            "*u" => {
                self.compound = Some(Vec::new());
                self.compound_clips = false;
            }
            "*U" => {
                if let Some(parts) = self.compound.take() {
                    self.finish_compound(parts);
                }
            }
            // `h` closes the current subpath.
            "h" | "H" => self.path.push(Segment::Close),
            "W" => self.clipping = true,
            "Xy" if args.len() >= 2 => self.opacity = Some(args[1].clamp(0.0, 1.0)),
            "U" | "Q" => {
                if let Some(group) = self.groups.pop() {
                    self.push(Item::Group(group));
                }
            }
            "m" => {
                if let Some(p) = point(0) {
                    self.path.push(Segment::Move(p));
                }
            }
            "l" | "L" => {
                if let Some(p) = point(0) {
                    self.path.push(Segment::Line(p));
                }
            }
            "c" | "C" => {
                if let (Some(a), Some(b), Some(p)) = (point(0), point(2), point(4)) {
                    self.path.push(Segment::Curve(a, b, p));
                }
            }
            // `v`: the first control point is the current point; `y`: the second is the end.
            "v" | "V" => {
                if let (Some(b), Some(p)) = (point(0), point(2)) {
                    let a = self.current().unwrap_or(b);
                    self.path.push(Segment::Curve(a, b, p));
                }
            }
            "y" | "Y" => {
                if let (Some(a), Some(p)) = (point(0), point(2)) {
                    self.path.push(Segment::Curve(a, p, p));
                }
            }
            // Process fill and stroke: `c m y k r g b Xa` / `XA`, `c m y k k` / `K`, `gray g` / `G`.
            "Xa" | "XA" | "k" | "K" | "g" | "G" => {
                let ink = match op {
                    "Xa" | "XA" if args.len() >= 7 => Ink::process([args[0], args[1], args[2], args[3]], [args[4], args[5], args[6]]),
                    "k" | "K" if args.len() >= 4 => Ink::from_cmyk([args[0], args[1], args[2], args[3]], &self.cmyk),
                    "g" | "G" if !args.is_empty() => Ink { rgb: [args[0]; 3], gray: Some(args[0]), ..Ink::default() },
                    _ => return,
                };
                self.set_ink(matches!(op, "Xa" | "k" | "g"), ink);
            }
            // A gradient instance: `[flag] Bb` (1 the stroke), its `Bg` (read with its name, above),
            // `Xm` its matrix, `Bm` one per pair of stops (`Bc` the caps beyond), `Bh` the
            // highlight; the path is painted inside, and `BB` ends it.
            "Bb" => self.gradient = Some(Instance { stroke: args.last() == Some(&1.0), length: 1.0, bg: IDENTITY, ..Instance::default() }),
            "Xm" | "Bm" => {
                if let Some(instance) = &mut self.gradient
                    && let Some(m) =
                        args.get(args.len().saturating_sub(6)..).map(|a| a.iter().map(|&v| f64::from(v)).collect::<Vec<_>>()).and_then(|a| affine(&a))
                    && (m[0] * m[3] - m[1] * m[2]).abs() > 1e-12
                {
                    if op == "Xm" {
                        instance.xm = Some(m);
                    } else {
                        instance.bm = Some((instance.bm.map_or(m, |(first, _)| first), m));
                    }
                }
            }
            "Bh" => {
                if let Some(instance) = &mut self.gradient
                    && let [x, y, ..] = args
                {
                    instance.hilight = [f64::from(*x), f64::from(*y)];
                }
            }
            "BB" => self.gradient = None,
            "w" => self.width = args.first().copied().unwrap_or(self.width),
            "J" => self.style.cap = args.first().map_or(0, |&v| v as u8),
            "j" => self.style.join = args.first().map_or(0, |&v| v as u8),
            "M" => self.style.miter = args.first().copied().unwrap_or(self.style.miter),
            "XR" => self.even_odd = args.first().is_some_and(|&v| v == 1.0),
            // Painting: f/F fill, s/S stroke, b/B both, n/N neither; lower case closes first.
            "f" | "F" | "s" | "S" | "b" | "B" | "n" | "N" => {
                if matches!(op, "f" | "s" | "b" | "n") && self.path.last() != Some(&Segment::Close) {
                    self.path.push(Segment::Close);
                }
                let mut fill = matches!(op, "f" | "F" | "b" | "B").then_some(self.fill);
                let mut stroke = matches!(op, "s" | "S" | "b" | "B").then_some((self.stroke, self.width));
                let opacity = self.opacity.unwrap_or(1.0);
                let filled = fill.is_some();
                let stroked = stroke.is_some();
                // Inside a gradient instance, its side paints with the gradient; the solid colour
                // set before it stands for its first stop.
                let gradient = self.gradient.as_ref().and_then(|i| Some((i.stroke, i.paint(&self.gradients)?)));
                let (mut fill_gradient, mut stroke_gradient) = (None, None);
                if let Some((on_stroke, (paint, first))) = gradient {
                    if on_stroke && stroked {
                        stroke = stroke.map(|(_, w)| (first.rgb, w));
                        stroke_gradient = Some(paint);
                    } else if !on_stroke && filled {
                        fill = Some(first.rgb);
                        fill_gradient = Some(paint);
                    }
                }
                let path = Path {
                    name: String::new(),
                    segments: std::mem::take(&mut self.path),
                    fill,
                    stroke,
                    opacity,
                    fill_pattern: self.fill_pattern.clone().filter(|_| filled),
                    stroke_pattern: self.stroke_pattern.clone().filter(|_| stroked),
                    stroke_style: stroked.then(|| self.style.clone()),
                    even_odd: self.even_odd,
                    fill_ink: filled.then(|| self.fill_ink.clone()).filter(|_| fill_gradient.is_none()),
                    stroke_ink: stroked.then(|| self.stroke_ink.clone()).filter(|_| stroke_gradient.is_none()),
                    fill_gradient,
                    stroke_gradient,
                };
                if self.in_text_art {
                    self.text_area = Some(path);
                } else if let Some(parts) = &mut self.compound {
                    self.compound_clips |= std::mem::take(&mut self.clipping);
                    parts.push(path);
                    // A part's own name (`XMLUID` after it) is not the compound's.
                    self.named = None;
                } else if std::mem::take(&mut self.clipping) {
                    self.set_clip(path);
                } else if path.segments.len() > 1 {
                    self.push(Item::Path(path));
                }
            }
            _ => {}
        }
    }

    /// Sets the fill's (or the stroke's) colour; a colour ends a pattern paint.
    fn set_ink(&mut self, fill: bool, ink: Ink) {
        if fill {
            self.fill = ink.rgb;
            self.fill_ink = ink;
            self.fill_pattern = None;
        } else {
            self.stroke = ink.rgb;
            self.stroke_ink = ink;
            self.stroke_pattern = None;
        }
    }

    /// The pixel bytes of the raster being read, where they sit in the program.
    fn raster_data(&mut self, range: std::ops::Range<usize>) {
        if let Some(image) = &mut self.raster {
            image.data = range;
        }
    }

    fn current(&self) -> Option<[f32; 2]> {
        self.path.iter().rev().find_map(|s| match *s {
            Segment::Move(p) | Segment::Line(p) | Segment::Curve(_, _, p) => Some(p),
            Segment::Close => None,
        })
    }

    fn finish_text(&mut self) {
        let story = self.text.take().unwrap_or(0);
        self.in_text_art = false;
        let area = self.text_area.take();
        self.push(Item::Text(TextFrame { name: String::new(), story, text: None, area, layout: None }));
    }

    fn push(&mut self, item: Item) {
        if let Some(group) = self.groups.last_mut() {
            group.items.push(item);
        } else if let Some(layer) = self.layers.last_mut() {
            layer.items.push(item);
        }
        self.named = Some(Named::Item);
    }

    /// A group's clip; a second clip path in the same group adds its outline to the first.
    fn set_clip(&mut self, path: Path) {
        if let Some(group) = self.groups.last_mut() {
            match &mut group.clip {
                Some(clip) => clip.segments.extend(path.segments),
                None => group.clip = Some(path),
            }
        }
    }

    /// The parts of a compound path as one path: their outlines in order, painted as the first
    /// painted part is.
    fn finish_compound(&mut self, parts: Vec<Path>) {
        let mut parts = parts.into_iter();
        let Some(first) = parts.next() else { return };
        let mut merged = first;
        for part in parts {
            if merged.fill.is_none() && merged.stroke.is_none() && (part.fill.is_some() || part.stroke.is_some()) {
                let segments = std::mem::take(&mut merged.segments);
                merged = Path { segments, ..part.clone() };
            }
            merged.segments.extend(part.segments);
        }
        if std::mem::take(&mut self.compound_clips) {
            self.set_clip(merged);
        } else if merged.segments.len() > 1 {
            self.push(Item::Path(merged));
        }
    }

    /// Reads the editable copy of a look whose art is layers (see [`Source`]); returns whether the
    /// line was taken. It begins with `%_%AI5_BeginLayer` straight after a group, and ends at an
    /// `n (style) XW` that isn't 9 (a look's own marker). Its lines lose their `%_` and are read
    /// as art, except a dictionary's (`/ArtDictionary :` to `;`, values like `0.33 /Real (…) ,`),
    /// which keep it. Lines not commented inside it (an XMP packet, versioned content) are skipped.
    fn source_line(&mut self, line: &str, doc: &mut Document) -> bool {
        if self.source.is_none() {
            if line != "%_%AI5_BeginLayer" || self.text.is_some() || self.placed.is_some() || self.raster.is_some() {
                return false;
            }
            let items = match self.groups.last() {
                Some(group) => &group.items,
                None => match self.layers.last() {
                    Some(layer) => &layer.items,
                    None => return false,
                },
            };
            let look = items.len().checked_sub(1).filter(|&i| matches!(items[i], Item::Group(_)));
            self.source = Some(Source { layers: self.layers.len(), look });
        }
        let Some(inner) = line.strip_prefix("%_") else {
            // The copy ends at its marker; failing that, the layer that holds it ends it, so a
            // copy without one cannot swallow the rest of the document.
            if (line.ends_with(" XW") && !line.starts_with("9 ")) || line == "LB" {
                self.finish_source();
                // The marker itself (the style it names) is read as any other.
                return false;
            }
            // A preview's pixels are stepped over by `walk`; the rest is skipped.
            return true;
        };
        let t = inner.trim();
        // A dictionary value is `value /Type (key) ,`; tokens keep a string whole, so a layer
        // named `(Living / Dining) Ln` is not taken for one.
        let dictionary = self.text.is_none()
            && t != "/AI11Text :"
            && (t.is_empty() || t.starts_with('/') || t.starts_with(';') || tokens(t).get(1).is_some_and(|w| w.starts_with('/')));
        self.in_source_line = true;
        if dictionary {
            self.line(line, doc);
        } else {
            self.line(inner, doc);
        }
        self.in_source_line = false;
        true
    }

    /// Ends the editable copy: the look drops the placed files the copy holds (the same files, in
    /// the copy's sublayers), and goes when nothing else is left in it.
    fn finish_source(&mut self) {
        let Some(source) = self.source.take() else { return };
        // A copy cut short leaves layers open; they close into their parent.
        while self.layers.len() > source.layers {
            if let Some(layer) = self.layers.pop()
                && let Some(parent) = self.layers.last_mut()
            {
                parent.items.push(Item::Layer(layer));
            }
        }
        let Some(look) = source.look else { return };
        let items = match self.groups.last_mut() {
            Some(group) => &mut group.items,
            None => match self.layers.last_mut() {
                Some(layer) => &mut layer.items,
                None => return,
            },
        };
        fn drop_placed(items: &mut Vec<Item>) {
            items.retain_mut(|item| match item {
                Item::Placed(_) => false,
                Item::Group(g) => {
                    drop_placed(&mut g.items);
                    !g.items.is_empty()
                }
                _ => true,
            });
        }
        if let Some(Item::Group(g)) = items.get_mut(look) {
            drop_placed(&mut g.items);
            if g.items.is_empty() {
                items.remove(look);
            }
        }
    }

    fn preview(&mut self, preview: Preview) {
        if let Some(placed) = &mut self.placed {
            placed.preview = Some(preview);
        }
    }

    fn name_last(&mut self, name: String) {
        if !matches!(self.named.take(), Some(Named::Item)) {
            return;
        }
        let items = match self.groups.last_mut() {
            Some(group) => &mut group.items,
            None => match self.layers.last_mut() {
                Some(layer) => &mut layer.items,
                None => return,
            },
        };
        match items.last_mut() {
            Some(Item::Path(p)) => p.name = name,
            Some(Item::Group(g)) => g.name = name,
            Some(Item::Text(t)) => t.name = name,
            Some(Item::Image(i)) => i.name = name,
            Some(Item::Placed(p)) => p.name = name,
            Some(Item::Layer(_)) | None => {}
        }
    }
}

/// A matrix `[a b c d tx ty]`: (x, y) to (a x + c y + tx, b x + d y + ty).
type Affine = [f64; 6];
const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn affine(n: &[f64]) -> Option<Affine> {
    let [a, b, c, d, e, f] = n else { return None };
    let m = [*a, *b, *c, *d, *e, *f];
    m.iter().all(|v| v.is_finite()).then_some(m)
}

fn apply(m: Affine, [x, y]: [f64; 2]) -> [f64; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

/// A gradient instance being read, between `Bb` and `BB` (after vectorcraft's `Instance`).
#[derive(Debug, Clone, Default)]
struct Instance {
    stroke: bool,
    name: Option<String>,
    origin: [f64; 2],
    angle: f64,
    length: f64,
    /// `Bg`'s own matrix.
    bg: Affine,
    /// `Xm`: the unit vector (a radial's unit circle) onto the whole ramp.
    xm: Option<Affine>,
    /// The first and last `Bm`: each takes the unit vector onto the part between two stops.
    bm: Option<(Affine, Affine)>,
    /// The highlight's offset from the origin (`Bh`).
    hilight: [f64; 2],
}

impl Instance {
    /// The paint, and the first stop's colour, when its swatch is defined. Files place it three
    /// ways: `Xm` (current Illustrator; a radial's lone `Bm` the same), a linear gradient's `Bm`s
    /// alone, or only `Bg`'s origin, angle and length through its matrix (older files).
    fn paint(&self, gradients: &[Gradient]) -> Option<(GradientPaint, Ink)> {
        let name = self.name.as_ref()?;
        let gradient = gradients.iter().find(|g| &g.name == name)?;
        let first = gradient.stops.first()?.ink.clone();
        // Columns `along` and `across` from `start`: the unit vector's image and a square turn of it.
        let square = |start: [f64; 2], along: [f64; 2]| [along[0], along[1], -along[1], along[0], start[0], start[1]];
        let unit = self.xm.or(self.bm.filter(|_| gradient.radial).map(|(first, _)| first));
        let (matrix, focal) = match (unit, self.bm) {
            (Some(unit), _) => {
                let centre = apply(unit, [0.0, 0.0]);
                (unit, [centre[0] + self.hilight[0], centre[1] + self.hilight[1]])
            }
            (None, Some((first_band, last_band))) => {
                let (a, b) = (apply(first_band, [0.0, 0.0]), apply(last_band, [1.0, 0.0]));
                let from = f64::from(gradient.stops.first().map_or(0.0, |s| s.offset));
                let to = f64::from(gradient.stops.last().map_or(1.0, |s| s.offset));
                let span = (to - from).max(1e-6);
                let whole = [(b[0] - a[0]) / span, (b[1] - a[1]) / span];
                let start = [a[0] - whole[0] * from, a[1] - whole[1] * from];
                (square(start, whole), start)
            }
            (None, None) => {
                let angle = self.angle.to_radians();
                let dir = [angle.cos() * self.length, angle.sin() * self.length];
                let start = apply(self.bg, self.origin);
                let to = |p: [f64; 2]| {
                    let q = apply(self.bg, [self.origin[0] + p[0], self.origin[1] + p[1]]);
                    [q[0] - start[0], q[1] - start[1]]
                };
                let (along, across) = (to(dir), to([-dir[1], dir[0]]));
                (
                    [along[0], along[1], across[0], across[1], start[0], start[1]],
                    apply(self.bg, [self.origin[0] + self.hilight[0], self.origin[1] + self.hilight[1]]),
                )
            }
        };
        let det = matrix[0] * matrix[3] - matrix[1] * matrix[2];
        if !matrix.iter().all(|v| v.is_finite()) || det.abs() < 1e-12 {
            return None;
        }
        let off_centre = gradient.radial && self.hilight[0].hypot(self.hilight[1]) > 1e-9;
        let paint = GradientPaint {
            name: name.clone(),
            radial: gradient.radial,
            matrix: matrix.map(|v| v as f32),
            focal: off_centre.then_some([focal[0] as f32, focal[1] as f32]),
        };
        Some((paint, first))
    }
}

/// `(name) numbers… [a b c d tx ty] p`: the name (which may hold spaces and escapes), the numbers,
/// and the matrix.
fn pattern_paint(line: &str) -> Option<PatternPaint> {
    let mut depth = 0;
    let mut escaped = false;
    let mut end = None;
    for (i, ch) in line.char_indices() {
        match ch {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let name = unescape(&line[1..end]);
    let rest = &line[end + 1..];
    let (numbers, matrix) = rest.split_once('[')?;
    let matrix: Vec<f32> = matrix.split(']').next()?.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    let params: Vec<f32> = numbers.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    (matrix.len() == 6).then(|| PatternPaint { name, matrix: [matrix[0], matrix[1], matrix[2], matrix[3], matrix[4], matrix[5]], params })
}

/// Splits a line into tokens: numbers and words, where a number running into a word
/// (`1 w260 -60 m`, `[]0 d0 XR`) is split from it. Strings, arrays and names stay whole, a string
/// to its closing parenthesis even across spaces: one level plate's `3 (Anon WMbpRE1u35I=) XW`, cut
/// at its space and then between letters and digits, gave a `u` that opened a group, and every
/// later layer was drawn into it.
fn tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if word.starts_with('(') {
            let mut string = word.to_string();
            while !string_closed(&string)
                && let Some(more) = words.next()
            {
                string.push(' ');
                string.push_str(more);
            }
            out.push(string);
            continue;
        }
        if word.starts_with('[') || word.starts_with('/') {
            out.push(word.to_string());
            continue;
        }
        let mut current = String::new();
        let mut numeric = None;
        for c in word.chars() {
            let is_num = c.is_ascii_digit() || c == '.' || (c == '-' && current.is_empty());
            if let Some(was) = numeric
                && was != is_num
                && !current.is_empty()
            {
                out.push(std::mem::take(&mut current));
            }
            numeric = Some(is_num);
            current.push(c);
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

/// Whether `s`, which opens a PostScript string, has reached its closing parenthesis (nested
/// pairs balance; escaped ones don't count).
fn string_closed(s: &str) -> bool {
    let mut depth = 0i32;
    let mut escaped = false;
    for c in s.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// A PostScript string's contents with its escapes undone.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Artboards from the document dictionary: each entry of `ArtboardArray` gives its `(Name)` and its
/// corners as `x y /RealPointRelToROrigin (PositionPoint1)` and `(PositionPoint2)`, in either
/// order (Illustrator 2026 writes the corners first, 2023 the name), and ends with `; ,`.
fn artboards(text: &str) -> Vec<Artboard> {
    let Some(end) = text.find("(ArtboardArray)") else { return Vec::new() };
    let start = text[..end].rfind("/Array :").unwrap_or(0);
    let mut out = Vec::new();
    let mut name = None;
    let mut corners: Vec<[f32; 2]> = Vec::new();
    for line in text[start..end].lines() {
        let line = line.trim_start_matches("%_").trim();
        if line.ends_with("/RealPointRelToROrigin") {
            let nums: Vec<f32> = line.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            if nums.len() >= 2 {
                corners.push([nums[0], nums[1]]);
            }
        }
        if let Some(n) = line.strip_suffix(") /UnicodeString (Name) ,").and_then(|n| n.strip_prefix('(')) {
            name = Some(unescape(n));
        }
        if line == "; ," {
            if let ([a, b, ..], Some(n)) = (&corners[..], name.take()) {
                // Two opposite corners, in either order (2026 writes top right then bottom left).
                out.push(Artboard { name: n, rect: [a[0].min(b[0]), a[1].max(b[1]), a[0].max(b[0]), a[1].min(b[1])] });
            }
            corners.clear();
        }
    }
    out
}

/// The words of each story in the document's text data (`%AI11_BeginTextDocument`, ASCII85 of
/// nested dictionaries with numbers for keys), in story order: the first array whose entries
/// each hold a string under `/0 /0` ending in `\r`. A text frame's `/StoryIndex` points into it.
/// Checked against basic-30: story 0 "Hello Illustrator", story 1 the area text.
pub fn stories(data: &[u8]) -> Vec<String> {
    let head = b"/AI11TextDocument : /ASCII85Decode ,";
    let Some(at) = data.windows(head.len()).position(|w| w == head) else { return Vec::new() };
    // The text data runs to its `~>`; only that part is read as text.
    let from = at + head.len();
    let to = data[from..].windows(2).position(|w| w == b"~>").map_or(data.len(), |i| from + i + 2);
    let text = String::from_utf8_lossy(&data[from..to]);
    let start = 0;
    let mut encoded = String::new();
    for line in text[start..].lines() {
        // Each line is a comment: one `%`, then data, which may itself start with `%`.
        let line = line.trim();
        let line = line.strip_prefix('%').unwrap_or(line);
        if let Some(end) = line.find("~>") {
            encoded.push_str(&line[..end]);
            break;
        }
        encoded.push_str(line);
    }
    let Some(bytes) = ascii85(&encoded) else { return Vec::new() };
    let mut parser = TextParser { bytes: &bytes, at: 0, depth: 0 };
    let mut values = Vec::new();
    while let Some(v) = parser.value() {
        values.push(v);
    }
    values.iter().find_map(story_list).unwrap_or_default()
}

/// The text data's top level: its `/key value` pairs, as one dictionary.
pub(crate) fn text_document(data: &[u8]) -> Option<Val> {
    let head = b"/AI11TextDocument : /ASCII85Decode ,";
    let at = data.windows(head.len()).position(|w| w == head)?;
    let from = at + head.len();
    let to = data[from..].windows(2).position(|w| w == b"~>").map_or(data.len(), |i| from + i + 2);
    let text = String::from_utf8_lossy(&data[from..to]);
    let mut encoded = String::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix('%').unwrap_or(line);
        if let Some(end) = line.find("~>") {
            encoded.push_str(&line[..end]);
            break;
        }
        encoded.push_str(line);
    }
    let bytes = ascii85(&encoded)?;
    let mut parser = TextParser { bytes: &bytes, at: 0, depth: 0 };
    let mut entries = Vec::new();
    while let Some(Val::Word(key)) = parser.value() {
        let value = parser.value()?;
        entries.push((key.trim_start_matches('/').to_string(), value));
    }
    Some(Val::Dict(entries))
}

/// A value of the text data.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Val {
    Num(f64),
    Str(Vec<u8>),
    Word(String),
    List(Vec<Val>),
    Dict(Vec<(String, Val)>),
}

impl Val {
    pub(crate) fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Dict(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// The first list (depth first) whose entries are all dictionaries holding a story's words.
fn story_list(v: &Val) -> Option<Vec<String>> {
    match v {
        Val::List(items) if !items.is_empty() => {
            let words: Option<Vec<String>> = items.iter().map(|i| i.get("0")?.get("0").and_then(story_text)).collect();
            words.or_else(|| items.iter().find_map(story_list))
        }
        Val::Dict(entries) => entries.iter().find_map(|(_, v)| story_list(v)),
        _ => None,
    }
}

/// A story's words: a UTF-16 string behind `FE FF`, ending in `\r` (dropped here).
fn story_text(v: &Val) -> Option<String> {
    let Val::Str(bytes) = v else { return None };
    let units: Vec<u16> = bytes.strip_prefix(&[0xfe, 0xff])?.as_chunks::<2>().0.iter().map(|&b| u16::from_be_bytes(b)).collect();
    String::from_utf16_lossy(&units).strip_suffix('\r').map(str::to_string)
}

struct TextParser<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

impl TextParser<'_> {
    fn skip_space(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn value(&mut self) -> Option<Val> {
        self.skip_space();
        let rest = self.bytes.get(self.at..)?;
        if rest.is_empty() || self.depth > 64 {
            return None;
        }
        if rest.starts_with(b"<<") {
            self.at += 2;
            self.depth += 1;
            let mut entries = Vec::new();
            loop {
                self.skip_space();
                if self.bytes.get(self.at..)?.starts_with(b">>") {
                    self.at += 2;
                    break;
                }
                let Some(Val::Word(key)) = self.value() else { return None };
                let value = self.value()?;
                entries.push((key.trim_start_matches('/').to_string(), value));
            }
            self.depth -= 1;
            return Some(Val::Dict(entries));
        }
        match rest[0] {
            b'[' => {
                self.at += 1;
                self.depth += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space();
                    if *self.bytes.get(self.at)? == b']' {
                        self.at += 1;
                        break;
                    }
                    items.push(self.value()?);
                }
                self.depth -= 1;
                Some(Val::List(items))
            }
            b'(' => {
                self.at += 1;
                let mut out = Vec::new();
                while let Some(&b) = self.bytes.get(self.at) {
                    self.at += 1;
                    match b {
                        b'\\' => {
                            if let Some(&next) = self.bytes.get(self.at) {
                                out.push(next);
                                self.at += 1;
                            }
                        }
                        b')' => break,
                        _ => out.push(b),
                    }
                }
                Some(Val::Str(out))
            }
            _ => {
                let start = self.at;
                self.at += 1;
                while self.bytes.get(self.at).is_some_and(|b| !b.is_ascii_whitespace() && !b"[]()<>/".contains(b)) {
                    self.at += 1;
                }
                let word = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
                Some(word.parse::<f64>().map_or(Val::Word(word), Val::Num))
            }
        }
    }
}

/// Adobe's ASCII85, without `<~`, ending before `~>`; `z` is four zero bytes.
fn ascii85(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 4 / 5);
    let mut group = [0u32; 5];
    let mut n = 0;
    for c in text.bytes() {
        match c {
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[n] = u32::from(c - b'!');
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u64, |acc, &d| acc * 85 + u64::from(d));
                    out.extend_from_slice(&u32::try_from(v).ok()?.to_be_bytes());
                    n = 0;
                }
            }
            c if c.is_ascii_whitespace() => {}
            _ => return None,
        }
    }
    if n > 1 {
        for d in group.iter_mut().skip(n) {
            *d = 84;
        }
        let v = group.iter().fold(0u64, |acc, &d| acc * 85 + u64::from(d));
        out.extend_from_slice(&u32::try_from(v).ok()?.to_be_bytes()[..n - 1]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A string with a space stays one token: cut at the space, `(Anon WMbpRE1u35I=)` gave a `u`
    /// that opened a group swallowing every later layer (one level plate).
    #[test]
    fn strings_with_spaces_stay_whole() {
        assert_eq!(tokens("3 (Anon WMbpRE1u35I=) XW"), ["3", "(Anon WMbpRE1u35I=)", "XW"]);
        assert_eq!(tokens(r"(a \) b (c) d) Ln"), [r"(a \) b (c) d)", "Ln"]);
        assert_eq!(tokens("1 w260 -60 m"), ["1", "w", "260", "-60", "m"]);
    }

    /// An art style's live effect, as a plan set's Assets layers store their Outer Glow; the appearance's
    /// own parts (fill, stroke, blend) are not effects.
    #[test]
    fn art_styles_give_their_live_effects() {
        let setup = "%AI9_BeginArtStyles\n/KnownStyle :\n(Anon PVVonND7EVI=) /Name ,\n/ActiveStyle :\n\
            /BasicFilter :\n(Fill Style Filter) 0 0 /Filter ,\n1 /Visible ,\n;\n /Part ,\n\
            /BasicFilter :\n(Adobe Outer Glow) 1 0 /Filter ,\n1 /Visible ,\n(DropShadow.aip) /PluginFileName ,\n(Outer Glow) /Title ,\n\
            /Dictionary : /NotRecorded ,\n0.3 /Real (opac) ,\n2 /Real (blur) ,\n1 /Int (blnd) ,\n\
            /FillStyle : 0 O\n0.75 0.68 0.67 0.9 0 0 0 Xa\n0 1 0 0 0 Xy\n/Def ; \n (sclr) ,\n1 /Bool (usePSLBlur) ,\n; /Dict ;\n /Part ,\n\
            /BasicFilter :\n(Adobe Drop Shadow) 1 0 /Filter ,\n0 /Visible ,\n(Drop Shadow) /Title ,\n0.75 /Real (opac) ,\n; /Dict ;\n /Part ,\n\
            /KnownStyle :\n(Plain) /Name ,\n/SimpleStyle :\n0 O\n/Paint ;\n%AI9_EndArtStyles\n%%EndSetup\n";
        let styles = art_styles(setup.as_bytes(), setup.len());
        assert_eq!(styles.len(), 1);
        let (name, effects) = &styles[0];
        assert_eq!(name, "Anon PVVonND7EVI=");
        let [glow] = &effects[..] else { panic!("{effects:?}") };
        assert_eq!((glow.filter.as_str(), glow.title.as_str()), ("Adobe Outer Glow", "Outer Glow"));
        assert_eq!((glow.param("opac"), glow.param("blur"), glow.blend()), (Some(0.3), Some(2.0), Some("multiply")));
        assert_eq!(glow.colors, [("sclr".to_string(), [0.0, 0.0, 0.0])]);
    }

    /// Custom colours keep their name and tint; a tint mixes the colour toward white.
    #[test]
    fn custom_colours_keep_their_names() {
        let ink = Ink::custom("0 0.25 0.5 0 1 0.75 0.5 (AutoCAD Color 15) 0 1", &Cmyk::default()).unwrap();
        assert_eq!(ink.spot, Some(("AutoCAD Color 15".to_string(), 1.0)));
        assert_eq!((ink.rgb, ink.cmyk), ([1.0, 0.75, 0.5], Some([0.0, 0.25, 0.5, 0.0])));
        // The older `x` form: CMYK only, tint 0.5 is half strength.
        // RGB alone (`Xx` of type 1).
        let rgb = Ink::custom("1 0 0 (Kiss Cut) 0 1", &Cmyk::default()).unwrap();
        assert_eq!((rgb.rgb, rgb.cmyk, rgb.spot), ([1.0, 0.0, 0.0], None, Some(("Kiss Cut".to_string(), 1.0))));
        let half = Ink::custom("0 0 0 1 (Cut) 0.5", &Cmyk::default()).unwrap();
        assert_eq!(half.spot, Some(("Cut".to_string(), 0.5)));
        assert_eq!(half.rgb, [0.5, 0.5, 0.5]);
        let doc =
            read(b"%%EndSetup\n%AI5_BeginLayer\n1 1 1 1 0 0 1 8 0 0 0 0 50 0 Lb\n(L) Ln\n0 0 0 1 (Crease) 0 X\n1 w\n0 0 m\n1 1 l\nS\nLB\n%%PageTrailer\n");
        let [Item::Path(p)] = &doc.layers[0].items[..] else { panic!("{:?}", doc.layers) };
        assert_eq!(p.stroke_ink.as_ref().and_then(|i| i.spot.clone()), Some(("Crease".to_string(), 1.0)));
    }

    #[test]
    fn a_copy_without_its_marker_ends_with_its_layer() {
        // No `3 (…) XW`: the copy ends at the layer's `LB`, and the next layer is read. The
        // sublayer's name holds ` / `, which is not a dictionary value.
        let program = "%%EndSetup\n\
            %AI5_BeginLayer\n1 1 1 1 0 0 1 8 0 0 0 0 50 0 Lb\n(Assets) Ln\nu\n0 0 m\n4 0 l\nf\nU\n9 () XW\n\
            %_%AI5_BeginLayer\n%_1 1 1 1 0 0 1 9 255 102 0 0 50 0 Lb\n%_(Living / Dining) Ln\n%_0 0 m\n%_1 1 l\n%_S\n%_LB\n\
            LB\n%AI5_BeginLayer\n1 1 1 1 0 0 1 8 0 0 0 0 50 0 Lb\n(Walls) Ln\n0 0 m\n1 1 l\nS\nLB\n%%PageTrailer\n";
        let doc = read(program.as_bytes());
        let names: Vec<&str> = doc.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Assets", "Walls"]);
        assert!(
            matches!(&doc.layers[0].items[..], [Item::Group(_), Item::Layer(l)] if l.name == "Living / Dining" && l.items.len() == 1),
            "{:?}",
            doc.layers[0].items
        );
        assert_eq!(doc.layers[1].items.len(), 1);
    }

    /// A binary block whose count runs past the data (or past usize) ends at the data's end
    /// instead of wrapping: one panicked, the commented one looped for ever.
    #[test]
    fn data_counts_past_the_end_stop_there() {
        for count in ["18446744073709551615", "99999999"] {
            for marker in ["%%BeginData:", "%_%%BeginData:"] {
                let program = format!("%%EndSetup\n%AI5_BeginLayer\n1 1 1 1 0 0 1 8 0 0 0 0 50 0 Lb\n(L) Ln\n{marker} {count}\nXI\nabc\n%%PageTrailer\n");
                let doc = read(program.as_bytes());
                assert!(doc.layers.is_empty() || doc.layers[0].name == "L");
            }
        }
    }

    /// A layer under an effect: its drawn look (a group with the placed file and a path), then its
    /// sublayers as `%_` lines up to `3 (…) XW`. The sublayers are read, with their placed file
    /// and names, and the look keeps only the path (another level plate's Assets).
    #[test]
    fn a_looks_editable_layers_are_read() {
        let program = "%%EndSetup\n\
            %AI5_BeginLayer\n1 1 1 1 0 0 1 8 0 0 0 0 50 0 Lb\n(Assets) Ln\n\
            u\n%AI5_BeginPlace\n[1 0 0 -1 10 20] 0 0 4 4\n(textures\\\\Rug.psd)`\n%AI5_EndPlace\n\
            0 0 m\n4 0 l\n4 4 l\nf\nU\n\
            %_/ArtDictionary :\n%_/XMLUID : (Assets_1) ; (AI10_ArtUID) ,\n%_;\n9 () XW\n\
            %_%AI5_BeginLayer\n%_1 1 1 1 0 0 1 9 255 102 0 0 50 0 Lb\n%_(A401) Ln\n\
            %_%AI5_BeginPlace\n%_[1 0 0 -1 10 20] 0 0 4 4\n%_(textures\\\\Rug.psd)`\n%_%AI5_EndPlace\n\
            %_/ArtDictionary :\n%_0.33 /Real (Raster Art Original Scale) ,\n%_/XMLUID : (Rug_1) ; (AI10_ArtUID) ,\n%_;\n\
            %_LB\n%_%AI5_EndLayer--\n3 (Anon PVVonND7EVI=) XW\nLB\n%AI5_EndLayer--\n\
            %AI5_BeginLayer\n1 1 1 1 0 0 1 8 0 0 0 0 50 0 Lb\n(Walls) Ln\n0 0 m\n1 1 l\nS\nLB\n%%PageTrailer\n";
        let doc = read(program.as_bytes());
        let names: Vec<&str> = doc.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Assets", "Walls"]);
        let assets = &doc.layers[0].items;
        assert_eq!(assets.len(), 2, "{assets:?}");
        let Item::Group(look) = &assets[0] else { panic!("look: {:?}", assets[0]) };
        assert!(matches!(look.items[..], [Item::Path(_)]), "{look:?}");
        let Item::Layer(unit) = &assets[1] else { panic!("sublayer: {:?}", assets[1]) };
        assert_eq!(unit.name, "A401");
        let [Item::Placed(rug)] = &unit.items[..] else { panic!("{unit:?}") };
        assert_eq!((rug.name.as_str(), rug.path.as_str()), ("Rug_1", "textures\\Rug.psd"));
        assert_eq!(doc.layers[1].items.len(), 1);
    }
}
