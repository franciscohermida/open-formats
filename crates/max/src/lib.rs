//! # open-formats-max
//!
//! Reads Autodesk 3ds Max scene files (`.max`). A `.max` file is an OLE2 compound file (the
//! container old Office files use); its streams hold trees of chunks. What each stream and chunk
//! means was found from files Max saved, each changing one setting.

pub mod assets;
pub mod chunk;
pub mod directory;
pub mod edit_poly;
pub mod file;
pub mod gltf;
pub mod graph;
pub mod lights;
pub mod materials;
pub mod modifiers;
pub mod openpbr;
pub mod organisation;
pub mod param_names;
pub mod primitives;
pub mod properties;
pub mod scene;
pub mod shapes;
pub mod sun;

pub use chunk::{Chunk, ChunkBody};
pub use directory::{ClassEntry, DllEntry};
pub use file::{MaxFile, Stream};
pub use organisation::{ByLayer, Display, Group, Layer, Render, Resolved, SelectionSet};
pub use scene::{Mesh, Node, Scene, Transform};

#[derive(Debug, thiserror::Error)]
pub enum MaxError {
    #[error("not a compound file: {0}")]
    Container(#[from] std::io::Error),
    #[error("chunk at offset {offset} claims {len} bytes, but only {available} remain")]
    ChunkOverrun { offset: usize, len: u64, available: usize },
    #[error("chunk header at offset {offset} is truncated")]
    TruncatedHeader { offset: usize },
}

pub type Result<T> = std::result::Result<T, MaxError>;
