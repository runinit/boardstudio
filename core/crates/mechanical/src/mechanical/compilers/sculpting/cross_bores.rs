use super::*;
use crate::geometry2d::contour_bounds;
use crate::mechanical::datums::shell_stock_bands;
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
    let mut segs: Vec<(f64, f64)> = Vec::new();
    for contour in contours.iter().filter(|c| !c.hole && c.points.len() >= 2) {
        let pts = &contour.points;
        for i in 0..pts.len() {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            let seg = match side {
                AttachmentSide::Front
                    if (a.y - lo.y).abs() <= FACE_TOL && (b.y - lo.y).abs() <= FACE_TOL =>
                {
                    Some((a.x.min(b.x), a.x.max(b.x)))
                }
                AttachmentSide::Rear
                    if (a.y - hi.y).abs() <= FACE_TOL && (b.y - hi.y).abs() <= FACE_TOL =>
                {
                    Some((a.x.min(b.x), a.x.max(b.x)))
                }
                AttachmentSide::Left
                    if (a.x - lo.x).abs() <= FACE_TOL && (b.x - lo.x).abs() <= FACE_TOL =>
                {
                    Some((a.y.min(b.y), a.y.max(b.y)))
                }
                AttachmentSide::Right
                    if (a.x - hi.x).abs() <= FACE_TOL && (b.x - hi.x).abs() <= FACE_TOL =>
                {
                    Some((a.y.min(b.y), a.y.max(b.y)))
                }
                _ => None,
            };
            if let Some((s0, s1)) = seg
                && s1 - s0 > 1e-4
            {
                segs.push((s0, s1));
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

/// Drill up to two horizontal fastener cross-bores per side panel into the host
/// housing shell on verified straight orthogonal wall segments clear of ports,
/// vertical holes, corners, and exterior chamfers.
pub(super) fn apply_side_panel_cross_bores(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
) {
    for spec in &ctx.config.attachments.side_panels {
        let (axis, horizontal) = match spec.side {
            AttachmentSide::Left => (
                Vec3 {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
                false,
            ),
            AttachmentSide::Right => (
                Vec3 {
                    x: -1.0,
                    y: 0.0,
                    z: 0.0,
                },
                false,
            ),
            AttachmentSide::Front => (
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
                true,
            ),
            AttachmentSide::Rear => (
                Vec3 {
                    x: 0.0,
                    y: -1.0,
                    z: 0.0,
                },
                true,
            ),
            AttachmentSide::Top | AttachmentSide::Bottom => continue,
        };
        // Skip panels the attachment compiler dropped (invalid or over-inset).
        let panel_id = format!("side-panel:{}", spec.id);
        let panel_mid_z = bodies
            .iter()
            .find(|shell| shell.body.id == panel_id)
            .and_then(|panel| {
                if panel.contours.is_empty() {
                    return None;
                }
                let (plo, phi) = contour_bounds(&panel.contours);
                Some(panel.body.pose.origin.z + (phi.y - plo.y) / 2.0)
            });
        let Some(mid_z) = panel_mid_z else {
            continue;
        };
        // Host housing shell spanning the panel mid-height (ties prefer BottomCase).
        let host = [BodyRole::BottomCase, BodyRole::TopCase]
            .into_iter()
            .find_map(|role| {
                let index = shell_index(bodies, role)?;
                let shell = &bodies[index];
                let z0 = shell.body.z.unwrap_or(0.0);
                let wall = if shell.body.kind == CaseKind::Plate {
                    0.0
                } else {
                    shell.body.wall_height.unwrap_or(0.0)
                };
                let z1 = z0 + shell.body.thickness + wall;
                (mid_z >= z0 - 1e-6 && mid_z <= z1 + 1e-6).then_some(index)
            });
        let Some(index) = host else {
            continue;
        };
        let shell = &mut bodies[index];
        if ensure_ops_shell(shell, fillet_ops).is_err() {
            push_lower_warning(shell, diagnostics);
            continue;
        }
        let (lo, hi) = contour_bounds(&shell.contours);
        if hi.x <= lo.x || hi.y <= lo.y {
            continue;
        }
        let Some((slab_z_min, slab_z_max, wall_z_min, wall_z_max)) = shell_stock_bands(&shell.body)
        else {
            continue;
        };
        let (band_lo, band_hi) = if wall_z_max > wall_z_min {
            (wall_z_min, wall_z_max)
        } else {
            (slab_z_min, slab_z_max)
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
        let edge_pad = CROSS_BORE_RADIUS + 0.5;
        let make_origin = |along: f64| {
            if horizontal {
                Vec3 {
                    x: along,
                    y: face,
                    z: zc,
                }
            } else {
                Vec3 {
                    x: face,
                    y: along,
                    z: zc,
                }
            }
        };
        // Find the longest straight orthogonal exterior segment overlapping the panel span.
        let best_seg = segments
            .iter()
            .copied()
            .filter_map(|(s0, s1)| {
                let c0 = if req_hi > req_lo { s0.max(req_lo) } else { s0 };
                let c1 = if req_hi > req_lo { s1.min(req_hi) } else { s1 };
                // Keep bore centers strictly inside the actual straight wall segment.
                let valid_lo = (s0 + edge_pad).max(c0);
                let valid_hi = (s1 - edge_pad).min(c1);
                (valid_hi >= valid_lo).then_some((s0, s1, c0, c1, valid_hi - valid_lo))
            })
            .max_by(|a, b| a.4.total_cmp(&b.4));
        let Some((seg_lo, seg_hi, span_lo, span_hi, _)) = best_seg else {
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
        let valid_lo = seg_lo + edge_pad;
        let valid_hi = seg_hi - edge_pad;
        let candidates = |frac: f64| -> Option<f64> {
            let along = (span_lo + (span_hi - span_lo) * frac).clamp(valid_lo, valid_hi);
            let origin = make_origin(along);
            cross_bore_is_clear(&shell.body, origin, axis, CROSS_BORE_RADIUS, depth)
                .then_some(along)
        };
        let mut chosen: Vec<f64> = Vec::new();
        for pair in [[0.25, 0.75], [0.20, 0.80], [0.30, 0.70]] {
            let mut found = Vec::new();
            for frac in pair {
                if let Some(along) = candidates(frac)
                    && found
                        .iter()
                        .all(|prev: &f64| (along - prev).abs() >= 2.0 * CROSS_BORE_RADIUS + 1.0)
                {
                    found.push(along);
                }
            }
            if found.len() == 2 {
                chosen = found;
                break;
            }
            if found.len() > chosen.len() {
                chosen = found;
            }
        }
        if chosen.is_empty()
            && let Some(along) = candidates(0.5)
        {
            chosen.push(along);
        }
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
