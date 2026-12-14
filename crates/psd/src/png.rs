//! A PNG writer for RGBA pictures (flattened documents, layer pixels), so a caller without an
//! image library can save what this crate draws.
//!
//! Each row takes whichever of PNG's filters gives the smallest sum of absolute differences, the
//! heuristic the PNG specification suggests, and the rows are deflated with flate2.

use std::io::Write;

use crate::error::{PsdError, Result};

/// Encodes 8-bit straight RGBA, `width` × `height`, as a PNG. With `dpi`, records the resolution
/// in a `pHYs` chunk so the picture keeps its physical size.
pub fn encode(rgba: &[u8], width: usize, height: usize, dpi: Option<f64>) -> Result<Vec<u8>> {
    let stride = width.checked_mul(4).ok_or(PsdError::LimitExceeded("PNG row size"))?;
    if width == 0 || height == 0 || width > u32::MAX as usize || height > u32::MAX as usize || stride.checked_mul(height) != Some(rgba.len()) {
        return Err(PsdError::invalid("png: pixels are not width × height RGBA"));
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(3));
    let zero = vec![0u8; stride];
    let mut line = vec![0u8; stride + 1];
    let mut best = vec![0u8; stride + 1];
    for (y, row) in rgba.chunks_exact(stride).enumerate() {
        let prev = if y == 0 { &zero[..] } else { &rgba[(y - 1) * stride..y * stride] };
        let mut best_cost = u64::MAX;
        for filter in 0..5u8 {
            line[0] = filter;
            let mut cost = 0u64;
            for i in 0..stride {
                let a = if i >= 4 { row[i - 4] } else { 0 };
                let (b, c) = (prev[i], if i >= 4 { prev[i - 4] } else { 0 });
                let predict = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                let v = row[i].wrapping_sub(predict);
                line[i + 1] = v;
                cost += u64::from((v as i8).unsigned_abs());
            }
            if cost < best_cost {
                best_cost = cost;
                best.copy_from_slice(&line);
            }
        }
        z.write_all(&best).map_err(|e| PsdError::invalid(format!("png: {e}")))?;
    }
    let idat = z.finish().map_err(|e| PsdError::invalid(format!("png: {e}")))?;
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    chunk(&mut out, b"IHDR", &ihdr);
    if let Some(dpi) = dpi.filter(|d| d.is_finite() && *d > 0.0) {
        let per_metre = (dpi / 0.0254).round().min(f64::from(u32::MAX)) as u32;
        let mut phys = Vec::with_capacity(9);
        phys.extend_from_slice(&per_metre.to_be_bytes());
        phys.extend_from_slice(&per_metre.to_be_bytes());
        phys.push(1);
        chunk(&mut out, b"pHYs", &phys);
    }
    // A chunk's length is 31 bits: a large picture's data goes in several IDAT chunks.
    for part in idat.chunks(1 << 20) {
        chunk(&mut out, b"IDAT", part);
    }
    if idat.is_empty() {
        chunk(&mut out, b"IDAT", &[]);
    }
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(tag);
    out.extend_from_slice(body);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|n| {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            c
        })
    });
    !data.iter().fold(0xffff_ffffu32, |crc, &b| table[((crc ^ u32::from(b)) & 0xff) as usize] ^ (crc >> 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_the_specification_example() {
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
    }

    #[test]
    fn rejects_a_short_buffer() {
        assert!(encode(&[0; 7], 1, 2, None).is_err());
    }
}
