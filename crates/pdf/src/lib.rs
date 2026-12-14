//! # open-formats-pdf
//!
//! The vector art of PDF pages, for reading a packaging dieline or any linework from a file:
//! every path a page paints, in page coordinates after its transforms, with the optional-content
//! layers it is drawn in (nested ones included, with whether each is on), whether it is stroked
//! or filled, its colours with their colour space kept (Separation and DeviceN colourant names,
//! CMYK values), its stroke width, dash and cap. Images are counted, never decoded, so a 2.5 m
//! page full of rasters reads as fast as its linework. Text is left out.
//!
//! The file is read by `hayro-syntax`; the content is interpreted here (operators per ISO
//! 32000-2 §8), after `hayro-interpret`'s handling of optional content and pdfcraft's redaction
//! interpreter as a model of a content walk that keeps what it meets. Checked on packaging PDFs
//! from Illustrator and InDesign.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use open_formats_color::Cmyk;

use hayro_syntax::Pdf;
use hayro_syntax::content::UntypedIter;
use hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::Resources;

/// What can go wrong opening a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    /// Not a PDF the parser can read.
    NotPdf,
    /// The document has no such page.
    NoPage(usize),
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PdfError::NotPdf => write!(f, "not a PDF this reader can open"),
            PdfError::NoPage(n) => write!(f, "the document has no page {n}"),
        }
    }
}

impl std::error::Error for PdfError {}

/// An optional-content group ("layer").
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    /// On in the document's default configuration (`/D`: BaseState, ON, OFF).
    pub on: bool,
    /// The layer it sits under in the layer panel's order (`/Order`), as an index.
    pub parent: Option<usize>,
}

/// One drawing command, in page space: points, y down from the MediaBox's top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Move([f64; 2]),
    Line([f64; 2]),
    /// Two control points, then the end point.
    Curve([f64; 2], [f64; 2], [f64; 2]),
    Close,
}

/// A colour as the content sets it.
#[derive(Debug, Clone, PartialEq)]
pub struct Color {
    /// The colour space's family: `DeviceGray`, `DeviceRGB`, `DeviceCMYK`, `Separation`,
    /// `DeviceN`, `ICCBased`, `Lab`, `Indexed`, `Pattern`, `CalRGB`, `CalGray`.
    pub space: String,
    /// The colourants of a Separation or DeviceN space (`Cut`, `Crease`, `PANTONE 301 C`…), or
    /// the pattern's resource name for a Pattern.
    pub names: Vec<String>,
    /// The components as set (tints for Separation and DeviceN, 0 to 1).
    pub components: Vec<f32>,
    /// What it looks like, when this reader can work it out (device spaces, ICC by its number
    /// of components, Separation and DeviceN through an exponential tint transform).
    pub rgb: Option<[f32; 3]>,
    /// The constant alpha (`CA` / `ca`) in effect.
    pub alpha: f32,
}

/// How a path is stroked.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub color: Color,
    /// The width in page points (the line width scaled by the transform).
    pub width: f64,
    /// Dash and gap lengths in page points; empty for a solid line.
    pub dash: Vec<f64>,
    pub dash_phase: f64,
    /// 0 butt, 1 round, 2 projecting square.
    pub cap: u8,
    /// 0 miter, 1 round, 2 bevel.
    pub join: u8,
    pub miter_limit: f64,
}

/// A painted path.
#[derive(Debug, Clone, PartialEq)]
pub struct PathItem {
    pub segments: Vec<Segment>,
    /// The layers it is drawn in, outermost first (indices into [`Geometry::layers`]); a layer
    /// membership dictionary (`OCMD`) contributes each of its groups.
    pub layers: Vec<usize>,
    /// Whether every layer it is in is on (and its membership dictionaries say so).
    pub visible: bool,
    pub fill: Option<Color>,
    /// Filled with the even-odd rule (`f*`, `B*`, `b*`).
    pub even_odd: bool,
    pub stroke: Option<Stroke>,
}

/// One page's vector art.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    pub page: usize,
    /// The page's boxes in page space (left, top, right, bottom); missing ones default as the
    /// spec says (CropBox to MediaBox, the others to the CropBox).
    pub media: [f64; 4],
    pub crop: [f64; 4],
    pub trim: [f64; 4],
    pub bleed: [f64; 4],
    pub art: [f64; 4],
    /// `/Rotate` in degrees (not applied to the coordinates).
    pub rotate: i32,
    pub layers: Vec<Layer>,
    pub paths: Vec<PathItem>,
    /// Images met (XObjects and inline), never decoded.
    pub images: usize,
    /// What was skipped: unreadable streams, forms nested too deep.
    pub warnings: Vec<String>,
}

/// A PDF document opened for its geometry.
pub struct PdfFile {
    pdf: Pdf,
    /// The output intent's CMYK profile (ICC), when the catalog names one (PDF/X does).
    pub output_profile: Option<Vec<u8>>,
    cmyk: Cmyk,
}

impl PdfFile {
    pub fn from_data(data: Arc<Vec<u8>>) -> Result<Self, PdfError> {
        Self::from_data_with(data, None)
    }

