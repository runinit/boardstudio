use super::*;
use crate::geometry2d::contour_bounds;

/// Cut the typing-angle wedge into `BottomCase`, keeping `pcb_top = 0`
/// axis-aligned: the PCB, switches, and plate stay put while the underside
/// plane drops toward the rear so the board tilts toward the user on the desk.
/// Returns the sloped underside plane when the wedge was cut.
pub(super) fn apply_typing_wedge(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
) -> Option<SlopedBottom> {
    let angle = ctx.config.exterior_profile.typing_angle_deg;
    if !angle.is_finite() || angle <= 0.0 {
        return None;
    }
    let theta = angle.to_radians();
    let index = shell_index(bodies, BodyRole::BottomCase)?;
    let (lo, hi) = contour_bounds(&bodies[index].contours);
    let span_y = hi.y - lo.y;
    if !span_y.is_finite() || span_y <= 1e-6 {
        return None;
    }
    let cx = (lo.x + hi.x) / 2.0;
    if ensure_ops_shell(&mut bodies[index], fillet_ops).is_err() {
        let shell = &bodies[index];
        push_lower_warning(shell, diagnostics);
        return None;
    }
    let profile = &ctx.config.exterior_profile;
    let body = &mut bodies[index].body;
    let old_base = body.z.unwrap_or(0.0);
    let floor_top = old_base + body.thickness;
    let mut z_front = old_base;
    if let Some(chin) = profile
        .front_chin_height_mm
        .filter(|chin| chin.is_finite() && *chin > 0.0)
    {
        let enclosure_top = ctx.datums.enclosure_top_for_config(ctx.config);
        let requested = enclosure_top - chin;
        let max_front = floor_top - 1.0;
        z_front = requested.min(max_front);
        if requested > max_front {
            push_warning(
                diagnostics,
                "typing-wedge-chin",
                format!(
                    "Front chin height {chin:.2} mm would thin the front floor below 1.0 mm; \
                     the wedge front was clamped to {max_front:.2} mm."
                ),
                vec![body.id.clone()],
            );
        }
    }
    let (sin, cos) = theta.sin_cos();
    let sloped = SlopedBottom {
        z_front,
        y_front: lo.y,
        tan: theta.tan(),
        sin,
        cos,
    };
    let z_rear = sloped.height_at(hi.y);
    let has_exposed_weight = ctx
        .config
        .attachments
        .weights
        .iter()
        .any(|spec| spec.exposed);
    // Drop the base stock and bottom-entry holes/seats below the rear wedge
    // corner so the clip leaves a solid with unobstructed bottom-entry screws.
    // Remove horizontal underside exposed-weight pockets so they do not turn
    // into buried internal voids once the wedge extends below `old_base`.
    let stock_min = bodies[index]
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::Extrude { z_min, .. } => Some(*z_min),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    if stock_min.is_finite() {
        let extended = z_rear - 1.0;
        let mut removed_exposed_pocket = false;
        let mut cone_extensions: Vec<BodyOp> = Vec::new();
        let body_ref = &mut bodies[index].body;
        body_ref.ops.retain(|op| {
            if has_exposed_weight
                && let BodyOp::SubtractPrism {
                    z_min,
                    semantic: Some(FeatureSemantic::WeightPocket),
                    ..
                } = op
                && (*z_min - stock_min).abs() < 1e-6
            {
                removed_exposed_pocket = true;
                return false;
            }
            true
        });
        for op in body_ref.ops.iter_mut() {
            match op {
                BodyOp::Extrude { z_min, .. }
                | BodyOp::UnionPrism { z_min, .. }
                | BodyOp::UnionCylinder { z_min, .. }
                    if (*z_min - stock_min).abs() < 1e-6 =>
                {
                    *z_min = extended;
                }
                BodyOp::SubtractCylinder {
                    z_min, semantic, ..
                }
                | BodyOp::SubtractPrism {
                    z_min, semantic, ..
                } if *semantic != Some(FeatureSemantic::WeightPocket)
                    && *z_min <= stock_min + 1e-6
                    && *z_min > extended =>
                {
                    *z_min = extended;
                }
                BodyOp::SubtractCone {
                    id,
                    at,
                    r_bottom,
                    z_min,
                    semantic,
                    ..
                } if *z_min <= stock_min + 1e-6 && *z_min > extended => {
                    // Keep the countersink cone angle intact and add a straight
                    // clearance extension underneath so the wedge cannot bury it.
                    cone_extensions.push(BodyOp::SubtractCylinder {
                        id: format!("{id}:wedge-ext"),
                        at: *at,
                        radius: *r_bottom,
                        z_min: extended,
                        z_max: *z_min,
                        semantic: *semantic,
                    });
                }
                _ => {}
            }
        }
        for ext in cone_extensions {
            let ext_id = unique_op_id_in_ops(&body_ref.ops, ext.id());
            if let BodyOp::SubtractCylinder {
                at,
                radius,
                z_min,
                z_max,
                semantic,
                ..
            } = ext
            {
                body_ref.ops.push(BodyOp::SubtractCylinder {
                    id: ext_id,
                    at,
                    radius,
                    z_min,
                    z_max,
                    semantic,
                });
            }
        }
        if removed_exposed_pocket {
            push_warning(
                diagnostics,
                "typing-wedge-exposed-weight",
                "Removed horizontal exposed-weight pocket under the typing wedge; \
                 the weight is seated flush on the sloped underside surface."
                    .into(),
                vec![body_ref.id.clone()],
            );
        }
    }
    let body = &mut bodies[index].body;
    body.z = Some(z_rear);
    body.thickness = floor_top - z_rear;
    // Kept solid: `z >= z_front - (y - lo.y) * tan(theta)`; the outward normal
    // points downward-front into the removed wedge half-space.
    let origin = Vec3 {
        x: cx,
        y: lo.y,
        z: z_front,
    };
    let normal = Vec3 {
        x: 0.0,
        y: -sin,
        z: -cos,
    };
    let id = unique_op_id_in_ops(&body.ops, "typing-wedge");
    body.ops.push(BodyOp::ClipPlane {
        id,
        origin,
        normal,
        semantic: Some(FeatureSemantic::TypingWedge),
    });
    // A Sandwich bottom starts life as a flat laser-cut `ClosedPlate` sheet;
    // the wedge turns it into a variable-thickness milled/printed foot while
    // its top face (the stack interface) stays flat. Say so instead of
    // silently emitting a sheet DXF that cannot be cut as drawn.
    if matches!(
        ctx.config.architecture,
        Some(EnclosureArchitecture::Sandwich { .. })
    ) {
        push_warning(
            diagnostics,
            "typing-wedge-sandwich",
            format!(
                "Typing angle {angle:.1}° wedges the Sandwich bottom plate from \
                 {:.2} mm at the front to {:.2} mm at the rear; it is no longer a flat \
                 laser-cut sheet and must be milled or printed as a wedge.",
                floor_top - z_front,
                floor_top - z_rear
            ),
            vec![body.id.clone()],
        );
    }
    // Seat exposed underside weights flush against the sloped underside plane:
    // rotate the local frame by `-theta` about X so local `+Z` aligns with the
    // plane normal `(0, sin(theta), cos(theta))`, with the weight's top mating
    // face landing cleanly on the sloped underside (zero solid overlap).
    for spec in ctx
        .config
        .attachments
        .weights
        .iter()
        .filter(|spec| spec.exposed)
    {
        let weight_id = format!("weight:{}", spec.id);
        let Some(weight) = bodies.iter_mut().find(|shell| shell.body.id == weight_id) else {
            continue;
        };
        if weight.contours.is_empty() {
            continue;
        }
        let (wlo, whi) = contour_bounds(&weight.contours);
        let center_y = (wlo.y + whi.y) / 2.0;
        if !center_y.is_finite() {
            continue;
        }
        let z_top = weight.body.z.unwrap_or(0.0) + weight.body.thickness;
        let pose = Pose3 {
            origin: Vec3 {
                x: 0.0,
                y: center_y * (1.0 - cos) - z_top * sin,
                z: sloped.height_at(center_y) + center_y * sin - z_top * cos,
            },
            x_axis: Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            y_axis: Vec3 {
                x: 0.0,
                y: cos,
                z: -sin,
            },
            z_axis: Vec3 {
                x: 0.0,
                y: sin,
                z: cos,
            },
        };
        if pose.validate().is_ok() {
            weight.body.pose = pose;
        }
    }
    Some(sloped)
}
