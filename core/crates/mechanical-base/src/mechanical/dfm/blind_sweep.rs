//! 2.5D blind-pocket and blind-receiver DFM sweep.

use super::push_dfm_finding;
use crate::geometry::{miter_offset_path, overlay_non_zero, tessellate_exact_ring};
use crate::geometry2d::{
    BooleanOverlayRule, FloatPath, aabbs_overlap, as_ccw, iter_bounds, non_zero_difference,
    non_zero_union_contours, points_bounds, polygon_path, polygon_within_contours, regular_polygon,
    shapes_ref_to_contours,
};
use crate::model::*;
use boardstudio_contracts::polygon_signed_area;

/// Minimum solid wall/floor/roof for blind magnet rails and pockets (mm).
const MIN_MAGNET_BLIND_WALL_MM: f64 = 1.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlindKind {
    Magnet,
    Receiver,
    ReceiverLead,
}

impl BlindKind {
    fn from_op(op: &BodyOp) -> Option<Self> {
        let semantic = match op {
            BodyOp::SubtractPrism { semantic, .. }
            | BodyOp::SubtractCylinder { semantic, .. }
            | BodyOp::SubtractCone { semantic, .. } => (*semantic)?,
            _ => return None,
        };
        match semantic {
            FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket => Some(Self::Magnet),
            FeatureSemantic::HeatSetInsertLead => Some(Self::ReceiverLead),
            FeatureSemantic::HeatSetInsert | FeatureSemantic::TappedHole => {
                Some(if matches!(op, BodyOp::SubtractCone { .. }) {
                    Self::ReceiverLead
                } else {
                    Self::Receiver
                })
            }
            _ => None,
        }
    }

    fn min_roof(self, op_id: &str, closure_roof: Option<f64>) -> f64 {
        match self {
            Self::Magnet => MIN_MAGNET_BLIND_WALL_MM,
            Self::Receiver | Self::ReceiverLead => {
                let is_closure_seat = op_id.starts_with("insert:")
                    || op_id.starts_with("tap:")
                    || op_id.starts_with("insert-lead:")
                    || op_id.starts_with("tap-lead:");
                if is_closure_seat && let Some(roof) = closure_roof {
                    roof
                } else {
                    crate::mechanical::joints::MIN_BLIND_ROOF_MM
                }
            }
        }
    }
}

struct BlindOp<'a> {
    id: &'a str,
    z_min: f64,
    z_max: f64,
    min: Vec2,
    max: Vec2,
    add: bool,
    contours: Vec<Contour>,
    cone: Option<(Vec2, f64, f64)>,
    kind: Option<BlindKind>,
}

