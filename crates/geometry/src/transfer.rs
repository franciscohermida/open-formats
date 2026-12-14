//! A [`Mesh`] as bytes, whole, to move it between two WebAssembly modules: the `.max` reader
//! hands a modifier stack's base to `packages/three-modifiers` this way, smoothing groups, material
//! ids, map channels and Max's own triangulation included.
//!
//! Little-endian `u32` counts, each followed by its items:
//! `OFM1`; positions (x y z `f32`); polygons (corner count, then corners); material ids (none,
//! or one per polygon); smoothing groups (likewise); diagonals (none, or per polygon a count of
//! corner pairs, then the pairs); map channels (channel number, `u v` coordinates, then one face
//! per polygon, corner for corner).
//!
//! A [`Poly`] adds its edges after the mesh: a count, then each edge's two vertices. Bytes without
//! them read as a poly whose edges are walked, and a poly's read as a mesh without them. The bytes
//! pass between modules of one build, so the format has no version beyond its magic.

use crate::poly::Poly;
use crate::{MapChannel, Mesh};

const MAGIC: &[u8; 4] = b"OFM1";

impl Mesh {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + self.positions.len() * 12 + self.polygons.len() * 20);
        let put = |v: u32, out: &mut Vec<u8>| out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(MAGIC);
        put(self.positions.len() as u32, &mut out);
        for p in &self.positions {
            for c in p {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        let faces = |faces: &[Vec<u32>], out: &mut Vec<u8>| {
            out.extend_from_slice(&(faces.len() as u32).to_le_bytes());
            for f in faces {
                out.extend_from_slice(&(f.len() as u32).to_le_bytes());
                for &i in f {
                    out.extend_from_slice(&i.to_le_bytes());
                }
            }
        };
        faces(&self.polygons, &mut out);
        put(self.materials.len() as u32, &mut out);
        for &m in &self.materials {
            put(u32::from(m), &mut out);
        }
        put(self.smoothing.len() as u32, &mut out);
        for &s in &self.smoothing {
            put(s, &mut out);
        }
        put(self.diagonals.len() as u32, &mut out);
        for d in &self.diagonals {
            put(d.len() as u32, &mut out);
            for pair in d {
                put(pair[0], &mut out);
                put(pair[1], &mut out);
            }
        }
        let maps: Vec<(u16, &MapChannel)> = self.uvs.iter().map(|m| (1, m)).chain(self.channels.iter().map(|(n, m)| (*n, m))).collect();
        put(maps.len() as u32, &mut out);
        for (n, map) in maps {
            put(u32::from(n), &mut out);
            put(map.coords.len() as u32, &mut out);
            for c in &map.coords {
                out.extend_from_slice(&c[0].to_le_bytes());
                out.extend_from_slice(&c[1].to_le_bytes());
            }
            faces(&map.faces, &mut out);
        }
        out
    }

    /// Reads what [`to_bytes`](Self::to_bytes) wrote, checking every index against what it points
    /// into; a [`Poly`]'s bytes too, its edges checked and left out.
    pub fn from_bytes(bytes: &[u8]) -> Result<Mesh, String> {
        read_with_edges(bytes).map(|(mesh, _)| mesh)
    }

    fn read(r: &mut Reader) -> Result<Mesh, String> {
        if r.take(4)? != MAGIC {
            return Err("not a mesh written by open-formats-geometry".into());
        }
        let n = r.count(12)?;
        let positions = (0..n).map(|_| Ok([r.f32()?, r.f32()?, r.f32()?])).collect::<Result<Vec<_>, String>>()?;
        let polygons = r.faces(n)?;
        let materials = (0..r.count(4)?).map(|_| Ok(r.u32()? as u16)).collect::<Result<Vec<_>, String>>()?;
        let smoothing = (0..r.count(4)?).map(|_| r.u32()).collect::<Result<Vec<_>, String>>()?;
        let diagonals = (0..r.count(4)?)
            .map(|_| {
                let k = r.count(8)?;
                (0..k).map(|_| Ok([r.u32()?, r.u32()?])).collect::<Result<Vec<_>, String>>()
            })
            .collect::<Result<Vec<_>, String>>()?;
        for (name, len) in [("material ids", materials.len()), ("smoothing groups", smoothing.len()), ("diagonals", diagonals.len())] {
            if len != 0 && len != polygons.len() {
                return Err(format!("{len} {name} for {} polygons", polygons.len()));
            }
        }
        if diagonals.iter().zip(&polygons).any(|(d, p)| d.iter().flatten().any(|&c| c as usize >= p.len())) {
            return Err("a diagonal names a corner its polygon does not have".into());
        }
        let mut mesh = Mesh::new(positions, polygons);
        mesh.materials = materials;
        mesh.smoothing = smoothing;
        mesh.diagonals = diagonals;
        for _ in 0..r.count(8)? {
            let channel = r.u32()?;
            let k = r.count(8)?;
            let coords = (0..k).map(|_| Ok([r.f32()?, r.f32()?])).collect::<Result<Vec<_>, String>>()?;
            let faces = r.faces(k)?;
            if faces.len() != mesh.polygons.len() || faces.iter().zip(&mesh.polygons).any(|(f, p)| f.len() != p.len()) {
                return Err(format!("map channel {channel}'s faces do not match the polygons"));
            }
            let map = MapChannel { coords, faces };
            match channel {
                1 => mesh.uvs = Some(map),
                // 2 to 99 are Max's; 1000 and up carry a three.js geometry's own attributes (three-modifiers' carry.ts).
                2..=99 | 1000..=65535 => mesh.set_channel(channel as u16, map),
                _ => return Err(format!("map channel {channel} is out of range")),
            }
        }
        Ok(mesh)
    }
}

