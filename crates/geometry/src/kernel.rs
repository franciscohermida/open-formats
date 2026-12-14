//! The math modifiers share, each piece one kernel that every modifier built on it reuses: a
//! SimpleMod deformer's gizmo frame, subdivision, a plane slice, polygons removed or turned round,
//! and measures of a mesh. Editable Poly's operations ([`crate::poly`]) and Booleans
//! ([`crate::boolean`]) are kernels too, in modules of their own.

pub mod gizmo;
pub mod measure;
pub mod noise;
mod noise_table;
pub mod slice;
pub mod subdivide;
pub mod topology;

pub use gizmo::*;
pub use measure::*;
pub(crate) use slice::*;
pub use subdivide::*;
pub use topology::*;