fn lower_blind_op(op: &BodyOp) -> Option<BlindOp<'_>> {
    let solid = |points| {
        vec![Contour {
            points,
            hole: false,
        }]
    };
    let ring_pts = |ring: &ExactRing| {
        let pts = as_ccw(tessellate_exact_ring(ring, 0.005));
        (pts.len() >= 3).then_some(pts)
    };
    let (id, z_min, z_max, add, contours, cone) = match op {
        BodyOp::Extrude {
            id,
            outer,
            holes,
            z_min,
            z_max,
            ..
        } => {
            let mut contours = solid(ring_pts(outer)?);
            for hole in holes {
                let mut pts = tessellate_exact_ring(hole, 0.005);
                if pts.len() >= 3 {
                    if polygon_signed_area(&pts) > 0.0 {
                        pts.reverse();
                    }
                    contours.push(Contour {
                        points: pts,
                        hole: true,
                    });
                }
            }
            (id.as_str(), *z_min, *z_max, true, contours, None)
        }
        BodyOp::UnionPrism {
            id,
            ring,
            z_min,
            z_max,
            ..
        }
        | BodyOp::SubtractPrism {
            id,
            ring,
            z_min,
            z_max,
            ..
        } => (
            id.as_str(),
            *z_min,
            *z_max,
            matches!(op, BodyOp::UnionPrism { .. }),
            solid(ring_pts(ring)?),
            None,
        ),
        BodyOp::UnionCylinder {
            id,
            at,
            radius,
            z_min,
            z_max,
            ..
        }
        | BodyOp::SubtractCylinder {
            id,
            at,
            radius,
            z_min,
            z_max,
            ..
        } => {
            if !radius.is_finite() || *radius <= 0.0 {
                return None;
            }
            (
                id.as_str(),
                *z_min,
                *z_max,
                matches!(op, BodyOp::UnionCylinder { .. }),
                solid(regular_polygon(*at, *radius, *radius, 48, true)),
                None,
            )
        }
        BodyOp::SubtractCone {
            id,
            at,
            r_bottom,
            r_top,
            z_min,
            z_max,
            ..
        } => {
            let r_max = r_bottom.max(*r_top);
            if !r_max.is_finite() || r_max <= 0.0 {
                return None;
            }
            (
                id.as_str(),
                *z_min,
                *z_max,
                false,
                solid(regular_polygon(*at, r_max, r_max, 48, true)),
                Some((*at, *r_bottom, *r_top)),
            )
        }
        BodyOp::StepRabbet {
            id,
            ring,
            z_min,
            z_max,
            inset,
            ..
        } => {
            let outer_pts = ring_pts(ring)?;
            let outer_path = polygon_path(&outer_pts);
            let inner = miter_offset_path(&outer_path, -inset.abs()).unwrap_or_default();
            let cutter = if *inset <= 0.0 {
                shapes_ref_to_contours(&inner)
            } else if inner.is_empty() {
                solid(outer_pts)
            } else {
                let inner_paths: Vec<FloatPath> = inner.into_iter().flatten().collect();
                shapes_ref_to_contours(&overlay_non_zero(
                    &vec![outer_path],
                    &inner_paths,
                    BooleanOverlayRule::Difference,
                ))
            };
            if cutter.is_empty() {
                return None;
            }
            (id.as_str(), *z_min, *z_max, false, cutter, None)
        }
        _ => return None,
    };
    let (min, max) = iter_bounds(
        contours
            .iter()
            .filter(|c| !c.hole)
            .flat_map(|c| c.points.iter().copied()),
    );
    Some(BlindOp {
        id,
        z_min,
        z_max,
        min,
        max,
        add,
        contours,
        cone,
        kind: BlindKind::from_op(op),
    })
}

