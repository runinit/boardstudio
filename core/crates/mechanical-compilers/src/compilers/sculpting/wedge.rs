use super::*;
use crate::geometry2d::{centered_rect, contour_bounds, overlaps};
use crate::mechanical::{dfm, part_geometry};
use boardstudio_contracts::polygon_contains;

/// Cut the typing-angle wedge into `BottomCase`, keeping `pcb_top = 0`
/// axis-aligned: the PCB, switches, and plate stay put while the underside
/// plane drops toward the rear so the board tilts toward the user on the desk.
///
/// When the datums recessed the cell into the wedge, a `BatteryPocket`
/// `SubtractPrism` is cut from the battery bottom to the flat floor top before
/// the `TypingWedge` clip so the sloped underside backfills the pocket.
/// Returns the sloped underside plane when the wedge was cut.
pub(super) fn apply_typing_wedge(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
) -> Option<SlopedUnderside> {
    let angle = ctx.config.exterior_profile.typing_angle_deg;
    if !angle.is_finite() || angle <= 0.0 {
        return None;
    }
    let theta = angle.to_radians();
    let (sin, cos) = theta.sin_cos();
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
    let body_id = bodies[index].body.id.clone();
    let old_base = bodies[index].body.z.unwrap_or(0.0);
    let floor_top = old_base + bodies[index].body.thickness;
    let mut z_front = old_base;

    // A pocket is only needed when the solver actually recessed the cell below
    // the flat floor top and the config still asks for a wedge recess.
    let battery_recess = ctx
        .datums
        .battery_recessed
        .then_some(ctx.config.battery.as_ref())
        .flatten()
        .filter(|battery| battery.recess_in_wedge && floor_top > ctx.datums.battery_z + 1e-6);
    let min_floor = dfm::bottom_rules(ctx.config)
        .map_or(1.0, |rules| rules.min_pocket_floor.0)
        .max(1.0);
    let mut pocket_ring: Option<ExactRing> = None;
    let mut pocket_points: Option<Vec<Vec2>> = None;
    let mut max_front_for_battery: Option<f64> = None;
    if let Some(battery) = battery_recess {
        let keepout = part_geometry::battery_keepout(battery, ctx.config.clearance);
        let mut points = keepout.clone();
        let mut ring = ExactRing::from_polygon(&keepout);
        if dfm::bottom_rules(ctx.config).is_some_and(|rules| rules.pocket_tool.is_some()) {
            let depth = floor_top - ctx.datums.battery_z;
            if let Some(radius) = dfm::cavity_corner_radius(ctx.config, &body_id, depth) {
                let expanded_margin = dfm::cavity_clearance(ctx.config.clearance, Some(radius));
                let expanded = part_geometry::battery_keepout(battery, expanded_margin);
                let outer = bodies[index]
                    .contours
                    .iter()
                    .find(|contour| !contour.hole && polygon_contains(&contour.points, battery.at))
                    .or_else(|| bodies[index].contours.iter().find(|contour| !contour.hole));
                if let Some(outer) = outer
                    && let Some(((_, sampled), (_, exact))) = crate::case::fillet_profile_with_arcs(
                        &outer.points,
                        std::slice::from_ref(&expanded),
                        &outer.points,
                        radius,
                        false,
                    )
                {
                    ring = exact
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| ExactRing::from_polygon(&expanded));
                    points = sampled.into_iter().next().unwrap_or(expanded);
                } else {
                    ring = ExactRing::from_polygon(&expanded);
                    points = expanded;
                }
            }
        }
        let y_min_pocket = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        // Highest `z_front` that still leaves `min_floor` perpendicular stock
        // above the pocket floor at the pocket's front edge.
        max_front_for_battery = Some(
            ctx.datums.battery_z + (y_min_pocket - lo.y) * theta.tan() - min_floor / theta.cos(),
        );
        pocket_ring = Some(ring);
        pocket_points = Some(points);
    }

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
                vec![body_id.clone()],
            );
        }
        if let Some(limit) = max_front_for_battery
            && requested > limit + 1e-6
        {
            z_front = z_front.min(limit);
            push_warning(
                diagnostics,
                "battery-tilt-clearance",
                format!(
                    "The requested front chin leaves less than {min_floor:.2} mm of sloped floor \
                     above the battery pocket; the wedge front was lowered to {limit:.2} mm."
                ),
                vec!["battery".into(), body_id.clone()],
            );
        }
    }

    let sloped = SlopedUnderside::from_typing_angle(angle, Vec2 { x: cx, y: lo.y }, z_front)?;
    let z_rear = sloped.height_at(Vec2 { x: cx, y: hi.y });

    let mut pocket_to_cut: Option<(ExactRing, f64, f64)> = None;
    if let (Some(ring), Some(points)) = (pocket_ring.take(), pocket_points.take()) {
        let perpendicular = sloped.perpendicular_thickness(&points, ctx.datums.battery_z);
        if perpendicular < min_floor - 1e-6 {
            push_finding(
                diagnostics,
                "battery-tilt-clearance",
                Severity::Error,
                format!(
                    "The battery pocket would leave only {perpendicular:.2} mm of perpendicular \
                     floor below the sloped underside; {min_floor:.2} mm is required. The pocket \
                     was not cut."
                ),
                vec!["battery".into(), body_id.clone()],
            );
        } else {
            let center = Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: (lo.y + hi.y) / 2.0,
            };
            for spec in ctx
                .config
                .attachments
                .weights
                .iter()
                .filter(|spec| !spec.exposed)
            {
                let weight: Vec<Vec2> = centered_rect(Vec2 {
                    x: spec.width,
                    y: spec.depth,
                })
                .into_iter()
                .map(|p| Vec2 {
                    x: center.x + spec.offset.x + p.x,
                    y: center.y + spec.offset.y + p.y,
                })
                .collect();
                if overlaps(&points, &weight) {
                    push_warning(
                        diagnostics,
                        "battery-weight-overlap",
                        format!(
                            "The recessed battery pocket overlaps weight bay '{}'; review the \
                             underside layout.",
                            spec.id
                        ),
                        vec!["battery".into(), format!("weight:{}", spec.id)],
                    );
                }
            }
            pocket_to_cut = Some((ring, ctx.datums.battery_z, floor_top));
        }
    }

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
                } if !matches!(
                    *semantic,
                    Some(FeatureSemantic::WeightPocket | FeatureSemantic::BatteryPocket)
                ) && *z_min <= stock_min + 1e-6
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
    // The pocket cut must run before the 3D wedge clip so the sloped plane is
    // the final B-rep boolean and the pocket floor stays perpendicular-checked.
    if let Some((ring, z_min, z_max)) = pocket_to_cut {
        let id = unique_op_id_in_ops(&body.ops, "battery-pocket");
        body.ops.push(BodyOp::SubtractPrism {
            id,
            ring,
            z_min,
            z_max,
            semantic: Some(FeatureSemantic::BatteryPocket),
        });
    }
    // Kept solid: `z >= z_front - (y - lo.y) * tan(theta)`; the outward normal
    // points downward-front into the removed wedge half-space.
    let id = unique_op_id_in_ops(&body.ops, "typing-wedge");
    body.ops.push(BodyOp::ClipPlane {
        id,
        origin: sloped.origin,
        normal: sloped.normal,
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
            vec![body_id],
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
                z: sloped.height_at(Vec2 { x: cx, y: center_y }) + center_y * sin - z_top * cos,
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
