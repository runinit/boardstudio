//! The shared 3D viewport host mounted by Case, Layout 3D, Keycaps 3D and Parts.
//!
//! Lives below every workspace crate: it depends only on the runtime, host and
//! ui-model layers, never on a workspace. Scene packets cross to the renderer
//! as JSON values; natively the renderer host is inert.

pub mod assembly_layers;
pub mod assembly_projection;
pub mod assembly_viewer;
pub mod battery_mesh;
pub mod bridge;
pub mod camera;
pub mod geometry;
mod host;
pub mod live_preview;
pub mod morph;
pub mod sources;

pub use host::*;

pub use crate::case_display::CaseDisplay;
