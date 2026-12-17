//! Shared 2D perimeter inset/bevel geometry for exact B-rep and fast preview chamfers.
//!
//! The canonical implementation lives in
//! `boardstudio_contracts::polygon_inset`, preserving this module's original
//! floating-point operation order bit-for-bit (pinned by its bit-exact test).
//! This module only re-exports it so `brep3d::chamfer` keeps its import path.

pub(super) use boardstudio_contracts::polygon_inset::inset_ccw_polygon;
