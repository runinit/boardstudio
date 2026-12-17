//! Collapse-aware 2D miter inset: canonical implementation lives in
//! `boardstudio_contracts::polygon_inset` (exact CAD operation order).
//!
//! This module only re-exports it so `chamfer`/`bands` keep their import paths.

pub(crate) use boardstudio_contracts::polygon_inset::{
    PolygonInset, box_hit, box2, in_poly, inset_ccw_polygon, poly_dist, seg_dist,
    simplify_collinear, strictly_inside, strictly_outside,
};
