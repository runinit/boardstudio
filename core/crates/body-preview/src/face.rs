//! Planar face model shared by the band sweep and the mesh-level sculpting
//! passes. Frozen during Wave 3C: lanes request changes, never edit it.
//!
//! Conventions (body-local frame, millimetres, `f64`):
//! - Every [`Face`] is planar (all loop points within `1e-6` mm of the plane
//!   through `outer.points[0]` with normal [`Face::normal`]).
//! - [`Face::normal`] is the outward unit normal. `outer` winds
//!   counter-clockwise seen from outside (looking against `normal`); `holes`
//!   wind clockwise.
//! - A [`FaceMesh`] is closed up to T-junctions: every loop segment lies along
//!   segments of neighbouring faces' loops, so a half-space or bore cut can
//!   chain the cut segments into closed loops.

use boardstudio_contracts::Vec3;

/// One closed planar loop. Segment `i` runs `points[i] -> points[(i + 1) % n]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FaceLoop {
    pub(crate) points: Vec<Vec3>,
    /// Shading normal at each point for faceted curved walls (cylinders,
    /// cones, arc sweeps); empty means flat shading with [`Face::normal`].
    pub(crate) normals: Vec<Vec3>,
    /// `feature[i]` marks segment `i` as an analytic feature edge (a real
    /// B-rep edge such as a cap outline or a wall/floor seam), as opposed to
    /// a tessellation chord between facets of one curved surface.
    pub(crate) feature: Vec<bool>,
}

/// One planar polygon face with optional holes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Face {
    pub(crate) normal: Vec3,
    pub(crate) outer: FaceLoop,
    pub(crate) holes: Vec<FaceLoop>,
}

/// A closed boundary representation of one body before triangulation.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FaceMesh {
    pub(crate) faces: Vec<Face>,
}
