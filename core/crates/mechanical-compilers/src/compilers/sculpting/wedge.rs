use super::*;
use crate::geometry2d::{centered_rect, contour_bounds, overlaps};
use crate::mechanical::{dfm, part_geometry};
use boardstudio_contracts::polygon_contains;

/// Battery pocket subtraction staged by the underside sculpting pass.
enum BatteryPocketCut {
    /// Level pocket from the flat cell bottom to the floor top.
    Horizontal {
        ring: ExactRing,
        z_min: f64,
        z_max: f64,
    },
    /// Blind pocket whose floor plane runs parallel to the sloped underside.
    Sloped {
        ring: ExactRing,
        z_max: f64,
        floor_origin: Vec3,
        floor_normal: Vec3,
    },
}

/// Check whether a recessed pocket overlaps any horizontal internal weight bay,
/// emitting `mechanical:battery-weight-overlap` at `severity`.
fn check_weight_overlaps(
    ctx: &CompileContext<'_>,
    diagnostics: &mut Vec<Finding>,
    points: &[Vec2],
    center: Vec2,
    severity: Severity,
) -> bool {
    let mut overlapped = false;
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
        if overlaps(points, &weight) {
            overlapped = true;
            let tail = if severity == Severity::Error {
                " The pocket was not cut."
            } else {
                ""
            };
            push_finding(
                diagnostics,
                "battery-weight-overlap",
                severity.clone(),
                format!(
                    "The recessed battery pocket overlaps weight bay '{}'; review the \
                     underside layout.{tail}",
                    spec.id
                ),
                vec!["battery".into(), format!("weight:{}", spec.id)],
            );
        }
    }
    overlapped
}

