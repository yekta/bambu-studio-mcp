//! bambu-core: the small set of types every other crate shares.
//!
//! Keep this crate tiny and dependency-light. Anything domain specific lives in
//! `bambu-net` (cloud, MQTT, FTPS, camera), `bambu-slicer` (presets, projects,
//! slicing, G-code) or `bambu-render` (the 3D viewport).

pub mod mesh;
pub mod paths;

pub use glam;
pub use mesh::{Aabb, Mesh};