    /// Opens a document whose DeviceCMYK is seen through `cmyk_profile` (ICC) when it names no
    /// output intent of its own; without either, CMYK is converted by the naive formula.
    pub fn from_data_with(data: Arc<Vec<u8>>, cmyk_profile: Option<&[u8]>) -> Result<Self, PdfError> {
        let pdf = Pdf::new(data).map_err(|_| PdfError::NotPdf)?;
        let output_profile = output_profile(&pdf);
        let cmyk = output_profile.as_deref().or(cmyk_profile).and_then(Cmyk::from_icc).unwrap_or_default();
        Ok(PdfFile { pdf, output_profile, cmyk })
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// The document's optional-content groups, in their `/OCGs` order, and the map from their
    /// object ids.
    fn layers(&self) -> (Vec<Layer>, HashMap<ObjectIdentifier, usize>) {
        let mut layers = Vec::new();
        let mut index = HashMap::new();
        let Some(root) = self.pdf.xref().get::<Dict<'_>>(self.pdf.xref().root_id()) else { return (layers, index) };
        let Some(oc) = root.get::<Dict<'_>>("OCProperties") else { return (layers, index) };
        if let Some(ocgs) = oc.get::<Array<'_>>("OCGs") {
            for item in ocgs.raw_iter() {
                let Some(r) = item.as_obj_ref() else { continue };
                let id: ObjectIdentifier = r.into();
                let name = self.pdf.xref().get::<Dict<'_>>(id).and_then(|d| text(&d, "Name")).unwrap_or_default();
                index.insert(id, layers.len());
                layers.push(Layer { name, on: true, parent: None });
            }
        }
        if let Some(config) = oc.get::<Dict<'_>>("D") {
            if config.get::<Name<'_>>("BaseState").is_some_and(|b| b.as_str() == "OFF") {
                layers.iter_mut().for_each(|l| l.on = false);
            }
            for (key, on) in [("ON", true), ("OFF", false)] {
                if let Some(list) = config.get::<Array<'_>>(key) {
                    for item in list.raw_iter() {
                        if let Some(&i) = item.as_obj_ref().and_then(|r| index.get(&r.into())) {
                            layers[i].on = on;
                        }
                    }
                }
            }
            // `/Order`: a group followed by an array holds that array's groups under it.
            fn order(list: &Array<'_>, parent: Option<usize>, index: &HashMap<ObjectIdentifier, usize>, layers: &mut [Layer], depth: usize) {
                let mut last = None;
                for item in list.raw_iter() {
                    if let Some(&i) = item.as_obj_ref().and_then(|r| index.get(&r.into())) {
                        layers[i].parent = parent;
                        last = Some(i);
                    } else if let hayro_syntax::object::MaybeRef::NotRef(Object::Array(inner)) = item
                        && depth < 32
                    {
                        order(&inner, last.or(parent), index, layers, depth + 1);
                    }
                }
            }
            if let Some(list) = config.get::<Array<'_>>("Order") {
                order(&list, None, &index, &mut layers, 0);
            }
        }
        (layers, index)
    }

    /// Page `page`'s vector art.
    pub fn geometry(&self, page: usize) -> Result<Geometry, PdfError> {
        let p = self.pdf.pages().get(page).ok_or(PdfError::NoPage(page))?;
        let (layers, index) = self.layers();
        let raw = p.raw();
        // MediaBox, CropBox, Rotate and Resources may be inherited from the page tree: they come
        // from hayro's page, which resolves that. `/UserUnit` (Illustrator's artboards over 5 m)
        // scales user space; page space is kept in points.
        let unit = raw.get::<f64>("UserUnit").filter(|u| u.is_finite() && *u > 0.0).unwrap_or(1.0);
        let media_box = p.media_box();
        let (mx, my) = (media_box.x0, media_box.y1);
        let to_page = |r: [f64; 4]| [(r[0] - mx) * unit, (my - r[3]) * unit, (r[2] - mx) * unit, (my - r[1]) * unit];
        let boxed = |key: &str| -> Option<[f64; 4]> {
            let v: Vec<f64> = raw.get::<Array<'_>>(key)?.iter::<f64>().collect();
            (v.len() == 4).then(|| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
        };
        let media = [media_box.x0, media_box.y0, media_box.x1, media_box.y1];
        let c = p.crop_box();
        let crop = [c.x0, c.y0, c.x1, c.y1];
        let mut out = Geometry {
            page,
            media: to_page(media),
            crop: to_page(crop),
            trim: to_page(boxed("TrimBox").unwrap_or(crop)),
            bleed: to_page(boxed("BleedBox").unwrap_or(crop)),
            art: to_page(boxed("ArtBox").unwrap_or(crop)),
            rotate: match p.rotation() {
                hayro_syntax::page::Rotation::None => 0,
                hayro_syntax::page::Rotation::Horizontal => 90,
                hayro_syntax::page::Rotation::Flipped => 180,
                hayro_syntax::page::Rotation::FlippedHorizontal => 270,
            },
            layers,
            paths: Vec::new(),
            images: 0,
            warnings: Vec::new(),
        };
        let off: Vec<bool> = out.layers.iter().map(|l| !l.on).collect();
        let resources = p.resources().clone();
        // User space to page space: y flipped about the MediaBox, in points.
        let base = [unit, 0.0, 0.0, -unit, -mx * unit, my * unit];
        let mut walk = Walk { index: &index, off: &off, out: &mut out, cmyk: &self.cmyk, profiles: RefCell::default(), forms: Vec::new(), ops: 0 };
        let state = State { ctm: base, ..State::default() };
        walk.content(p.page_stream().unwrap_or_default(), &resources, state, &mut Vec::new(), 0);
        Ok(out)
    }
}

