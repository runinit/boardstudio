use super::*;
use crate::geometry2d::contour_bounds;
/// Cross-bore pilot radius (M2.2 clearance) shared by every side-panel fastener.
const CROSS_BORE_RADIUS: f64 = 1.1;

/// Find straight exterior contour segments orthogonal to `side` lying on the
/// shell's outer face (`lo.y`/`hi.y` for Front/Rear, `lo.x`/`hi.x` for Left/Right).
fn orthogonal_side_segments(
    contours: &[Contour],
    side: AttachmentSide,
    lo: Vec2,
    hi: Vec2,
) -> Vec<(f64, f64)> {
    const FACE_TOL: f64 = 1e-3;
    let (face, along_x) = match side {
        AttachmentSide::Front => (lo.y, true),
        AttachmentSide::Rear => (hi.y, true),
        AttachmentSide::Left => (lo.x, false),
        AttachmentSide::Right => (hi.x, false),
        AttachmentSide::Top | AttachmentSide::Bottom => return Vec::new(),
    };
    let project = |p: Vec2| if along_x { (p.y, p.x) } else { (p.x, p.y) };
    let mut segs = Vec::new();
    for contour in contours.iter().filter(|c| !c.hole && c.points.len() >= 2) {
        let pts = &contour.points;
        for i in 0..pts.len() {
            let (a_normal, a_along) = project(pts[i]);
            let (b_normal, b_along) = project(pts[(i + 1) % pts.len()]);
            if (a_normal - face).abs() <= FACE_TOL && (b_normal - face).abs() <= FACE_TOL {
                let (s0, s1) = (a_along.min(b_along), a_along.max(b_along));
                if s1 - s0 > 1e-4 {
                    segs.push((s0, s1));
                }
            }
        }
    }
    if segs.is_empty() {
        return segs;
    }
    segs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(segs.len());
    for (s0, s1) in segs {
        if let Some(last) = merged.last_mut()
            && s0 <= last.1 + FACE_TOL
        {
            last.1 = last.1.max(s1);
        } else {
            merged.push((s0, s1));
        }
    }
    merged
}

fn exact_ring_bounds(ring: &ExactRing) -> (Vec2, Vec2) {
    let mut lo = ring.start;
    let mut hi = ring.start;
    for seg in &ring.segments {
        let p = match seg {
            RingSegment::Line { end } | RingSegment::Arc { end, .. } => *end,
        };
        lo.x = lo.x.min(p.x);
        lo.y = lo.y.min(p.y);
        hi.x = hi.x.max(p.x);
        hi.y = hi.y.max(p.y);
    }
    (lo, hi)
}

