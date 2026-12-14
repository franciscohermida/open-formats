//! Adobe Illustrator files (`.ai`), read from what Illustrator writes.
//!
//! An `.ai` file is a PDF. Its first page's `/PieceInfo /Illustrator /Private` dictionary holds
//! Illustrator's own editing data in `AIPrivateData1` to `AIPrivateDataN` streams, joined and
//! (since Illustrator CC) Zstandard-compressed behind a `%AI24_ZStandard_Data` marker. That data is
//! a PostScript-like program; [`program`] reads its structure. A file saved "PDF compatible" also
//! has the drawing as an ordinary PDF page, which any PDF renderer can show.

pub use open_formats_color as color;
pub mod png;
pub mod program;
pub mod text;

use std::io::Read as _;

use hayro_syntax::Pdf;
use hayro_syntax::object::{Dict, Stream};

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("not a PDF-based Illustrator file (the PDF does not parse)")]
    NotPdf,
    #[error("no Illustrator data: the first page has no /PieceInfo /Illustrator /Private")]
    NoPrivateData,
    #[error("the Illustrator data is damaged: {0}")]
    Damaged(String),
}

pub type Result<T> = std::result::Result<T, AiError>;

/// The largest editing data read by default, decompressed: a guard against a small file that
/// inflates without end. Real plates go past it (a plan set's run to 500 MB); [`Options::max_data`] raises
/// it.
pub const MAX_DATA: u64 = 256 << 20;

/// How a file is opened.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// The most bytes the editing data may decompress to.
    pub max_data: u64,
}

impl Default for Options {
    fn default() -> Self {
        Options { max_data: MAX_DATA }
    }
}

/// An opened `.ai` file.
pub struct AiFile {
    /// `CreatorVersion` of the private dictionary: Illustrator's major version (30 is 2026).
    pub creator_version: Option<i32>,
    /// `ContainerVersion`, `RoundtripVersion` and `NumBlock` as stored.
    pub container_version: Option<i32>,
    pub roundtrip_version: Option<i32>,
    pub blocks: usize,
    /// Pages and their media boxes (x0, y0, x1, y1), in points.
    pub pages: Vec<[f32; 4]>,
    /// Whether the first page draws anything: a file saved without PDF compatibility has an
    /// empty placeholder page.
    pub pdf_content: bool,
    /// `AIMetaData`: a short PostScript header (creator, bounding box, colour usage).
    pub metadata: Vec<u8>,
    /// The editing data, decompressed.
    pub private: Vec<u8>,
    /// The ICC profile of the document's CMYK, when the PDF part embeds one: an `/ICCBased` space
    /// of four components in the first page's resources, or the catalog's output intent.
    pub cmyk_profile: Option<Vec<u8>>,
}

impl AiFile {
    /// How this file's CMYK looks in sRGB: through its profile, or the naive formula without one.
    pub fn cmyk(&self) -> color::Cmyk {
        self.cmyk_with(None)
    }

    /// As [`AiFile::cmyk`], with `fallback` (an ICC profile) for a file that embeds none:
    /// Illustrator shows such a file in its working CMYK space (U.S. Web Coated (SWOP) v2 by
    /// default in North America).
    pub fn cmyk_with(&self, fallback: Option<&[u8]>) -> color::Cmyk {
        self.cmyk_profile.as_deref().or(fallback).and_then(color::Cmyk::from_icc).unwrap_or_default()
    }
}

/// A four-component ICC profile from the first page's colour spaces or the output intents.
fn cmyk_profile(pdf: &Pdf) -> Option<Vec<u8>> {
    let icc = |stream: Stream<'_>| (stream.dict().get::<i32>(b"N") == Some(4)).then(|| stream.decoded().ok().map(|d| d.to_vec())).flatten();
    let spaces = pdf.pages().first().map(|p| p.resources().color_spaces.clone()).unwrap_or_default();
    let from_page = spaces.keys().collect::<Vec<_>>().into_iter().find_map(|key| {
        let space = spaces.get::<hayro_syntax::object::Array<'_>>(key.as_ref())?;
        let mut items = space.iter::<hayro_syntax::object::Object<'_>>();
        match (items.next(), items.next()) {
            (Some(hayro_syntax::object::Object::Name(n)), Some(hayro_syntax::object::Object::Stream(s))) if n.as_ref() == b"ICCBased" => icc(s),
            _ => None,
        }
    });
    from_page.or_else(|| {
        let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())?;
        let intents = catalog.get::<hayro_syntax::object::Array<'_>>(b"OutputIntents")?;
        intents.iter::<Dict<'_>>().find_map(|intent| icc(intent.get::<Stream<'_>>(b"DestOutputProfile")?))
    })
}

