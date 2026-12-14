//! A small PNG writer for the rasters an Illustrator file embeds, so they can be shown where a
//! browser expects an image. 8-bit grey, RGB or RGBA; CMYK is turned into RGB first by the caller.

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;

/// Encodes `pixels` (rows top first, `channels` bytes per pixel: 1, 3 or 4) as a PNG.
pub fn encode(width: u32, height: u32, channels: u32, pixels: &[u8]) -> Option<Vec<u8>> {
    let colour = match channels {
        1 => 0u8,
        3 => 2,
        4 => 6,
        _ => return None,
    };
    let row = (width * channels) as usize;
    if pixels.len() < row * height as usize {
        return None;
    }
    // Each row starts with its filter byte (0, none).
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for r in pixels.chunks_exact(row).take(height as usize) {
        raw.push(0);
        raw.extend_from_slice(r);
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(&raw).ok()?;
    let compressed = z.finish().ok()?;
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, colour, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &compressed);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let mut crc = Crc::default();
    crc.update(kind);
    crc.update(body);
    out.extend_from_slice(&crc.value().to_be_bytes());
}

/// CRC-32 as PNG uses it (polynomial 0xedb88320).
struct Crc(u32);

impl Default for Crc {
    fn default() -> Self {
        Self(0xffff_ffff)
    }
}

impl Crc {
    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u32::from(b);
            for _ in 0..8 {
                self.0 = if self.0 & 1 != 0 { (self.0 >> 1) ^ 0xedb8_8320 } else { self.0 >> 1 };
            }
        }
    }

    fn value(&self) -> u32 {
        !self.0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc_matches_the_png_check_value() {
        // The CRC of IEND with no body, as every PNG ends: ae 42 60 82.
        let mut crc = super::Crc::default();
        crc.update(b"IEND");
        assert_eq!(crc.value(), 0xae42_6082);
    }
}