/// Returns `true` when a candidate horizontal cross-bore stays clear of every
/// existing `ClipPlane`, hole, opening, and cylinder on `body`.
fn cross_bore_is_clear(body: &CaseBody, origin: Vec3, axis: Vec3, radius: f64, depth: f64) -> bool {
    const MARGIN: f64 = 0.4;
    let pad = radius + MARGIN;
    let p0 = origin;
    let p1 = Vec3 {
        x: origin.x + axis.x * depth,
        y: origin.y + axis.y * depth,
        z: origin.z + axis.z * depth,
    };
    // A flat-ended horizontal bore grows radially, with only the clearance
    // margin along its axis. The inner cavity starts beyond that blind end.
    let x_pad = radius * axis.y.abs() + MARGIN;
    let y_pad = radius * axis.x.abs() + MARGIN;
    let bx_lo = p0.x.min(p1.x) - x_pad;
    let bx_hi = p0.x.max(p1.x) + x_pad;
    let by_lo = p0.y.min(p1.y) - y_pad;
    let by_hi = p0.y.max(p1.y) + y_pad;
    let bz_lo = origin.z - pad;
    let bz_hi = origin.z + pad;

    for op in &body.ops {
        match op {
            BodyOp::ClipPlane {
                origin: co, normal, ..
            } => {
                let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                if len <= 1e-12 {
                    continue;
                }
                let sd = |p: Vec3| {
                    ((p.x - co.x) * normal.x + (p.y - co.y) * normal.y + (p.z - co.z) * normal.z)
                        / len
                };
                if sd(p0) > -pad || sd(p1) > -pad {
                    return false;
                }
            }
            BodyOp::SubtractCylinder {
                at,
                radius: r,
                z_min,
                z_max,
                ..
            }
            | BodyOp::UnionCylinder {
                at,
                radius: r,
                z_min,
                z_max,
                ..
            } => {
                if *z_max >= bz_lo
                    && *z_min <= bz_hi
                    && at.x + r >= bx_lo
                    && at.x - r <= bx_hi
                    && at.y + r >= by_lo
                    && at.y - r <= by_hi
                {
                    return false;
                }
            }
            BodyOp::SubtractCone {
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => {
                let r = r_bottom.max(*r_top);
                if *z_max >= bz_lo
                    && *z_min <= bz_hi
                    && at.x + r >= bx_lo
                    && at.x - r <= bx_hi
                    && at.y + r >= by_lo
                    && at.y - r <= by_hi
                {
                    return false;
                }
            }
            BodyOp::SubtractPrism {
                ring, z_min, z_max, ..
            } => {
                if *z_max >= bz_lo && *z_min <= bz_hi {
                    let (rlo, rhi) = exact_ring_bounds(ring);
                    if rhi.x >= bx_lo && rlo.x <= bx_hi && rhi.y >= by_lo && rlo.y <= by_hi {
                        return false;
                    }
                }
            }
            BodyOp::CrossBore {
                origin: bo,
                radius: br,
                ..
            } => {
                let d2 = (bo.x - origin.x).powi(2)
                    + (bo.y - origin.y).powi(2)
                    + (bo.z - origin.z).powi(2);
                if d2 < (radius + br + MARGIN).powi(2) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn inward_wall_axis(side: AttachmentSide) -> Option<Vec3> {
    let (x, y) = match side {
        AttachmentSide::Left => (1.0, 0.0),
        AttachmentSide::Right => (-1.0, 0.0),
        AttachmentSide::Front => (0.0, 1.0),
        AttachmentSide::Rear => (0.0, -1.0),
        AttachmentSide::Top | AttachmentSide::Bottom => return None,
    };
    Some(Vec3 { x, y, z: 0.0 })
}

fn panel_host(bodies: &[CaseIR], panel_id: &str) -> Option<usize> {
    // Skip panels the attachment compiler dropped (invalid or over-inset).
    let panel = bodies.iter().find(|shell| shell.body.id == panel_id)?;
    if panel.contours.is_empty() {
        return None;
    }
    let (plo, phi) = contour_bounds(&panel.contours);
    let mid_z = panel.body.pose.origin.z + (phi.y - plo.y) / 2.0;
    // Host housing shell spanning the panel mid-height (ties prefer BottomCase).
    let host_roles = [BodyRole::BottomCase, BodyRole::TopCase, BodyRole::Plate];
    host_roles.into_iter().find_map(|role| {
        let index = shell_index(bodies, role)?;
        let shell = &bodies[index];
        if shell.body.is_flat_plate() {
            return None;
        }
        let z0 = shell.body.z.unwrap_or(0.0);
        let wall = shell.body.wall_height.unwrap_or(0.0);
        let z1 = z0 + shell.body.thickness + wall;
        (mid_z >= z0 - 1e-6 && mid_z <= z1 + 1e-6).then_some(index)
    })
}

/// Union of the additive stock `Extrude` spans that build a shell.
fn stock_extrude_span(ops: &[BodyOp]) -> Option<(f64, f64)> {
    let mut span: Option<(f64, f64)> = None;
    for op in ops {
        if let BodyOp::Extrude { z_min, z_max, .. } = op
            && z_min.is_finite()
            && z_max.is_finite()
            && z_max > z_min
        {
            span = Some(match span {
                Some((lo, hi)) => (lo.min(*z_min), hi.max(*z_max)),
                None => (*z_min, *z_max),
            });
        }
    }
    span
}

/// Wall Z band for cross-bores, derived from the stock `Extrude` spans and the
/// body role. A top case carries its roof slab in the top `thickness` of the
/// stock, so its walls sit below it; trays and bottom cases carry their floor
/// slab at the bottom and walls above it. Flat stock with no wall band falls
/// back to the whole extrusion.
fn bore_stock_band(body: &CaseBody) -> Option<(f64, f64)> {
    let (stock_lo, stock_hi) = stock_extrude_span(&body.ops).or_else(|| {
        let base = body.z?;
        let top = base + body.thickness + body.wall_height.unwrap_or(0.0);
        (top > base).then_some((base, top))
    })?;
    let thickness = body.thickness;
    if !thickness.is_finite() || thickness <= 0.0 {
        return None;
    }
    let (wall_lo, wall_hi) = if body.is_lid_shell() {
        (stock_lo, stock_hi - thickness)
    } else {
        (body.z.unwrap_or(stock_lo) + thickness, stock_hi)
    };
    if wall_hi > wall_lo {
        Some((wall_lo, wall_hi))
    } else {
        Some((stock_lo, stock_hi))
    }
}

struct BoreSpan {
    panel_lo: f64,
    panel_hi: f64,
    center_lo: f64,
    center_hi: f64,
}

fn select_wall_span(segments: &[(f64, f64)], req_lo: f64, req_hi: f64) -> Option<BoreSpan> {
    let edge_pad = CROSS_BORE_RADIUS + 0.5;
    // Find the longest straight orthogonal exterior segment overlapping the panel span.
    segments
        .iter()
        .copied()
        .filter_map(|(s0, s1)| {
            let panel_lo = if req_hi > req_lo { s0.max(req_lo) } else { s0 };
            let panel_hi = if req_hi > req_lo { s1.min(req_hi) } else { s1 };
            // Keep bore centers strictly inside the actual straight wall segment.
            let center_lo = s0 + edge_pad;
            let center_hi = s1 - edge_pad;
            let valid_lo = center_lo.max(panel_lo);
            let valid_hi = center_hi.min(panel_hi);
            (valid_hi >= valid_lo).then_some((
                valid_hi - valid_lo,
                BoreSpan {
                    panel_lo,
                    panel_hi,
                    center_lo,
                    center_hi,
                },
            ))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, span)| span)
}

fn select_bore_centers(candidate: impl Fn(f64) -> Option<f64>) -> Vec<f64> {
    let mut chosen = Vec::new();
    for pair in [[0.25, 0.75], [0.20, 0.80], [0.30, 0.70]] {
        let mut found = Vec::new();
        for frac in pair {
            if let Some(along) = candidate(frac)
                && found
                    .iter()
                    .all(|prev: &f64| (along - prev).abs() >= 2.0 * CROSS_BORE_RADIUS + 1.0)
            {
                found.push(along);
            }
        }
        if found.len() == 2 {
            return found;
        }
        if found.len() > chosen.len() {
            chosen = found;
        }
    }
    if chosen.is_empty()
        && let Some(along) = candidate(0.5)
    {
        chosen.push(along);
    }
    chosen
}

/// Drill up to two horizontal fastener cross-bores per side panel into the host
/// housing shell on verified straight orthogonal wall segments clear of ports,
/// vertical holes, corners, and exterior chamfers.
pub(super) fn apply_side_panel_cross_bores(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
) {
    for spec in &ctx.config.attachments.side_panels {
        let Some(axis) = inward_wall_axis(spec.side) else {
            continue;
        };
        let panel_id = format!("side-panel:{}", spec.id);
        let Some(index) = panel_host(bodies, &panel_id) else {
            continue;
        };
        let shell = &mut bodies[index];
        let (lo, hi) = contour_bounds(&shell.contours);
        if hi.x <= lo.x || hi.y <= lo.y {
            continue;
        }
        let Some((band_lo, band_hi)) = bore_stock_band(&shell.body) else {
            continue;
        };
        let z_margin = CROSS_BORE_RADIUS + 0.4;
        let wall = shell
            .body
            .wall_thickness
            .unwrap_or(ctx.config.wall_thickness);
        if band_hi - band_lo < 2.0 * z_margin || !wall.is_finite() || wall < 1.5 {
            push_warning(
                diagnostics,
                "crossbore-skipped",
                format!(
                    "Side panel '{}' cross-bores skipped: host wall on '{}' is too thin or short.",
                    spec.id, shell.body.id
                ),
                vec![shell.body.id.clone(), panel_id],
            );
            continue;
        }
        let zc = (band_lo + band_hi) / 2.0;
        // Keep blind bores strictly inside the solid wall so they never hit
        // inner cavity corner fillets or internal ribs.
        let depth = (wall - 0.5).clamp(1.0, 4.0);
        let inset = if spec.inset.is_finite() && spec.inset >= 0.0 {
            spec.inset
        } else {
            0.0
        };
        let horizontal = matches!(spec.side, AttachmentSide::Front | AttachmentSide::Rear);
        let (face, req_lo, req_hi) = if horizontal {
            let face = if spec.side == AttachmentSide::Front {
                lo.y
            } else {
                hi.y
            };
            (face, lo.x + inset, hi.x - inset)
        } else {
            let face = if spec.side == AttachmentSide::Left {
                lo.x
            } else {
                hi.x
            };
            (face, lo.y + inset, hi.y - inset)
        };
        let segments = orthogonal_side_segments(&shell.contours, spec.side, lo, hi);
        let make_origin = |along| {
            let (x, y) = if horizontal {
                (along, face)
            } else {
                (face, along)
            };
            Vec3 { x, y, z: zc }
        };
        let Some(span) = select_wall_span(&segments, req_lo, req_hi) else {
            push_warning(
                diagnostics,
                "crossbore-skipped",
                format!(
                    "Side panel '{}' cross-bores skipped: '{}' has no straight orthogonal wall segment on that side.",
                    spec.id, shell.body.id
                ),
                vec![shell.body.id.clone(), panel_id],
            );
            continue;
        };
        let chosen = select_bore_centers(|frac| {
            let along = (span.panel_lo + (span.panel_hi - span.panel_lo) * frac)
                .clamp(span.center_lo, span.center_hi);
            let origin = make_origin(along);
            cross_bore_is_clear(&shell.body, origin, axis, CROSS_BORE_RADIUS, depth)
                .then_some(along)
        });
        if chosen.is_empty() {
            push_warning(
                diagnostics,
                "crossbore-skipped",
                format!(
                    "Side panel '{}' cross-bores skipped: no clearance from ports, holes, or chamfers on '{}'.",
                    spec.id, shell.body.id
                ),
                vec![shell.body.id.clone(), panel_id],
            );
            continue;
        }
        let body = &mut shell.body;
        for (k, along) in chosen.into_iter().enumerate() {
            let origin = make_origin(along);
            let id = unique_op_id_in_ops(&body.ops, &format!("crossbore:{}:{k}", spec.id));
            body.ops.push(BodyOp::CrossBore {
                id,
                origin,
                axis,
                radius: CROSS_BORE_RADIUS,
                depth,
                semantic: Some(FeatureSemantic::CrossBore),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bore_stock_band;
    use crate::model::{BodyOp, BodyRole, CaseBody, ExactRing};

    fn extrude(id: &str, z_min: f64, z_max: f64) -> BodyOp {
        BodyOp::Extrude {
            id: id.into(),
            outer: ExactRing::default(),
            holes: vec![],
            z_min,
            z_max,
            semantic: None,
        }
    }

    fn cavity(id: &str, z_min: f64, z_max: f64) -> BodyOp {
        BodyOp::SubtractPrism {
            id: id.into(),
            ring: ExactRing::default(),
            z_min,
            z_max,
            semantic: None,
        }
    }

    #[test]
    fn lid_wall_band_sits_below_the_roof_slab() {
        let body = CaseBody {
            role: BodyRole::TopCase,
            thickness: 2.0,
            z: Some(2.0),
            wall_height: Some(6.0),
            ops: vec![
                extrude("shell-stock:0", 2.0, 10.0),
                cavity("cavity:0:0", 2.0, 8.0),
            ],
            ..CaseBody::default()
        };
        // Roof slab is the top 2 mm; bores must stay in the walls below it.
        assert_eq!(bore_stock_band(&body), Some((2.0, 8.0)));
    }

    #[test]
    fn bottom_wall_band_sits_above_the_floor_slab() {
        let body = CaseBody {
            role: BodyRole::BottomCase,
            thickness: 2.0,
            z: Some(0.0),
            wall_height: Some(8.0),
            ops: vec![
                extrude("shell-stock:0", 0.0, 10.0),
                cavity("cavity:0:0", 2.0, 10.0),
            ],
            ..CaseBody::default()
        };
        assert_eq!(bore_stock_band(&body), Some((2.0, 10.0)));
    }

    #[test]
    fn flat_stock_without_walls_uses_the_whole_extrusion() {
        let body = CaseBody {
            role: BodyRole::Plate,
            thickness: 2.0,
            z: Some(0.0),
            ops: vec![extrude("plate:0", 0.0, 2.0)],
            ..CaseBody::default()
        };
        assert_eq!(bore_stock_band(&body), Some((0.0, 2.0)));
    }
}
