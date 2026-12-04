//! bambu-render: the 3D viewport of Bambu Agent Studio's Prepare and Preview
//! tabs, an offscreen wgpu renderer with Bambu Studio's `GLCanvas3D` look.
//!
//! The app builds a [`Scene`] (plates, objects, selection, toolpaths) and a
//! [`Camera`], and asks a [`RenderWorker`] (or a [`Renderer`] directly) for
//! frames: tightly packed RGBA8/BGRA8 pixels to show as a GPUI `RenderImage`.
//! Picking reads an id buffer drawn on demand. See docs/render.md.

pub mod assets;
pub mod bed;
pub mod camera;
mod gpu;
pub mod renderer;
pub mod scene;
pub mod thumbnail;
pub mod toolpaths;
pub mod worker;

pub use bed::{BedSpec, BedType};
pub use camera::{Camera, CameraMatrices, Projection, StandardView};
pub use gpu::RenderError;
pub use renderer::{Frame, FrameStats, PickHit, PickKind, PixelFormat, Renderer, RendererOptions};
pub use scene::{MeshRef, ObjectState, Plate, PlateIcon, Scene, SceneObject, Theme, VolumeKind, plate_origins};
pub use toolpaths::{ColorScheme, ExtrusionRole, MoveType, ToolpathMove, ToolpathView, Toolpaths};
pub use worker::{FrameRequest, RenderWorker};
