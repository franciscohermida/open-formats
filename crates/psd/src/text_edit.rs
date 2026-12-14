//! Text layers: the `TySh` tagged block.
//!
//! Layout (Adobe's "Photoshop File Formats Specification", Type tool object setting): a `u16`
//! version (1), the text's transform as six `f64`s (xx, xy, yx, yy, tx, ty), a `u16` text version
//! (50), a versioned descriptor holding the text (`Txt ` is the string; `EngineData` is the styled
//! layout Photoshop draws from), a `u16` warp version (1), a versioned descriptor for the warp, and
//! the text's bounds.
//!
//! This module is open-formats' own addition to the copied crate: it reads and rewrites the text,
//! where upstream's [`crate::text`] (its `TypeLayer`) only reads it. It is kept apart so upstream's
//! file syncs cleanly.

use crate::descriptor::{UnicodeString, Value, VersionedDescriptor};
use crate::error::{PsdError, Result};
use crate::layer::LayerRecord;

/// What a text layer says and where.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    /// xx, xy, yx, yy, tx, ty: where the text's origin sits in the document, and its scale and turn.
    pub transform: [f64; 6],
    /// The text, with paragraphs separated by `\r` as Photoshop stores them.
    pub text: String,
    /// The text descriptor, kept whole.
    pub text_data: VersionedDescriptor,
    /// Everything after the text descriptor (warp and bounds), kept raw.
    pub rest: Vec<u8>,
    /// The version and transform as stored, written back unchanged.
    head: Vec<u8>,
}

impl LayerRecord {
    /// The layer's text, if it is a text layer.
    pub fn text(&self) -> Option<Result<TextLayer>> {
        self.block(b"TySh").map(|block| TextLayer::from_bytes(&block.data))
    }

    /// Replaces a text layer's words (see [`TextLayer::set_text`]). Errors if it is not a text
    /// layer.
    pub fn set_text(&mut self, text: &str) -> Result<()> {
        let block = self.blocks.iter_mut().find(|b| &b.key == b"TySh").ok_or_else(|| PsdError::invalid("not a text layer"))?;
        let mut layer = TextLayer::from_bytes(&block.data)?;
        layer.set_text(text)?;
        block.data = layer.to_bytes();
        Ok(())
    }
}

impl crate::file::PsdFile {
    /// Replaces the words of the text layer at `index` (see [`TextLayer::set_text`]) and drops
    /// the document's `Txt2` block. Photoshop since CC keeps every text layer's engine data a
    /// second time in `Txt2` and reads the text from there; without it, it rebuilds it from the
    /// layers' own (checked with Photoshop 2026: with `Txt2` kept, it shows the old words).
    pub fn set_layer_text(&mut self, index: usize, text: &str) -> Result<()> {
        self.layers_mut().get_mut(index).ok_or_else(|| PsdError::invalid(format!("no layer {index}")))?.set_text(text)?;
        self.global_blocks.retain(|b| &b.key != b"Txt2");
        Ok(())
    }
}

impl TextLayer {
    /// Parses a `TySh` block's data.
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        let version =
            u16::from_be_bytes(data.get(0..2).ok_or_else(|| PsdError::invalid("TySh: no version"))?.try_into().map_err(|_| PsdError::invalid("TySh"))?);
        if version != 1 {
            return Err(PsdError::invalid(format!("TySh version {version}, expected 1")));
        }
        let mut transform = [0.0; 6];
        for (k, value) in transform.iter_mut().enumerate() {
            let at = 2 + k * 8;
            let bytes: [u8; 8] =
                data.get(at..at + 8).ok_or_else(|| PsdError::invalid("TySh: short transform"))?.try_into().map_err(|_| PsdError::invalid("TySh"))?;
            *value = f64::from_be_bytes(bytes);
        }
        // 2 + 48 bytes, then the text version.
        let body = data.get(52..).ok_or_else(|| PsdError::invalid("TySh: no text descriptor"))?;
        let (text_data, used) = VersionedDescriptor::parse_prefix(body)?;
        let text = match text_data.descriptor.get("Txt ") {
            Some(Value::Text(s)) => s.to_string_lossy(),
            _ => String::new(),
        };
        Ok(TextLayer { transform, text, text_data, rest: body[used..].to_vec(), head: data[..52].to_vec() })
    }

    /// The `TySh` block's data, with the text as it is now, padded with zeros to a multiple of
    /// 4 bytes as Photoshop writes it: Photoshop refuses to open a file whose `TySh` length is
    /// not (checked with Photoshop 2026, text-27: lengths 1 and 3 past a multiple of 4 fail).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        out.extend(self.text_data.to_bytes());
        out.extend(&self.rest[..rest_len(&self.rest)]);
        out.resize(out.len().div_ceil(4) * 4, 0);
        out
    }

    /// Replaces the words, keeping the layer's first paragraph and character style for all of
    /// them: `Txt ` and the `/Text` of `EngineData` take the new text, and each run list keeps its
    /// first run, made as long as the new text. Paragraphs are separated by `\r` (a `\n` is turned
    /// into one). The layer's pixels still show the old words until Photoshop draws it again.
    pub fn set_text(&mut self, text: &str) -> Result<()> {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        for (key, value) in &mut self.text_data.descriptor.items {
            match value {
                Value::Text(s) if key.is("Txt ") => {
                    let nul = s.0.last() == Some(&0);
                    *s = if nul { UnicodeString::new_nul(&text) } else { UnicodeString::new(&text) };
                }
                Value::RawData(engine) if key.is("EngineData") => *engine = engine_with_text(engine, &text)?,
                _ => {}
            }
        }
        self.text = text;
        Ok(())
    }
}