/// The catalog's first output intent with a CMYK profile (`/OutputIntents [<< /DestOutputProfile
/// stream >>]`, the profile's `/N` 4): the press a PDF/X file was made for.
fn output_profile(pdf: &Pdf) -> Option<Vec<u8>> {
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())?;
    let intents = catalog.get::<Array<'_>>("OutputIntents")?;
    intents.iter::<Dict<'_>>().find_map(|intent| {
        let profile = intent.get::<Stream<'_>>("DestOutputProfile")?;
        (profile.dict().get::<i32>("N") == Some(4)).then(|| profile.decoded().ok().map(|d| d.to_vec())).flatten()
    })
}

fn text(d: &Dict<'_>, key: &str) -> Option<String> {
    let s = d.get::<hayro_syntax::object::String<'_>>(key)?;
    let bytes: &[u8] = &s;
    // Text strings are PDFDocEncoding or UTF-16 with a byte order mark.
    Some(if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>())
    } else {
        bytes.iter().map(|&b| b as char).collect()
    })
}

/// A name's text: UTF-8, else Latin-1 (`Name::as_str` gives one placeholder for every name that
/// is not UTF-8, so two such spot colours would merge).
fn name_text(n: &Name<'_>) -> String {
    let bytes: &[u8] = n.as_ref();
    std::str::from_utf8(bytes).map_or_else(|_| bytes.iter().map(|&b| b as char).collect(), str::to_string)
}

type Matrix = [f64; 6];

fn concat(m: Matrix, n: Matrix) -> Matrix {
    // `m` then `n` (row vectors: p · m · n).
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

fn apply(m: &Matrix, x: f64, y: f64) -> [f64; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

/// A Separation or DeviceN tint as components of the alternate space: C0 at no tint, C1 at full,
/// mixed by the tint raised to N.
#[derive(Debug, Clone, PartialEq)]
struct Tint {
    c0: Vec<f32>,
    c1: Vec<f32>,
    n: f32,
    alternate: Box<Space>,
}

/// A colour space as far as this reader needs it.
#[derive(Debug, Clone, PartialEq)]
struct Space {
    family: String,
    names: Vec<String>,
    /// An exponential (type 2) tint transform into the alternate space.
    tint: Option<Tint>,
    /// For ICCBased: its number of components.
    n: usize,
    /// For an ICCBased CMYK space: its own profile, when it reads.
    cmyk: Option<Cmyk>,
}

impl Space {
    fn device(family: &str) -> Self {
        let n = match family {
            "DeviceRGB" | "CalRGB" | "Lab" => 3,
            "DeviceCMYK" => 4,
            _ => 1,
        };
        Space { family: family.to_string(), names: Vec::new(), tint: None, n, cmyk: None }
    }

    /// The colour space's initial colour (ISO 32000-2 §8.6.5.6): black, or a full tint.
    fn initial(&self) -> Vec<f32> {
        match self.family.as_str() {
            "DeviceCMYK" => vec![0.0, 0.0, 0.0, 1.0],
            "Separation" | "DeviceN" => vec![1.0; self.names.len().max(1)],
            "Pattern" => Vec::new(),
            _ => vec![0.0; self.n.max(1)],
        }
    }

    /// What the colour looks like: DeviceCMYK through `device_cmyk` (the output intent's profile,
    /// or the naive formula), an ICCBased CMYK space through its own profile.
    fn rgb(&self, c: &[f32], device_cmyk: &Cmyk) -> Option<[f32; 3]> {
        let cmyk = |via: &Cmyk| (c.len() >= 4).then(|| via.rgb([c[0], c[1], c[2], c[3]]));
        match (self.family.as_str(), self.n) {
            ("DeviceGray" | "CalGray", _) | ("ICCBased", 1) => c.first().map(|&g| [g; 3]),
            ("DeviceRGB" | "CalRGB", _) | ("ICCBased", 3) => (c.len() >= 3).then(|| [c[0], c[1], c[2]]),
            ("DeviceCMYK", _) => cmyk(device_cmyk),
            ("ICCBased", 4) => cmyk(self.cmyk.as_ref().unwrap_or(device_cmyk)),
            ("Separation" | "DeviceN", _) => {
                let tint = self.tint.as_ref()?;
                // An exponential tint transform of the first colourant's tint.
                let t = c.first().copied().unwrap_or(1.0).clamp(0.0, 1.0).powf(tint.n);
                let alt: Vec<f32> = tint.c0.iter().zip(&tint.c1).map(|(a, b)| a + (b - a) * t).collect();
                tint.alternate.rgb(&alt, device_cmyk)
            }
            _ => None,
        }
    }
}

/// The graphics state this reader keeps.
#[derive(Debug, Clone)]
struct State {
    ctm: Matrix,
    stroke_space: Space,
    stroke: Vec<f32>,
    fill_space: Space,
    fill: Vec<f32>,
    width: f64,
    dash: Vec<f64>,
    phase: f64,
    cap: u8,
    join: u8,
    miter: f64,
    stroke_alpha: f32,
    fill_alpha: f32,
    /// The pattern a Pattern colour space paints with (its resource name).
    stroke_pattern: Option<String>,
    fill_pattern: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            stroke_space: Space::device("DeviceGray"),
            stroke: vec![0.0],
            fill_space: Space::device("DeviceGray"),
            fill: vec![0.0],
            width: 1.0,
            dash: Vec::new(),
            phase: 0.0,
            cap: 0,
            join: 0,
            miter: 10.0,
            stroke_alpha: 1.0,
            fill_alpha: 1.0,
            stroke_pattern: None,
            fill_pattern: None,
        }
    }
}

