//! The class and DLL directories: what each object in the `Scene` stream is.
//!
//! An object's chunk id in `Scene` is its class's index in `ClassDirectory3`. A class entry names
//! the DLL that defines it (an index into `DllDirectory`, or -1 for one built into Max), its
//! ClassID (two `u32`s, as MAXScript's `.classID` shows it) and its SuperClassID.

use crate::chunk::{self, Chunk};
use crate::{MaxFile, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassEntry {
    /// Index into the DLL directory, or -1 for a class built into Max.
    pub dll_index: i32,
    pub class_id: (u32, u32),
    pub super_class_id: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DllEntry {
    pub description: String,
    pub file: String,
}

const CLASS_ENTRY: u16 = 0x2040;
const CLASS_HEADER: u16 = 0x2060;
const CLASS_NAME: u16 = 0x2042;
const DLL_ENTRY: u16 = 0x2038;
const DLL_DESCRIPTION: u16 = 0x2039;
const DLL_FILE: u16 = 0x2037;

impl MaxFile {
    /// The class directory, indexed by the chunk ids of `Scene` objects. Empty when the stream is
    /// missing.
    pub fn class_directory(&self) -> Result<Vec<ClassEntry>> {
        let Some(stream) = self.stream("/ClassDirectory3") else { return Ok(Vec::new()) };
        let chunks = chunk::parse_stream(&stream.bytes)?;
        Ok(chunks
            .iter()
            .filter(|c| c.id == CLASS_ENTRY)
            .map(|entry| {
                let header = data(entry, CLASS_HEADER, &stream.bytes).unwrap_or_default();
                let u32_at = |i: usize| header.get(i..i + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4 bytes")));
                ClassEntry {
                    dll_index: u32_at(0) as i32,
                    class_id: (u32_at(4), u32_at(8)),
                    super_class_id: u32_at(12),
                    name: utf16(data(entry, CLASS_NAME, &stream.bytes).unwrap_or_default()),
                }
            })
            .collect())
    }

    pub fn dll_directory(&self) -> Result<Vec<DllEntry>> {
        let Some(stream) = self.stream("/DllDirectory") else { return Ok(Vec::new()) };
        let chunks = chunk::parse_stream(&stream.bytes)?;
        Ok(chunks
            .iter()
            .filter(|c| c.id == DLL_ENTRY)
            .map(|entry| DllEntry {
                description: utf16(data(entry, DLL_DESCRIPTION, &stream.bytes).unwrap_or_default()),
                file: utf16(data(entry, DLL_FILE, &stream.bytes).unwrap_or_default()),
            })
            .collect())
    }
}

fn data<'a>(entry: &Chunk, id: u16, stream: &'a [u8]) -> Option<&'a [u8]> {
    entry.child(id).and_then(|c| c.data(stream))
}

/// Max stores names as UTF-16LE without a terminator.
pub(crate) fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
    String::from_utf16_lossy(&units)
}