/// `EngineData` with its `/Text` replaced. Style runs become one run over the whole text, and
/// paragraph runs one run per paragraph (Photoshop refuses a file whose paragraph run spans a
/// paragraph break), each a copy of the first, as long as its paragraph plus its `\r`.
fn engine_with_text(engine: &[u8], text: &str) -> Result<Vec<u8>> {
    let length = text.encode_utf16().count() + 1;
    let mut encoded = vec![0xfe, 0xff];
    for unit in text.encode_utf16().chain(std::iter::once(0x000d)) {
        for byte in unit.to_be_bytes() {
            // A PostScript string escapes its parentheses and backslashes.
            if matches!(byte, b'(' | b')' | b'\\') {
                encoded.push(b'\\');
            }
            encoded.push(byte);
        }
    }
    let mut out = engine.to_vec();
    let at = find(&out, b"/Text (", 0).ok_or_else(|| PsdError::invalid("EngineData: no /Text"))? + b"/Text (".len();
    let end = string_end(&out, at).ok_or_else(|| PsdError::invalid("EngineData: /Text does not end"))?;
    out.splice(at..end, encoded);
    let paragraphs: Vec<usize> = text.split('\r').map(|p| p.encode_utf16().count() + 1).collect();
    out = with_runs(&out, b"/ParagraphRun", &paragraphs)?;
    out = with_runs(&out, b"/StyleRun", &[length])?;
    Ok(out)
}

/// In the section that starts with `key` (followed by whitespace, so `/StyleRunAlignment` does
/// not count), makes `/RunArray` the first item repeated once per length and `/RunLengthArray`
/// those lengths.
fn with_runs(engine: &[u8], key: &[u8], lengths: &[usize]) -> Result<Vec<u8>> {
    let mut from = 0;
    let section = loop {
        let at = find(engine, key, from).ok_or_else(|| PsdError::invalid("EngineData: no run section"))?;
        if engine.get(at + key.len()).is_some_and(u8::is_ascii_whitespace) {
            break at;
        }
        from = at + 1;
    };
    let mut out = engine.to_vec();
    // /RunArray [ << … >> << … >> ]: the first << … >>, once per run.
    if let Some(array) = find(&out, b"/RunArray [", section) {
        let open = array + b"/RunArray [".len();
        if let Some(first) = find(&out, b"<<", open) {
            let after_first = dict_end(&out, first).ok_or_else(|| PsdError::invalid("EngineData: run does not end"))?;
            let close = array_end(&out, open).ok_or_else(|| PsdError::invalid("EngineData: /RunArray does not end"))?;
            let run = out[first..after_first].to_vec();
            let mut items = Vec::new();
            for k in 0..lengths.len() {
                if k > 0 {
                    items.extend_from_slice(b"\n\t\t\t");
                }
                items.extend_from_slice(&run);
            }
            items.extend_from_slice(b"\n\t\t\t");
            out.splice(first..close, items);
        }
    }
    let at = find(&out, b"/RunLengthArray [", section).ok_or_else(|| PsdError::invalid("EngineData: no /RunLengthArray"))?;
    let open = at + b"/RunLengthArray [".len();
    let close = open + out[open..].iter().position(|&b| b == b']').ok_or_else(|| PsdError::invalid("EngineData: /RunLengthArray does not end"))?;
    let numbers: Vec<String> = lengths.iter().map(usize::to_string).collect();
    out.splice(open..close, format!(" {} ", numbers.join(" ")).into_bytes());
    Ok(out)
}

/// How much of what follows the text descriptor is data rather than padding: a `u16` warp
/// version, the warp descriptor, and four `f64` bounds. All of it when that does not parse.
fn rest_len(rest: &[u8]) -> usize {
    rest.get(2..).and_then(|warp| VersionedDescriptor::parse_prefix(warp).ok()).map_or(rest.len(), |(_, used)| (2 + used + 32).min(rest.len()))
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// The index of the `)` that closes a PostScript string whose content starts at `at`.
fn string_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b')' => return Some(at),
            _ => at += 1,
        }
    }
    None
}

/// The index just past the `>>` that closes the `<<` at `at`, skipping strings.
fn dict_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    let mut depth = 0usize;
    while at + 1 < bytes.len() {
        match (bytes[at], bytes[at + 1]) {
            (b'(', _) => at = string_end(bytes, at + 1)? + 1,
            (b'<', b'<') => {
                depth += 1;
                at += 2;
            }
            (b'>', b'>') => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => at += 1,
        }
    }
    None
}

/// The index of the `]` that closes an array whose content starts at `at`, skipping strings,
/// dictionaries and nested arrays.
fn array_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    let mut depth = 0usize;
    while at < bytes.len() {
        match bytes[at] {
            b'(' => at = string_end(bytes, at + 1)? + 1,
            b'[' => {
                depth += 1;
                at += 1;
            }
            b']' if depth == 0 => return Some(at),
            b']' => {
                depth -= 1;
                at += 1;
            }
            _ => at += 1,
        }
    }
    None
}