/// Where a marked-content block puts what is inside it: the layers it adds, and whether they
/// are on.
#[derive(Debug, Clone)]
struct Mark {
    layers: Vec<usize>,
    visible: bool,
}

impl Default for Mark {
    /// Marked content that names no layer this reader knows: shown.
    fn default() -> Self {
        Mark { layers: Vec::new(), visible: true }
    }
}

/// Forms nest at most this deep.
const MAX_DEPTH: usize = 16;

/// The most operators read on one page, forms included.
const MAX_OPS: usize = 50_000_000;

struct Walk<'b> {
    index: &'b HashMap<ObjectIdentifier, usize>,
    off: &'b [bool],
    out: &'b mut Geometry,
    /// How DeviceCMYK looks: the output intent's profile, the caller's, or the naive formula.
    cmyk: &'b Cmyk,
    /// ICC profiles already read, by stream.
    profiles: RefCell<HashMap<ObjectIdentifier, Option<Cmyk>>>,
    /// The forms being drawn, outermost first.
    forms: Vec<ObjectIdentifier>,
    ops: usize,
}

impl Walk<'_> {
    /// The layers and visibility an optional-content dictionary (a group or a membership
    /// dictionary) stands for.
    fn membership(&self, id: Option<ObjectIdentifier>, d: &Dict<'_>) -> Mark {
        if d.get::<Name<'_>>("Type").is_some_and(|t| t.as_str() == "OCMD") {
            let mut ids: Vec<usize> = Vec::new();
            if let Some(list) = d.get::<Array<'_>>("OCGs") {
                ids.extend(list.raw_iter().filter_map(|i| i.as_obj_ref()).filter_map(|r| self.index.get(&r.into()).copied()));
            } else if let Some(&i) = d.get_ref("OCGs").and_then(|r| self.index.get(&r.into())) {
                ids.push(i);
            }
            let on = |i: &usize| !self.off.get(*i).copied().unwrap_or(false);
            let visible = ids.is_empty()
                || match d.get::<Name<'_>>("P").as_ref().map(|n| n.as_str()) {
                    Some("AllOn") => ids.iter().all(on),
                    Some("AnyOff") => ids.iter().any(|i| !on(i)),
                    Some("AllOff") => ids.iter().all(|i| !on(i)),
                    _ => ids.iter().any(on),
                };
            return Mark { layers: ids, visible };
        }
        match id.and_then(|id| self.index.get(&id)) {
            Some(&i) => Mark { layers: vec![i], visible: !self.off.get(i).copied().unwrap_or(false) },
            None => Mark::default(),
        }
    }

    fn color_space(&self, o: &Object<'_>, depth: usize) -> Space {
        match o {
            Object::Name(n) => Space::device(&name_text(n)),
            Object::Array(a) => {
                let items: Vec<Object<'_>> = a.iter::<Object<'_>>().collect();
                let family = match items.first() {
                    Some(Object::Name(n)) => name_text(n),
                    _ => return Space::device("DeviceGray"),
                };
                let name_of = |o: &Object<'_>| match o {
                    Object::Name(n) => Some(name_text(n)),
                    _ => None,
                };
                match family.as_str() {
                    "Separation" | "DeviceN" => {
                        let names = match items.get(1) {
                            Some(Object::Array(list)) => list.iter::<Object<'_>>().filter_map(|o| name_of(&o)).collect(),
                            Some(o) => name_of(o).into_iter().collect(),
                            None => Vec::new(),
                        };
                        let alternate = items.get(2).filter(|_| depth < 4).map(|o| self.color_space(o, depth + 1));
                        let function = match items.get(3) {
                            Some(Object::Dict(d)) => Some(d.clone()),
                            Some(Object::Stream(s)) => Some(s.dict().clone()),
                            _ => None,
                        };
                        let tint = function.filter(|f| f.get::<i32>("FunctionType") == Some(2)).and_then(|f| {
                            let c0: Vec<f32> = f.get::<Array<'_>>("C0").map(|a| a.iter::<f32>().collect()).unwrap_or_else(|| vec![0.0]);
                            let c1: Vec<f32> = f.get::<Array<'_>>("C1").map(|a| a.iter::<f32>().collect()).unwrap_or_else(|| vec![1.0]);
                            Some(Tint { c0, c1, n: f.get::<f32>("N").unwrap_or(1.0), alternate: Box::new(alternate.clone()?) })
                        });
                        let n = names.len().max(1);
                        Space { family, names, tint, n, cmyk: None }
                    }
                    "ICCBased" => {
                        let (n, cmyk) = match items.get(1) {
                            Some(Object::Stream(s)) => {
                                let n = s.dict().get::<usize>("N").unwrap_or(3);
                                (n, if n == 4 { self.profile(s) } else { None })
                            }
                            _ => (3, None),
                        };
                        Space { family, names: Vec::new(), tint: None, n, cmyk }
                    }
                    "Indexed" | "Pattern" | "Lab" | "CalRGB" | "CalGray" => Space::device(&family),
                    _ => Space::device(&family),
                }
            }
            _ => Space::device("DeviceGray"),
        }
    }

    fn named_space(&self, resources: &Resources<'_>, name: &[u8]) -> Space {
        match name {
            b"DeviceGray" | b"G" => Space::device("DeviceGray"),
            b"DeviceRGB" | b"RGB" => Space::device("DeviceRGB"),
            b"DeviceCMYK" | b"CMYK" => Space::device("DeviceCMYK"),
            b"Pattern" => Space::device("Pattern"),
            _ => resources.color_spaces.get::<Object<'_>>(name).map_or_else(|| Space::device("DeviceGray"), |o| self.color_space(&o, 0)),
        }
    }

    /// An ICC profile stream as a CMYK converter, read once per stream.
    fn profile(&self, s: &Stream<'_>) -> Option<Cmyk> {
        let id = s.obj_id();
        if let Some(cached) = self.profiles.borrow().get(&id) {
            return cached.clone();
        }
        let cmyk = s.decoded().ok().and_then(|bytes| Cmyk::from_icc(&bytes));
        self.profiles.borrow_mut().insert(id, cmyk.clone());
        cmyk
    }

    fn color(&self, space: &Space, components: &[f32], pattern: Option<String>, alpha: f32) -> Color {
        Color {
            space: space.family.clone(),
            names: pattern.map_or_else(|| space.names.clone(), |p| vec![p]),
            components: components.to_vec(),
            rgb: space.rgb(components, self.cmyk),
            alpha,
        }
    }

    /// Interprets a content stream with its resources.
    fn content(&mut self, data: &[u8], resources: &Resources<'_>, mut gs: State, marks: &mut Vec<Mark>, depth: usize) {
        let properties = &resources.properties;
        let mut stack: Vec<State> = Vec::new();
        let mut path: Vec<Segment> = Vec::new();
        let mut start = [0.0, 0.0];
        let mut current = [0.0, 0.0];
        let base_marks = marks.len();
        let mut iter = UntypedIter::new(data);
        while let Some(op) = iter.next() {
            // A budget on the whole page, so a broken or hostile file cannot keep the reader busy.
            self.ops += 1;
            if self.ops > MAX_OPS {
                if self.ops == MAX_OPS + 1 {
                    self.out.warnings.push(format!("stopped after {MAX_OPS} operators"));
                }
                break;
            }
            let args: Vec<Object<'_>> = op.operands().cloned().collect();
            let num = |i: usize| -> f64 {
                match args.get(i) {
                    Some(Object::Number(n)) => n.as_f64(),
                    _ => 0.0,
                }
            };
            let nums = || -> Vec<f32> {
                args.iter()
                    .filter_map(|o| match o {
                        Object::Number(n) => Some(n.as_f64() as f32),
                        _ => None,
                    })
                    .collect()
            };
            let name = |i: usize| -> Option<Vec<u8>> {
                match args.get(i) {
                    Some(Object::Name(n)) => Some(n.as_ref().to_vec()),
                    _ => None,
                }
            };
            let last_name = || args.last().and_then(|o| if let Object::Name(n) = o { Some(name_text(n)) } else { None });
            let point = |x: f64, y: f64| apply(&gs.ctm, x, y);
            match &**op.operator {
                b"q" => stack.push(gs.clone()),
                b"Q" => {
                    if let Some(s) = stack.pop() {
                        gs = s;
                    }
                }
                b"cm" => gs.ctm = concat([num(0), num(1), num(2), num(3), num(4), num(5)], gs.ctm),
                b"w" => gs.width = num(0),
                b"J" => gs.cap = num(0) as u8,
                b"j" => gs.join = num(0) as u8,
                b"M" => gs.miter = num(0),
                b"d" => {
                    gs.dash = match args.first() {
                        Some(Object::Array(a)) => a.iter::<f64>().collect(),
                        _ => Vec::new(),
                    };
                    gs.phase = num(1);
                }
                b"gs" => {
                    if let Some(g) = name(0).and_then(|n| resources.ext_g_states.get::<Dict<'_>>(n.as_slice())) {
                        if let Some(w) = g.get::<f64>("LW") {
                            gs.width = w;
                        }
                        if let Some(c) = g.get::<u8>("LC") {
                            gs.cap = c;
                        }
                        if let Some(j) = g.get::<u8>("LJ") {
                            gs.join = j;
                        }
                        if let Some(m) = g.get::<f64>("ML") {
                            gs.miter = m;
                        }
                        if let Some(d) = g.get::<Array<'_>>("D") {
                            let parts: Vec<Object<'_>> = d.iter::<Object<'_>>().collect();
                            if let Some(Object::Array(a)) = parts.first() {
                                gs.dash = a.iter::<f64>().collect();
                            }
                            if let Some(Object::Number(p)) = parts.get(1) {
                                gs.phase = p.as_f64();
                            }
                        }
                        if let Some(a) = g.get::<f32>("CA") {
                            gs.stroke_alpha = a;
                        }
                        if let Some(a) = g.get::<f32>("ca") {
                            gs.fill_alpha = a;
                        }
                    }
                }
                // Colours: spaces, then components (a pattern's name last for Pattern spaces).
                b"CS" | b"cs" => {
                    let space = name(0).map_or_else(|| Space::device("DeviceGray"), |n| self.named_space(resources, &n));
                    let initial = space.initial();
                    if &**op.operator == b"CS" {
                        (gs.stroke_space, gs.stroke, gs.stroke_pattern) = (space, initial, None);
                    } else {
                        (gs.fill_space, gs.fill, gs.fill_pattern) = (space, initial, None);
                    }
                }
                b"SC" | b"SCN" => {
                    gs.stroke = nums();
                    gs.stroke_pattern = last_name();
                }
                b"sc" | b"scn" => {
                    gs.fill = nums();
                    gs.fill_pattern = last_name();
                }
                b"G" | b"RG" | b"K" | b"g" | b"rg" | b"k" => {
                    let family = match &**op.operator {
                        b"G" | b"g" => "DeviceGray",
                        b"RG" | b"rg" => "DeviceRGB",
                        _ => "DeviceCMYK",
                    };
                    if op.operator.iter().all(u8::is_ascii_uppercase) {
                        (gs.stroke_space, gs.stroke, gs.stroke_pattern) = (Space::device(family), nums(), None);
                    } else {
                        (gs.fill_space, gs.fill, gs.fill_pattern) = (Space::device(family), nums(), None);
                    }
                }
                // Path construction, in page space as it is built (the transform cannot change
                // inside a path object).
                b"m" => {
                    current = point(num(0), num(1));
                    start = current;
                    path.push(Segment::Move(current));
                }
                b"l" => {
                    current = point(num(0), num(1));
                    path.push(Segment::Line(current));
                }
                b"c" => {
                    let (a, b) = (point(num(0), num(1)), point(num(2), num(3)));
                    current = point(num(4), num(5));
                    path.push(Segment::Curve(a, b, current));
                }
                b"v" => {
                    let b = point(num(0), num(1));
                    let a = current;
                    current = point(num(2), num(3));
                    path.push(Segment::Curve(a, b, current));
                }
                b"y" => {
                    let a = point(num(0), num(1));
                    current = point(num(2), num(3));
                    path.push(Segment::Curve(a, current, current));
                }
                b"h" => {
                    path.push(Segment::Close);
                    current = start;
                }
                b"re" => {
                    let (x, y, w, h) = (num(0), num(1), num(2), num(3));
                    let corners = [point(x, y), point(x + w, y), point(x + w, y + h), point(x, y + h)];
                    path.push(Segment::Move(corners[0]));
                    path.extend(corners[1..].iter().map(|&p| Segment::Line(p)));
                    path.push(Segment::Close);
                    current = corners[0];
                    start = current;
                }
                // Clipping paths are not art: `W n` paints nothing and is skipped below.
                b"W" | b"W*" => {}
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    let o: &[u8] = op.operator;
                    if matches!(o, b"s" | b"b" | b"b*") && path.last() != Some(&Segment::Close) {
                        path.push(Segment::Close);
                    }
                    let segments = std::mem::take(&mut path);
                    if o == b"n" || segments.len() < 2 {
                        continue;
                    }
                    let stroked = matches!(o, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
                    let filled = matches!(o, b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*");
                    // Widths and dashes in page points: scaled by the transform's mean scale.
                    let scale = (gs.ctm[0] * gs.ctm[3] - gs.ctm[1] * gs.ctm[2]).abs().sqrt();
                    let stroke = stroked.then(|| Stroke {
                        color: self.color(&gs.stroke_space, &gs.stroke, gs.stroke_pattern.clone(), gs.stroke_alpha),
                        // A zero width is the thinnest line the device can draw.
                        width: gs.width * scale,
                        dash: gs.dash.iter().map(|d| d * scale).collect(),
                        dash_phase: gs.phase * scale,
                        cap: gs.cap,
                        join: gs.join,
                        miter_limit: gs.miter,
                    });
                    let fill = filled.then(|| self.color(&gs.fill_space, &gs.fill, gs.fill_pattern.clone(), gs.fill_alpha));
                    let layers = marks.iter().flat_map(|m| m.layers.iter().copied()).collect();
                    let visible = marks.iter().all(|m| m.visible);
                    self.out.paths.push(PathItem { segments, layers, visible, fill, even_odd: o.ends_with(b"*"), stroke });
                }
                // Marked content: `/OC /name BDC` (or an inline dictionary) opens a layer.
                b"BDC" => {
                    let mark = if name(0).as_deref() == Some(&b"OC"[..]) {
                        match args.get(1) {
                            Some(Object::Name(n)) => {
                                let id = properties.get_ref(n.as_ref()).map(Into::into);
                                properties.get::<Dict<'_>>(n.as_ref()).map(|d| self.membership(id, &d)).unwrap_or_default()
                            }
                            Some(Object::Dict(d)) => self.membership(None, d),
                            _ => Mark::default(),
                        }
                    } else {
                        Mark::default()
                    };
                    marks.push(mark);
                }
                b"BMC" => marks.push(Mark::default()),
                b"EMC" => {
                    if marks.len() > base_marks {
                        marks.pop();
                    }
                }
                b"BI" => self.out.images += 1,
                b"Do" => {
                    let Some(n) = name(0) else { continue };
                    let Some(xobject) = resources.x_objects.get::<Stream<'_>>(n.as_slice()) else {
                        self.out.warnings.push(format!("XObject {} not found", String::from_utf8_lossy(&n)));
                        continue;
                    };
                    let id: Option<ObjectIdentifier> = resources.x_objects.get_ref(n.as_slice()).map(Into::into);
                    let dict = xobject.dict().clone();
                    // An XObject's own `/OC` puts it in a layer too.
                    let own = dict.get::<Dict<'_>>("OC").map(|d| self.membership(dict.get_ref("OC").map(Into::into), &d));
                    if dict.get::<Name<'_>>("Subtype").is_some_and(|s| s.as_str() == "Image") {
                        self.out.images += 1;
                        continue;
                    }
                    let label = String::from_utf8_lossy(&n).into_owned();
                    if depth >= MAX_DEPTH {
                        self.out.warnings.push(format!("a form nested more than {MAX_DEPTH} deep was skipped"));
                        continue;
                    }
                    // A form that draws itself (directly or through others) is drawn once.
                    if id.is_some_and(|id| self.forms.contains(&id)) {
                        self.out.warnings.push(format!("form {label} draws itself; the repeat was skipped"));
                        continue;
                    }
                    let Ok(data) = xobject.decoded() else {
                        self.out.warnings.push(format!("form {label}: content not readable"));
                        continue;
                    };
                    let matrix: Vec<f64> = dict.get::<Array<'_>>("Matrix").map(|a| a.iter::<f64>().collect()).unwrap_or_default();
                    let mut inner = gs.clone();
                    if matrix.len() == 6 {
                        inner.ctm = concat([matrix[0], matrix[1], matrix[2], matrix[3], matrix[4], matrix[5]], gs.ctm);
                    }
                    let res = dict.get::<Dict<'_>>("Resources").map_or_else(|| resources.clone(), Resources::new);
                    let pushed = own.is_some();
                    if let Some(m) = own {
                        marks.push(m);
                    }
                    if let Some(id) = id {
                        self.forms.push(id);
                    }
                    self.content(&data, &res, inner, marks, depth + 1);
                    if id.is_some() {
                        self.forms.pop();
                    }
                    if pushed {
                        marks.pop();
                    }
                }
                _ => {}
            }
        }
        marks.truncate(base_marks);
    }
}