fn bands_cover_footprint(
    ops: &[BlindOp<'_>],
    target: &BlindOp<'_>,
    req_lo: f64,
    req_hi: f64,
    include_op: impl Fn(&BlindOp<'_>) -> bool,
) -> bool {
    let pocket = &target.contours[0].points;
    let (p_min, p_max) = (target.min, target.max);
    let required = req_hi - req_lo;
    if !required.is_finite() || required <= 0.0 {
        return false;
    }
    let relevant: Vec<&BlindOp<'_>> = ops
        .iter()
        .filter(|op| {
            include_op(op)
                && op.z_max > req_lo + 1e-9
                && op.z_min < req_hi - 1e-9
                && aabbs_overlap(op.min, op.max, p_min, p_max, 1e-3)
        })
        .collect();
    if !relevant.iter().any(|op| op.add) {
        return false;
    }
    let mut zs = vec![req_lo, req_hi];
    for op in &relevant {
        zs.push(op.z_min.clamp(req_lo, req_hi));
        zs.push(op.z_max.clamp(req_lo, req_hi));
    }
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    let near = |contours: &[Contour]| -> Vec<Contour> {
        contours
            .iter()
            .filter(|c| {
                !c.hole || {
                    let (lo, hi) = points_bounds(&c.points);
                    aabbs_overlap(lo, hi, p_min, p_max, 1e-3)
                }
            })
            .cloned()
            .collect()
    };
    let mut covered = 0.0;
    for &[b_lo, b_hi] in zs.array_windows::<2>() {
        let span = b_hi - b_lo;
        if span <= 1e-9 {
            continue;
        }
        let mid = 0.5 * (b_lo + b_hi);
        let mut solid: Vec<Contour> = Vec::new();
        for op in &relevant {
            if op.z_min > mid || op.z_max < mid {
                continue;
            }
            if op.add {
                let added = near(&op.contours);
                solid = if solid.is_empty() {
                    added
                } else {
                    non_zero_union_contours(&solid, &added)
                };
            } else if !solid.is_empty() {
                if let Some((at, r_bottom, r_top)) = op.cone {
                    let dz = op.z_max - op.z_min;
                    if dz > 1e-9 {
                        let r_at = |z: f64| {
                            r_bottom + ((z - op.z_min) / dz).clamp(0.0, 1.0) * (r_top - r_bottom)
                        };
                        let r = r_at(b_lo.max(op.z_min)).max(r_at(b_hi.min(op.z_max)));
                        if r > 1e-9 {
                            let disc = Contour {
                                points: regular_polygon(at, r, r, 48, true),
                                hole: false,
                            };
                            solid = non_zero_difference(&solid, &[disc]);
                        }
                    }
                } else {
                    solid = non_zero_difference(&solid, &op.contours);
                }
            }
        }
        if !solid.is_empty() && polygon_within_contours(pocket, &solid) {
            covered += span;
        } else if span > 1e-6 {
            return false;
        }
    }
    covered + 1e-6 >= required
}

/// Authoritative 2.5D blind-pocket and blind-receiver DFM check.
///
/// Validates solid roof/floor backing and XY/Z stock containment across the
/// 2.5D prefix of `body.ops` plus any trailing `ClipPlane` half-space cuts.
/// Non-planar 3D ops (`CrossBore`, `PerimeterChamfer`, `SubtractSlopedPocket`)
/// are outside the 2.5D sweep and are not subtracted from backing bands here.
pub(super) fn check_blind_ops_and_seats(
    config: &MechanicalConfiguration,
    body: &CaseBody,
    findings: &mut Vec<Finding>,
) {
    if !body.ops.iter().any(|op| BlindKind::from_op(op).is_some()) {
        return;
    }
    let closure_roof = match &config.architecture {
        EnclosureArchitecture::Gasket { closure, .. } => closure
            .screw_hardware()
            .map(|hw| hw.roof)
            .filter(|roof| roof.is_finite() && *roof > 0.0),
        _ => None,
    };
    let layered: Vec<BlindOp<'_>> = body
        .ops
        .iter()
        .take_while(|op| {
            !matches!(
                op,
                BodyOp::ClipPlane { .. }
                    | BodyOp::CrossBore { .. }
                    | BodyOp::PerimeterChamfer { .. }
                    | BodyOp::SubtractSlopedPocket { .. }
            )
        })
        .filter_map(lower_blind_op)
        .collect();
    let clip_planes: Vec<(Vec3, Vec3, f64)> = body
        .ops
        .iter()
        .filter_map(|op| match *op {
            BodyOp::ClipPlane { origin, normal, .. } => {
                let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                (len.is_finite() && len > 1e-9).then_some((origin, normal, 1e-6 * len))
            }
            _ => None,
        })
        .collect();
    let clears_clips = |pocket: &[Vec2], req_lo: f64, req_hi: f64| {
        clip_planes.iter().all(|&(o, n, tol)| {
            pocket.iter().all(|p| {
                [req_lo, req_hi]
                    .into_iter()
                    .all(|z| (p.x - o.x) * n.x + (p.y - o.y) * n.y + (z - o.z) * n.z <= tol)
            })
        })
    };
    for op in &layered {
        let Some(kind) = op.kind else { continue };
        let min_roof = kind.min_roof(op.id, closure_roof);
        let (lo, hi) = (op.z_min, op.z_max);
        let pocket = &op.contours[0].points;
        let include_backing = |other: &BlindOp<'_>| {
            kind != BlindKind::ReceiverLead
                || !matches!(
                    other.kind,
                    Some(BlindKind::Receiver | BlindKind::ReceiverLead)
                )
        };
        let has_floor = clears_clips(pocket, lo - min_roof, lo)
            && bands_cover_footprint(&layered, op, lo - min_roof, lo, include_backing);
        let has_roof = clears_clips(pocket, hi, hi + min_roof)
            && bands_cover_footprint(&layered, op, hi, hi + min_roof, include_backing);
        let backing_ok = match body.role {
            BodyRole::BottomCase => has_floor,
            BodyRole::TopCase => has_roof,
            _ => has_floor || has_roof,
        };
        if !backing_ok {
            push_dfm_finding(
                findings,
                &body.id,
                "blind-roof",
                Some(op.id),
                Severity::Error,
                format!(
                    "Blind seat '{}' leaves insufficient solid roof (< {min_roof:.2} mm) across its footprint.",
                    op.id
                ),
            );
        }
        if !bands_cover_footprint(&layered, op, lo, hi, |o| o.kind.is_none()) {
            push_dfm_finding(
                findings,
                &body.id,
                "blind-containment",
                Some(op.id),
                Severity::Error,
                format!(
                    "Blind pocket '{}' ({lo:.2}..{hi:.2} mm) extends outside body stock without solid roof/floor containment.",
                    op.id
                ),
            );
        }
    }
}