/// Cut the typing/tenting wedge into `BottomCase`, keeping `pcb_top = 0`
/// axis-aligned: the PCB, switches, and plate stay put while the underside
/// plane drops toward the rear and/or the low side so the board tilts on the
/// desk.
///
/// When the datums recessed the cell into the wedge, a `BatteryPocket` cut is
/// staged alongside the 3D `TypingWedge` clip: the level `SubtractPrism` runs
/// before the clip, while a `SubtractSlopedPocket` whose floor follows the
/// underside runs after it when the cell tilts with the plane. Returns the
/// sloped cell pose when the battery follows the underside.
pub(super) fn apply_typing_wedge(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
) -> Option<Pose3> {
    let profile = &ctx.config.exterior_profile;
    if !SlopedUnderside::has_underside_tilt(profile) {
        return None;
    }
    let index = shell_index(bodies, BodyRole::BottomCase)?;
    let (lo, hi) = contour_bounds(&bodies[index].contours);
    let span_y = hi.y - lo.y;
    if profile.typing_angle_deg > 0.0 && (!span_y.is_finite() || span_y <= 1e-6) {
        return None;
    }
    let span_x = hi.x - lo.x;
    if profile.tenting_angle_deg.abs() > 1e-9 && (!span_x.is_finite() || span_x <= 1e-6) {
        return None;
    }
    let old_base = bodies[index].body.z.unwrap_or(0.0);
    let floor_top = old_base + bodies[index].body.thickness;
    let mut z_front = old_base;
    let sloped_zero = SlopedUnderside::from_tilt_angles(
        profile.typing_angle_deg,
        profile.tenting_angle_deg,
        lo,
        hi,
        0.0,
    )?;
    if ensure_ops_shell(&mut bodies[index], fillet_ops).is_err() {
        let shell = &bodies[index];
        push_lower_warning(shell, diagnostics);
        return None;
    }
    let body_id = bodies[index].body.id.clone();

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
    let sloped_mode = ctx.datums.battery_sloped;
    let footprint_sloped = sloped_mode.then_some(&sloped_zero);
    if let Some(battery) = battery_recess {
        let keepout = part_geometry::effective_battery_keepout(
            battery,
            footprint_sloped,
            ctx.config.clearance,
        );
        let mut points = keepout.clone();
        let mut ring = ExactRing::from_polygon(&keepout);
        if dfm::bottom_rules(ctx.config).is_some_and(|rules| rules.pocket_tool.is_some()) {
            let depth = floor_top - ctx.datums.battery_z;
            if let Some(radius) = dfm::cavity_corner_radius(ctx.config, &body_id, depth) {
                let expanded_margin = dfm::cavity_clearance(ctx.config.clearance, Some(radius));
                let expanded = part_geometry::effective_battery_keepout(
                    battery,
                    footprint_sloped,
                    expanded_margin,
                );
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
        // Highest `z_front` that still leaves `min_floor` perpendicular stock
        // between the pocket floor and the sloped underside at the pocket entry
        // (or between the tilted cell top and the battery ceiling).
        max_front_for_battery = Some(if sloped_mode {
            let battery_ceiling_z = ctx.datums.battery_z + ctx.datums.battery_height;
            sloped_zero.max_origin_z_for_sloped_pocket(
                battery_ceiling_z,
                floor_top,
                battery,
                &points,
                min_floor,
            )
        } else {
            ctx.datums.battery_z
                - sloped_zero.max_height_under_polygon(&points)
                - min_floor / sloped_zero.cos
        });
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
            && z_front > limit + 1e-6
        {
            z_front = limit;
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

    let sloped = SlopedUnderside::from_tilt_angles(
        profile.typing_angle_deg,
        profile.tenting_angle_deg,
        lo,
        hi,
        z_front,
    )?;
    let z_deepest = sloped.min_height_over_bounds(lo, hi);

    let mut battery_pose = None;
    let mut pocket_to_cut: Option<BatteryPocketCut> = None;
    if let (Some(battery), Some(ring), Some(points)) =
        (battery_recess, pocket_ring.take(), pocket_points.take())
    {
        let center = Vec2 {
            x: (lo.x + hi.x) / 2.0,
            y: (lo.y + hi.y) / 2.0,
        };
        if sloped_mode {
            let battery_ceiling_z = ctx.datums.battery_z + ctx.datums.battery_height;
            let top_offset = sloped.sloped_battery_top_offset(battery);
            let stock_for_ceiling =
                (battery_ceiling_z - top_offset - sloped.height_at(battery.at)) * sloped.cos;
            let stock_for_entry =
                (floor_top - 1e-3 - sloped.max_height_under_polygon(&points)) * sloped.cos;
            let floor_stock = ctx
                .config
                .bottom_thickness
                .min(stock_for_ceiling)
                .min(stock_for_entry);
            if !floor_stock.is_finite() || floor_stock < min_floor - 1e-6 {
                push_finding(
                    diagnostics,
                    "battery-tilt-clearance",
                    Severity::Error,
                    format!(
                        "The sloped battery pocket would leave only {floor_stock:.2} mm of \
                         perpendicular floor below the tilted underside; {min_floor:.2} mm is \
                         required. The pocket was not cut."
                    ),
                    vec!["battery".into(), body_id.clone()],
                );
            } else if !check_weight_overlaps(ctx, diagnostics, &points, center, Severity::Error) {
                let up = Vec3 {
                    x: -sloped.normal.x,
                    y: -sloped.normal.y,
                    z: -sloped.normal.z,
                };
                let floor_origin = Vec3 {
                    x: sloped.origin.x + up.x * floor_stock,
                    y: sloped.origin.y + up.y * floor_stock,
                    z: sloped.origin.z + up.z * floor_stock,
                };
                let floor_z_at_center = sloped.height_at(battery.at) + floor_stock / sloped.cos;
                battery_pose = Some(sloped.battery_pose_on_floor(battery, floor_z_at_center));
                pocket_to_cut = Some(BatteryPocketCut::Sloped {
                    ring,
                    z_max: floor_top,
                    floor_origin,
                    floor_normal: sloped.normal,
                });
                if dfm::bottom_rules(ctx.config).is_some_and(|rules| rules.pocket_tool.is_some()) {
                    push_warning(
                        diagnostics,
                        "battery-sloped-cnc",
                        "Sloped internal battery pocket follows the underside tilt and requires \
                         3D printing or 5-axis CNC; uncheck 'Follow underside slope' for a 3-axis \
                         horizontal pocket."
                            .into(),
                        vec!["battery".into(), body_id.clone()],
                    );
                }
            }
        } else {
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
                check_weight_overlaps(ctx, diagnostics, &points, center, Severity::Warning);
                pocket_to_cut = Some(BatteryPocketCut::Horizontal {
                    ring,
                    z_min: ctx.datums.battery_z,
                    z_max: floor_top,
                });
            }
        }
    }

    let has_exposed_weight = ctx
        .config
        .attachments
        .weights
        .iter()
        .any(|spec| spec.exposed);
    // Drop the base stock and bottom-entry holes/seats below the deepest wedge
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
        let extended = z_deepest - 1.0;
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
    body.z = Some(z_deepest);
    body.thickness = floor_top - z_deepest;
    // Kept solid: `dot(p - origin, normal) <= 0`; the outward normal points
    // downward into the removed wedge half-space.
    let clip_id = unique_op_id_in_ops(&body.ops, "typing-wedge");
    let clip = BodyOp::ClipPlane {
        id: clip_id,
        origin: sloped.origin,
        normal: sloped.normal,
        semantic: Some(FeatureSemantic::TypingWedge),
    };
    match pocket_to_cut {
        Some(BatteryPocketCut::Sloped {
            ring,
            z_max,
            floor_origin,
            floor_normal,
        }) => {
            // The pocket floor is parallel to (and above) the clipped
            // underside, so its blind subtraction must follow the wedge plane.
            body.ops.push(clip);
            let id = unique_op_id_in_ops(&body.ops, "battery-pocket");
            body.ops.push(BodyOp::SubtractSlopedPocket {
                id,
                ring,
                z_max,
                floor_origin,
                floor_normal,
                semantic: Some(FeatureSemantic::BatteryPocket),
            });
        }
        Some(BatteryPocketCut::Horizontal { ring, z_min, z_max }) => {
            // The pocket cut must run before the 3D wedge clip so the sloped
            // plane is the final B-rep boolean and the pocket floor stays
            // perpendicular-checked.
            let id = unique_op_id_in_ops(&body.ops, "battery-pocket");
            body.ops.push(BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::BatteryPocket),
            });
            body.ops.push(clip);
        }
        None => body.ops.push(clip),
    }
    // A Sandwich bottom starts life as a flat laser-cut `ClosedPlate` sheet;
    // the wedge turns it into a variable-thickness milled/printed foot while
    // its top face (the stack interface) stays flat. Say so instead of
    // silently emitting a sheet DXF that cannot be cut as drawn.
    if matches!(
        ctx.config.architecture,
        Some(EnclosureArchitecture::Sandwich { .. })
    ) {
        let tilt = if profile.typing_angle_deg > 0.0 {
            format!("Typing angle {:.1}°", profile.typing_angle_deg)
        } else {
            format!("Tenting angle {:.1}°", profile.tenting_angle_deg)
        };
        push_warning(
            diagnostics,
            "typing-wedge-sandwich",
            format!(
                "{tilt} wedges the Sandwich bottom plate from {:.2} mm at the shallow edge to \
                 {:.2} mm at the deepest corner; it is no longer a flat laser-cut sheet and must \
                 be milled or printed as a wedge.",
                floor_top - z_front,
                floor_top - z_deepest
            ),
            vec![body_id],
        );
    }
    // Seat exposed underside weights flush against the sloped underside plane:
    // build the plane frame so local `+Z` aligns with the plane normal, with
    // the weight's top mating face landing cleanly on the sloped underside
    // (zero solid overlap).
    let (plane_x, plane_y, up) = sloped.sloped_frame();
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
        let center = Vec2 {
            x: (wlo.x + whi.x) / 2.0,
            y: (wlo.y + whi.y) / 2.0,
        };
        if !center.is_finite() {
            continue;
        }
        let z_top = weight.body.z.unwrap_or(0.0) + weight.body.thickness;
        let target = Vec3 {
            x: center.x,
            y: center.y,
            z: sloped.height_at(center),
        };
        let pose = Pose3 {
            origin: Vec3 {
                x: target.x - plane_x.x * center.x - plane_y.x * center.y - up.x * z_top,
                y: target.y - plane_x.y * center.x - plane_y.y * center.y - up.y * z_top,
                z: target.z - plane_x.z * center.x - plane_y.z * center.y - up.z * z_top,
            },
            x_axis: plane_x,
            y_axis: plane_y,
            z_axis: up,
        };
        if pose.validate().is_ok() {
            weight.body.pose = pose;
        }
    }
    battery_pose
}