/// `segments` with every curve replaced by straight lines within `tolerance` points of it.
pub fn flatten(segments: &[Segment], tolerance: f64) -> Vec<Segment> {
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 { tolerance } else { 0.1 };
    let mut out = Vec::with_capacity(segments.len());
    let mut current = [0.0, 0.0];
    let mut start = [0.0, 0.0];
    for s in segments {
        match *s {
            Segment::Curve(a, b, p) => {
                // Steps from the control polygon's deviation (Wang's bound).
                let dd = |u: [f64; 2], v: [f64; 2], w: [f64; 2]| ((u[0] - 2.0 * v[0] + w[0]).powi(2) + (u[1] - 2.0 * v[1] + w[1]).powi(2)).sqrt();
                let m = dd(current, a, b).max(dd(a, b, p));
                let n = ((0.75 * m / tolerance).sqrt().ceil() as usize).clamp(1, 1000);
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let u = 1.0 - t;
                    let f = |k: usize| u * u * u * current[k] + 3.0 * u * u * t * a[k] + 3.0 * u * t * t * b[k] + t * t * t * p[k];
                    out.push(Segment::Line([f(0), f(1)]));
                }
                current = p;
            }
            Segment::Move(p) => {
                out.push(*s);
                (current, start) = (p, p);
            }
            Segment::Line(p) => {
                out.push(*s);
                current = p;
            }
            Segment::Close => {
                out.push(*s);
                current = start;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PDF from its objects' bodies (object `i + 1` is `bodies[i]`), with a correct xref.
    fn pdf(bodies: &[&str]) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in bodies.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", bodies.len() + 1).bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", bodies.len() + 1).bytes());
        out
    }

    fn stream(dict: &str, data: &str) -> String {
        format!("<< {dict} /Length {} >>\nstream\n{data}\nendstream", data.len())
    }

    /// A stroke on a layer that is off, in a spot colour with a tint transform, dashed; and a
    /// stroke in a form scaled 2×.
    #[test]
    fn paths_keep_their_layer_spot_colour_and_dash() {
        let content = "q /OC /L1 BDC /CS0 CS 1 SCN 2 w [3 1] 0 d 10 10 m 20 10 l S EMC Q /Fm Do";
        let form = stream("/Type /XObject /Subtype /Form /BBox [0 0 50 50] /Matrix [2 0 0 2 0 0]", "0 0 m 10 0 l S");
        let bodies = [
            "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D << /OFF [5 0 R] /Order [5 0 R] >> >> >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /TrimBox [10 10 190 90] /Contents 4 0 R /Resources << /Properties << /L1 5 0 R >> /ColorSpace << /CS0 [/Separation /Cut /DeviceCMYK 6 0 R] >> /XObject << /Fm 7 0 R >> >> >>".to_string(),
            stream("", content),
            "<< /Type /OCG /Name (Dieline) >>".to_string(),
            "<< /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 1 1 0] /N 1 >>".to_string(),
            form,
        ];
        let bodies: Vec<&str> = bodies.iter().map(String::as_str).collect();
        let file = PdfFile::from_data(Arc::new(pdf(&bodies))).unwrap();
        let g = file.geometry(0).unwrap();
        assert_eq!(g.layers, [Layer { name: "Dieline".into(), on: false, parent: None }]);
        assert_eq!(g.trim, [10.0, 10.0, 190.0, 90.0]);
        let [cut, form] = &g.paths[..] else { panic!("{:?}", g.paths) };
        assert_eq!((cut.layers.as_slice(), cut.visible), (&[0][..], false));
        assert_eq!(cut.segments, [Segment::Move([10.0, 90.0]), Segment::Line([20.0, 90.0])]);
        let s = cut.stroke.as_ref().unwrap();
        assert_eq!((s.color.space.as_str(), s.color.names.as_slice(), s.color.rgb), ("Separation", &["Cut".to_string()][..], Some([1.0, 0.0, 0.0])));
        assert_eq!((s.width, s.dash.as_slice()), (2.0, &[3.0, 1.0][..]));
        // The form: its matrix doubles the line and its width; it is on no layer.
        assert_eq!(form.segments, [Segment::Move([0.0, 100.0]), Segment::Line([20.0, 100.0])]);
        assert_eq!((form.stroke.as_ref().unwrap().width, form.visible, form.layers.len()), (2.0, true, 0));
    }

    /// Resources, CropBox and Rotate inherited from the page tree; an inline image; a pattern set
    /// inside `q … Q` gone after it; a spot colour named in Latin-1; a form that draws itself.
    #[test]
    fn inherited_resources_inline_images_patterns_and_odd_names() {
        let content = "0 0 1 0 k q /Pattern cs /P0 scn Q 0 0 m 10 0 l 10 10 l f /CS0 CS 1 SCN 0 0 m 5 5 l S BI /W 1 /H 1 /CS /G /BPC 8 ID \u{0} EI /Fm Do";
        // Two forms that draw each other.
        let form = stream("/Type /XObject /Subtype /Form /BBox [0 0 50 50] /Resources << /XObject << /Fb 7 0 R >> >>", "/Fb Do 0 0 m 1 1 l S");
        let other = stream("/Type /XObject /Subtype /Form /BBox [0 0 50 50] /Resources << /XObject << /Fa 5 0 R >> >>", "/Fa Do 0 0 m 2 2 l S");
        let bodies = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /CropBox [5 5 95 45] /Rotate 90 /Resources << /ColorSpace << /CS0 [/Separation /Stanzl#F6sung /DeviceCMYK 6 0 R] >> /XObject << /Fm 5 0 R >> >> >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Contents 4 0 R >>".to_string(),
            stream("", content),
            form,
            "<< /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 0 0 1] /N 1 >>".to_string(),
            other,
        ];
        let bodies: Vec<&str> = bodies.iter().map(String::as_str).collect();
        let g = PdfFile::from_data(Arc::new(pdf(&bodies))).unwrap().geometry(0).unwrap();
        assert_eq!((g.crop, g.rotate, g.images), ([5.0, 5.0, 95.0, 45.0], 90, 1));
        let fill = g.paths[0].fill.as_ref().unwrap();
        assert_eq!((fill.space.as_str(), fill.names.len()), ("DeviceCMYK", 0));
        let stroke = g.paths[1].stroke.as_ref().unwrap();
        assert_eq!((stroke.color.space.as_str(), stroke.color.names.as_slice()), ("Separation", &["Stanzlösung".to_string()][..]));
        // Each form is drawn once; the call that would start the loop again is skipped.
        assert_eq!(g.paths.len(), 4);
        // (hayro already refuses to resolve the reference that closes the loop.)
        assert!(g.warnings.iter().any(|w| w.contains("draws itself") || w.contains("not found")), "{:?}", g.warnings);
    }

    #[test]
    fn a_curve_after_a_close_starts_from_the_subpath_start() {
        let path = [Segment::Move([0.0, 0.0]), Segment::Line([10.0, 10.0]), Segment::Close, Segment::Curve([0.0, 0.0], [0.0, 0.0], [0.0, 0.0])];
        let flat = flatten(&path, 0.5);
        assert!(flat[3..].iter().all(|s| *s == Segment::Line([0.0, 0.0])), "{flat:?}");
    }

    #[test]
    fn curves_flatten_within_the_tolerance() {
        let curve = [Segment::Move([0.0, 0.0]), Segment::Curve([0.0, 50.0], [100.0, 50.0], [100.0, 0.0])];
        let flat = flatten(&curve, 0.5);
        assert!(flat.len() > 4 && flat.iter().all(|s| !matches!(s, Segment::Curve(..))));
        assert_eq!(flat.last(), Some(&Segment::Line([100.0, 0.0])));
    }
}