impl AiFile {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Self::from_data(std::sync::Arc::new(bytes.to_vec()), Options::default())
    }

    /// Opens a file held in shared memory (the caller can keep it for the PDF part without a
    /// second copy), with `options`.
    pub fn from_data(data: std::sync::Arc<Vec<u8>>, options: Options) -> Result<Self> {
        let max = options.max_data;
        let pdf = Pdf::new(data).map_err(|_| AiError::NotPdf)?;
        let pages: Vec<[f32; 4]> = pdf
            .pages()
            .iter()
            .map(|p| {
                let r = p.media_box();
                [r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32]
            })
            .collect();
        let first = pdf.pages().first().ok_or(AiError::NoPrivateData)?;
        let pdf_content = first.page_stream().is_some_and(|s| s.iter().any(|b| !b.is_ascii_whitespace()));
        let private: Dict<'_> = first
            .raw()
            .get::<Dict<'_>>(b"PieceInfo")
            .and_then(|p| p.get::<Dict<'_>>(b"Illustrator"))
            .and_then(|i| i.get::<Dict<'_>>(b"Private"))
            .ok_or(AiError::NoPrivateData)?;
        let int = |key: &[u8]| private.get::<i32>(key);
        let blocks = int(b"NumBlock").unwrap_or(0).max(0) as usize;
        let mut joined = Vec::new();
        for n in 1..=blocks.max(1) {
            let key = format!("AIPrivateData{n}");
            let Some(stream) = private.get::<Stream<'_>>(key.as_bytes()) else { break };
            let data = stream.decoded().map_err(|_| AiError::Damaged(format!("{key} does not decode")))?;
            joined.extend_from_slice(&data);
            if joined.len() as u64 > max {
                return Err(AiError::Damaged(format!("it is larger than {} MB (the limit set when opening)", max >> 20)));
            }
        }
        let metadata = private.get::<Stream<'_>>(b"AIMetaData").and_then(|s| s.decoded().ok()).map(|d| d.to_vec()).unwrap_or_default();
        let cmyk_profile = cmyk_profile(&pdf);
        Ok(AiFile {
            cmyk_profile,
            creator_version: int(b"CreatorVersion"),
            container_version: int(b"ContainerVersion"),
            roundtrip_version: int(b"RoundtripVersion"),
            blocks,
            pages,
            pdf_content,
            metadata,
            private: decompress_with(&joined, max)?,
        })
    }
}

/// The joined private streams, decompressed: the data follows `%AI24_ZStandard_Data` (Zstandard,
/// Illustrator CC and later) or `%AI12_CompressedData` (zlib), after any header that is not
/// compressed; without a marker it is stored as it is.
pub fn decompress(raw: &[u8]) -> Result<Vec<u8>> {
    decompress_with(raw, MAX_DATA)
}

/// [`decompress`], stopping past `max` bytes.
pub fn decompress_with(raw: &[u8], max: u64) -> Result<Vec<u8>> {
    for (marker, zstd) in [(&b"%AI24_ZStandard_Data"[..], true), (b"%AI12_CompressedData", false)] {
        let Some(at) = raw.windows(marker.len()).position(|w| w == marker) else { continue };
        let mut out = raw[..at].to_vec();
        let body = &raw[at + marker.len()..];
        if zstd {
            // Frames may follow one another, and the last block is padded with zeros.
            let end = body.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
            let mut src = &body[..end];
            while !src.is_empty() {
                let decoder = ruzstd::decoding::StreamingDecoder::new(&mut src).map_err(|e| AiError::Damaged(format!("Zstandard: {e}")))?;
                let left = max + 1 - (out.len() as u64).min(max);
                decoder.take(left).read_to_end(&mut out).map_err(|e| AiError::Damaged(format!("Zstandard: {e}")))?;
                if out.len() as u64 > max {
                    return Err(AiError::Damaged(format!("it decompresses to more than {} MB (the limit set when opening)", max >> 20)));
                }
            }
        } else {
            flate2::read::ZlibDecoder::new(body).take(max + 1).read_to_end(&mut out).map_err(|e| AiError::Damaged(format!("zlib: {e}")))?;
            if out.len() as u64 > max {
                return Err(AiError::Damaged(format!("it decompresses to more than {} MB (the limit set when opening)", max >> 20)));
            }
        }
        return Ok(out);
    }
    Ok(raw.to_vec())
}
