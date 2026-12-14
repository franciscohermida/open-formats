//! The asset table: every external file a scene uses (bitmaps, and other kinds later), in the
//! `FileAssetMetaData3` stream.
//!
//! Each entry is a 16-byte id, then three strings, each a `u32` character count, that many UTF-16LE
//! characters and two zero bytes: the asset's kind (`Bitmap`), its path as stored, and the path Max
//! resolved it to (empty when the file was missing). Objects that use an asset keep its id.

use crate::MaxFile;
use crate::directory::utf16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub id: [u8; 16],
    pub kind: String,
    pub path: String,
    /// Where Max found the file when it saved the scene; empty when it was missing.
    pub resolved: String,
}

impl MaxFile {
    pub fn assets(&self) -> Vec<Asset> {
        let Some(stream) = self.stream("/FileAssetMetaData3") else { return Vec::new() };
        let bytes = &stream.bytes;
        let mut at = 0;
        let text = |at: &mut usize| -> Option<String> {
            let count = u32::from_le_bytes(bytes.get(*at..*at + 4)?.try_into().ok()?) as usize;
            let end = at.checked_add(4 + count * 2 + 2)?;
            let value = utf16(bytes.get(*at + 4..*at + 4 + count * 2)?);
            (end <= bytes.len()).then(|| {
                *at = end;
                value
            })
        };
        let mut assets = Vec::new();
        while at + 16 <= bytes.len() {
            let id: [u8; 16] = bytes[at..at + 16].try_into().expect("16 bytes");
            let mut cursor = at + 16;
            let (Some(kind), Some(path), Some(resolved)) = (text(&mut cursor), text(&mut cursor), text(&mut cursor)) else { break };
            assets.push(Asset { id, kind, path, resolved });
            at = cursor;
        }
        assets
    }
}
