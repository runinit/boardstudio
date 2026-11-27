//! Packaged renderer initialization and lifetime of a canvas attachment.
//!
//! The backend is selected by target (`web.rs` on wasm32, `inert.rs`
//! natively); both expose the same item names so viewport code calls without
//! `cfg`. Scene packets cross the boundary as `serde_json::Value`; only the
//! wasm backend converts them to JS values.
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod backend;
#[cfg(not(target_arch = "wasm32"))]
#[path = "inert.rs"]
mod backend;

pub use backend::*;

#[derive(Debug, PartialEq, Eq)]
pub enum RendererStatus {
    ContextLost,
    ContextRestored,
    Resized,
    Error(String),
}

/// A 3D world point projected into canvas-local CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedPoint {
    pub x: f64,
    pub y: f64,
    pub visible: bool,
}

/// Accessibility and DOM attributes applied to the pooled 3D `<canvas>` on mount/reattach.
#[derive(Clone, Copy, Debug)]
pub struct CanvasAttributes<'a> {
    pub accessible_name: &'a str,
    pub case_viewer: bool,
}

/// Typed mesh payload transferred to the 3D renderer as `Float32Array` buffers instead of
/// JSON number arrays, avoiding per-coordinate JS/WASM boundary calls.
#[derive(Clone, Default)]
pub struct SceneMeshBuffers {
    pub bodies: Vec<SceneMeshEntry>,
    pub models: Vec<SceneMeshEntry>,
}

#[derive(Clone)]
pub struct SceneMeshEntry {
    pub id: String,
    pub name: Option<String>,
    pub color: Option<String>,
    pub positions: std::rc::Rc<[f32]>,
    pub normals: std::rc::Rc<[f32]>,
    pub colors: Option<std::rc::Rc<[f32]>>,
    pub lines: Option<std::rc::Rc<[f32]>>,
}

pub(crate) type Status = std::rc::Rc<dyn Fn(RendererStatus)>;
