//! The chunk tree inside a `.max` stream.
//!
//! A chunk starts with a 6-byte header: a little-endian `u16` id and a `u32` length that counts
//! the header too. The length's top bit marks a container, whose body is more chunks; without it
//! the body is data. A length of 0 means the long form: a `u64` length follows (14-byte header),
//! and its top bit is the container flag.
//!
//! Zstd-compressed streams (3ds Max 2023 on) wrap their content in one top-level container
//! whose length is unknown, written as all ones: `ffffffff` in the short form, and for `Scene` a
//! `u32` of 1 followed by a `u64` of all ones. Such a container runs to the end of its parent.
//! What the 1 means is not known yet.

use std::ops::Range;

use crate::{MaxError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub id: u16,
    /// Offset of the chunk's header in its stream.
    pub offset: usize,
    /// Header length in bytes: 6, or 14 for the long form.
    pub header_len: usize,
    /// Total length, header included.
    pub len: usize,
    pub body: ChunkBody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkBody {
    Children(Vec<Chunk>),
    /// The body's byte range in the stream. Bytes are not copied.
    Data(Range<usize>),
}

impl Chunk {
    pub fn children(&self) -> &[Chunk] {
        match &self.body {
            ChunkBody::Children(children) => children,
            ChunkBody::Data(_) => &[],
        }
    }

    pub fn data<'a>(&self, stream: &'a [u8]) -> Option<&'a [u8]> {
        match &self.body {
            ChunkBody::Data(range) => stream.get(range.clone()),
            ChunkBody::Children(_) => None,
        }
    }

    /// The first direct child with this id.
    pub fn child(&self, id: u16) -> Option<&Chunk> {
        self.children().iter().find(|c| c.id == id)
    }
}

/// Parses every chunk in `bytes`, which is a whole stream.
pub fn parse(bytes: &[u8]) -> Result<Vec<Chunk>> {
    parse_range(bytes, 0..bytes.len(), 0)
}

/// Parses a whole stream and drops the `0x22xx` wrapper that zstd-compressed streams put around
/// their content, so both kinds of file yield the same top-level chunks. `Scene` has no such
/// wrapper: its root chunk is the scene itself in every file.
pub fn parse_stream(bytes: &[u8]) -> Result<Vec<Chunk>> {
    let mut chunks = parse(bytes)?;
    if let [wrapper] = chunks.as_slice()
        && wrapper.id & 0xff00 == 0x2200
        && let ChunkBody::Children(children) = &wrapper.body
    {
        chunks = children.clone();
    }
    Ok(chunks)
}

const MAX_DEPTH: usize = 256;

fn parse_range(bytes: &[u8], range: Range<usize>, depth: usize) -> Result<Vec<Chunk>> {
    let mut chunks = Vec::new();
    let mut at = range.start;
    while at < range.end {
        let (chunk, next) = parse_one(bytes, at, range.end, depth)?;
        chunks.push(chunk);
        at = next;
    }
    Ok(chunks)
}

fn parse_one(bytes: &[u8], at: usize, end: usize, depth: usize) -> Result<(Chunk, usize)> {
    let header = |n: usize| bytes.get(at..at + n).filter(|_| at + n <= end).ok_or(MaxError::TruncatedHeader { offset: at });
    let short = header(6)?;
    let id = u16::from_le_bytes([short[0], short[1]]);
    let len32 = u32::from_le_bytes([short[2], short[3], short[4], short[5]]);
    let unbounded_long = len32 == 1 && bytes.get(at + 6..at + 14).is_some_and(|b| b.iter().all(|&x| x == 0xff));
    let (len, container, header_len) = if len32 == u32::MAX {
        ((end - at) as u64, true, 6)
    } else if unbounded_long {
        ((end - at) as u64, true, 14)
    } else if len32 == 0 {
        let long = header(14)?;
        let len64 = u64::from_le_bytes(long[6..14].try_into().expect("8 bytes"));
        (len64 & !(1 << 63), len64 >> 63 == 1, 14)
    } else {
        (u64::from(len32 & !(1 << 31)), len32 >> 31 == 1, 6)
    };
    let available = end - at;
    if len < header_len as u64 || len > available as u64 {
        return Err(MaxError::ChunkOverrun { offset: at, len, available });
    }
    let next = at + len as usize;
    let body_range = at + header_len..next;
    let body = if container && depth < MAX_DEPTH { ChunkBody::Children(parse_range(bytes, body_range, depth + 1)?) } else { ChunkBody::Data(body_range) };
    Ok((Chunk { id, offset: at, header_len, len: next - at, body }, next))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_chunk(id: u16, body: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend_from_slice(&(6 + body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn nested_and_long_form() {
        let inner = data_chunk(0x0100, b"abc");
        let mut container = 0x2000u16.to_le_bytes().to_vec();
        container.extend_from_slice(&((6 + inner.len() as u32) | 1 << 31).to_le_bytes());
        container.extend_from_slice(&inner);
        let mut long = 0x0300u16.to_le_bytes().to_vec();
        long.extend_from_slice(&0u32.to_le_bytes());
        long.extend_from_slice(&(14u64 + 2).to_le_bytes());
        long.extend_from_slice(b"hi");
        let stream = [container, long].concat();

        let chunks = parse(&stream).unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].children()[0].data(&stream), Some(&b"abc"[..]));
        assert_eq!(chunks[1].data(&stream), Some(&b"hi"[..]));
    }

    #[test]
    fn overrun_is_an_error() {
        let mut bad = data_chunk(1, b"abc");
        bad.truncate(7);
        assert!(matches!(parse(&bad), Err(MaxError::ChunkOverrun { .. })));
    }
}