impl Poly {
    /// The mesh as [`Mesh::to_bytes`] writes it, then the edges.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.mesh.to_bytes();
        out.extend_from_slice(&(self.edges.len() as u32).to_le_bytes());
        for e in &self.edges {
            out.extend_from_slice(&e[0].to_le_bytes());
            out.extend_from_slice(&e[1].to_le_bytes());
        }
        out
    }

    /// Reads a mesh with its edges, or one without (its edges walked). Edges that do not fit the
    /// polygons are walked again ([`Poly::with_edges`]).
    pub fn from_bytes(bytes: &[u8]) -> Result<Poly, String> {
        Ok(match read_with_edges(bytes)? {
            (mesh, None) => Poly::new(mesh),
            (mesh, Some(edges)) => Poly::with_edges(mesh, edges),
        })
    }
}

/// Each edge's two vertices.
type Edges = Vec<[u32; 2]>;

/// A mesh, and the edges after it when there are any.
fn read_with_edges(bytes: &[u8]) -> Result<(Mesh, Option<Edges>), String> {
    let mut r = Reader { bytes, at: 0 };
    let mesh = Mesh::read(&mut r)?;
    if r.at == bytes.len() {
        return Ok((mesh, None));
    }
    let n = r.count(8)?;
    let edges = (0..n).map(|_| Ok([r.u32()?, r.u32()?])).collect::<Result<Vec<_>, String>>()?;
    if edges.iter().flatten().any(|&v| v as usize >= mesh.positions.len()) {
        return Err("an edge points past the last vertex".into());
    }
    if r.at != bytes.len() {
        return Err("bytes left over after the edges".into());
    }
    Ok((mesh, Some(edges)))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len()).ok_or("the mesh ends early")?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// A count of items at least `size` bytes each, refused when the bytes left cannot hold them.
    fn count(&mut self, size: usize) -> Result<usize, String> {
        let n = self.u32()? as usize;
        if n.saturating_mul(size) > self.bytes.len() - self.at {
            return Err("a count runs past the end of the mesh".into());
        }
        Ok(n)
    }
    /// Faces over `vertices` vertices.
    fn faces(&mut self, vertices: usize) -> Result<Vec<Vec<u32>>, String> {
        (0..self.count(4)?)
            .map(|_| {
                let k = self.count(4)?;
                let face = (0..k).map(|_| self.u32()).collect::<Result<Vec<_>, String>>()?;
                if face.iter().any(|&i| i as usize >= vertices) {
                    return Err("a face points past the last vertex".into());
                }
                Ok(face)
            })
            .collect()
    }
}
