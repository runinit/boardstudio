//! Model delivery through the renderer module shared with viewport mounts.
//!
//! The ports live in [`crate::platform`]; this module keeps the established
//! import path stable.
pub use crate::platform::{decode_stl, decode_wrl};
