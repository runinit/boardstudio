//! Application integration suites linked as one test binary.

mod common;

#[path = "drag_snap.rs"]
mod drag_snap;
#[path = "session_edits.rs"]
mod session_edits;
