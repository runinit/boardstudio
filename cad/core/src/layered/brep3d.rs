//! Exact 3D B-rep operations (`ClipPlane`, `CrossBore`) on validated layer shells.

use super::brep::{Point3, Region, Vector3};
use boardstudio_contracts::BodyOp;

pub(super) mod chamfer;
pub(super) mod clip;
pub(super) mod cross_bore;
pub(super) mod geom;
pub(super) mod sloped_pocket;

pub(super) use super::brep::wrap_angle;
pub(super) use geom::{
    B_REP_EPS, eval_edge_point, eval_edge_use_point, group_planar_loops, orthonormal_frame,
    plane_basis,
};

pub(super) fn apply_op(region: Region, op: &BodyOp) -> Result<Region, String> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::Brep3d);
    match op {
        BodyOp::ClipPlane {
            id, origin, normal, ..
        } => clip::clip_region(
            region,
            id,
            Point3::new(origin.x, origin.y, origin.z),
            Vector3::new(normal.x, normal.y, normal.z),
        ),
        BodyOp::CrossBore {
            id,
            origin,
            axis,
            radius,
            depth,
            ..
        } => cross_bore::cross_bore_region(
            region,
            id,
            Point3::new(origin.x, origin.y, origin.z),
            Vector3::new(axis.x, axis.y, axis.z),
            *radius,
            *depth,
        ),
        BodyOp::PerimeterChamfer {
            id,
            size,
            top,
            target_normal,
            ..
        } => chamfer::chamfer_region(
            region,
            id,
            *size,
            *top,
            target_normal.map(|n| Vector3::new(n.x, n.y, n.z)),
        ),
        BodyOp::SubtractSlopedPocket {
            id,
            ring,
            z_max,
            floor_origin,
            floor_normal,
            ..
        } => sloped_pocket::subtract_sloped_pocket_region(
            region,
            id,
            ring,
            *z_max,
            Point3::new(floor_origin.x, floor_origin.y, floor_origin.z),
            Vector3::new(floor_normal.x, floor_normal.y, floor_normal.z),
        ),
        _ => Err("unsupported non-3D op in brep3d".into()),
    }
}
