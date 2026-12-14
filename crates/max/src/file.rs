//! The compound-file container of a `.max` file.
//!
//! Streams can be stored three ways, and are always handed out decompressed:
//! - plain;
//! - gzip, the whole stream (older files saved with "Compress on Save");
//! - zstd, behind a two-byte `ff ff` marker, in a stream whose name ends `_Compressed` (seen from
//!   3ds Max 2023). The suffix is dropped from [`Stream::path`].

use std::io::{Cursor, Read};

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None,
    Gzip,
    Zstd,
}

/// One stream of the compound file, read whole and decompressed.
#[derive(Debug, Clone)]
pub struct Stream {
    /// Path inside the container, such as `/Scene`, without a `_Compressed` suffix.
    pub path: String,
    pub compression: Compression,
    /// Size in the container, before decompression.
    pub stored_size: usize,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct MaxFile {
    pub streams: Vec<Stream>,
}

const ZSTD_SUFFIX: &str = "_Compressed";
const ZSTD_MARKER: [u8; 2] = [0xff, 0xff];
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

impl MaxFile {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut container = cfb::CompoundFile::open(Cursor::new(bytes))?;
        let paths: Vec<String> = container.walk().filter(|entry| entry.is_stream()).map(|entry| entry.path().to_string_lossy().replace('\\', "/")).collect();
        let mut streams = Vec::with_capacity(paths.len());
        for path in paths {
            let mut raw = Vec::new();
            container.open_stream(&path)?.read_to_end(&mut raw)?;
            streams.push(decode(path, raw)?);
        }
        Ok(Self { streams })
    }

    pub fn stream(&self, path: &str) -> Option<&Stream> {
        self.streams.iter().find(|s| s.path == path)
    }
}

fn decode(path: String, raw: Vec<u8>) -> Result<Stream> {
    if let Some(plain_path) = path.strip_suffix(ZSTD_SUFFIX)
        && raw.starts_with(&ZSTD_MARKER)
    {
        let mut bytes = Vec::new();
        ruzstd::decoding::StreamingDecoder::new(&raw[ZSTD_MARKER.len()..])
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?
            .read_to_end(&mut bytes)?;
        return Ok(Stream { path: plain_path.to_string(), compression: Compression::Zstd, stored_size: raw.len(), bytes });
    }
    if raw.starts_with(&GZIP_MAGIC) {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(raw.as_slice()).read_to_end(&mut bytes)?;
        return Ok(Stream { path, compression: Compression::Gzip, stored_size: raw.len(), bytes });
    }
    Ok(Stream { path, compression: Compression::None, stored_size: raw.len(), bytes: raw })
}
