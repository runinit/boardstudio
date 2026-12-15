use super::*;
use crate::geometry::exact_ring_overlaps_polygon;
use crate::geometry2d::{centered_rect, contour_bounds};
use crate::mechanical::tilt::ResolvedUnderside;
use crate::mechanical::{battery_fit, dfm};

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

/// Shared check ensuring a CNC cutter-expanded pocket does not breach
/// assembly contours or clip mounts/closures beyond `config.clearance`.
fn check_cnc_pocket_access(
    ctx: &CompileContext<'_>,
    body_id: &str,
    ring: &ExactRing,
    points: &[Vec2],
    depth_mm: f64,
    shell_contours: &[Contour],
    diagnostics: &mut Vec<Finding>,
) -> bool {
    if dfm::cavity_corner_radius(ctx.config, body_id, depth_mm).is_none() {
        return false;
    }
    let prior_access_error = diagnostics.iter().any(|d| {
        d.severity == Severity::Error
            && (d.id == "mechanical:battery-cable-containment"
                || d.id.starts_with("mechanical:battery-mount:"))
    });
    let closures: Vec<_> = ctx
        .config
        .active_closure_mounts()
        .map(|m| m.mount.clone())
        .collect();
    let mut findings = Vec::new();
    battery_fit::check_recessed_pocket_access(
        ring,
        points,
        ctx.contours,
        None,
        shell_contours,
        &ctx.config.mounts,
        &closures,
        ctx.config.architecture.is_gasket(),
        &mut findings,
    );
    if findings.is_empty() {
        return prior_access_error;
    }
    let mut push_unique = |id: String, message: &str, targets: Vec<String>| {
        if !diagnostics.iter().any(|d| d.id == id) {
            diagnostics.push(case_finding(id, Severity::Error, message, targets));
        }
    };
    for finding in &findings {
        match &finding.reason {
            battery_fit::BatteryBlockReason::MountOverlap(mount_id) => {
                push_unique(
                    format!("mechanical:battery-mount:{mount_id}"),
                    "Mount overlaps the battery access or recessed pocket envelope.",
                    vec!["battery".into(), mount_id.clone()],
                );
            }
            battery_fit::BatteryBlockReason::CableContainment
            | battery_fit::BatteryBlockReason::PocketContainment => {
                push_unique(
                    "mechanical:battery-cable-containment".into(),
                    "Recessed CNC battery pocket clearance envelope crosses the assembly outline.",
                    vec!["battery".into()],
                );
            }
            _ => {}
        }
    }
    prior_access_error || !findings.is_empty()
}

/// Whether an overlapping skirt seat blocks a recessed pocket: the pocket
/// ring must keep the overlap edge-clearance web from the shell outer
/// contours so it never undercuts the skirt seat wall.
fn overlap_skirt_blocks_pocket(
    ctx: &CompileContext<'_>,
    body_id: &str,
    points: &[Vec2],
    shell_contours: &[Contour],
    diagnostics: &mut Vec<Finding>,
) -> bool {
    let Some(overlap) =
        crate::mechanical::tilt::overlap_spec_for_architecture(&ctx.config.architecture)
    else {
        return false;
    };
    if crate::mechanical::tilt::pocket_clears_overlap_skirt(points, shell_contours, &overlap) {
        return false;
    }
    diagnostics.push(case_finding(
        "mechanical:battery-pocket-skirt-clearance",
        Severity::Error,
        format!(
            "The recessed battery pocket breaks the {:.2} mm overlap edge clearance to the shell wall; \
             narrow the cell or move it inward. The pocket was not cut.",
            overlap.edge_clearance_mm.max(0.0),
        ),
        vec!["battery".into(), body_id.into()],
    ));
    true
}

/// Whether socket hardware blocks an under-controller recessed pocket: the
/// pocket ring must not break into housings, carriers, pins, or tails across
/// a shared Z band. Manual batteries and unready mounts never block here
/// (resolution already reports their cause).
fn under_controller_hardware_blocks_pocket(
    ctx: &CompileContext<'_>,
    battery: &MechanicalBattery,
    points: &[Vec2],
    pocket_z_band: (f64, f64),
    body_id: &str,
    diagnostics: &mut Vec<Finding>,
) -> bool {
    use boardstudio_core_mechanical_base::mechanical::battery_under_controller as under;
    let BatteryPlacement::UnderController { part_id } = &battery.placement else {
        return false;
    };
    let Some(mount) = ctx.battery_mount else {
        return false;
    };
    let Some(volume_id) = under::pocket_hits_mount_hardware(points, pocket_z_band, mount) else {
        return false;
    };
    diagnostics.push(case_finding(
        "mechanical:battery-under-controller-pocket",
        Severity::Error,
        format!(
            "The recessed battery pocket would break into socket hardware '{volume_id}' under controller \
             {part_id:?}; route the cable exit through the corridor open ends. The pocket was not cut."
        ),
        vec!["battery".into(), part_id.clone(), body_id.into()],
    ));
    true
}

/// Check whether a recessed pocket overlaps any horizontal internal weight bay,
/// emitting `mechanical:battery-weight-overlap` at `severity`.
fn check_weight_overlaps(
    ctx: &CompileContext<'_>,
    diagnostics: &mut Vec<Finding>,
    ring: &ExactRing,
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
        if exact_ring_overlaps_polygon(ring, &weight) {
            overlapped = true;
            let tail = if severity == Severity::Error {
                " The pocket was not cut."
            } else {
                ""
            };
            diagnostics.push(case_finding(
                "mechanical:battery-weight-overlap",
                severity.clone(),
                format!(
                    "The recessed battery pocket overlaps weight bay '{}'; review the \
                     underside layout.{tail}",
                    spec.id
                ),
                vec!["battery".into(), format!("weight:{}", spec.id)],
            ));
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
) -> (Option<Pose3>, Option<SlopedPlaneSpec>) {
    let profile = &ctx.config.exterior_profile;
    if !SlopedUnderside::has_underside_tilt(profile) {
        return (None, None);
    }
    let Some(index) = shell_index(bodies, BodyRole::BottomCase) else {
        return (None, None);
    };
    let (lo, hi) = contour_bounds(&bodies[index].contours);
    let span_y = hi.y - lo.y;
    if profile.typing_angle_deg > 0.0 && (!span_y.is_finite() || span_y <= 1e-6) {
        return (None, None);
    }
    let span_x = hi.x - lo.x;
    if profile.tenting_angle_deg.abs() > 1e-9 && (!span_x.is_finite() || span_x <= 1e-6) {
        return (None, None);
    }
    // The nominal (pre-wedge) base and floor come from the solved datums, not
    // the shell scalars: the shell builder already tilted `body.z` down to
    // `z_deepest`, so reading the base from the body would apply the tilt twice.
    let old_base = ctx.datums.bottom_z;
    let floor_top = ctx.datums.floor_z;
    let Some(sloped_zero) = SlopedUnderside::from_tilt_angles(
        profile.typing_angle_deg,
        profile.tenting_angle_deg,
        lo,
        hi,
        0.0,
    ) else {
        return (None, None);
    };
    // BottomEntry holes, seats, and countersinks arrive pre-extended to the
    // tilt stock floor (`z_deepest - 1.0`) from joint lowering; sculpting only
    // clips and pockets.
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
    let pocket_tool =
        dfm::bottom_rules(ctx.config).is_some_and(|rules| rules.pocket_tool.is_some());
    let battery_ceiling_z = ctx.datums.battery_z + ctx.datums.battery_height;
    let mut pocket: Option<(ExactRing, Vec<Vec2>)> = None;
    let mut max_front_for_battery: Option<f64> = None;
    let sloped_mode = ctx.datums.battery_sloped;
    let footprint_sloped = sloped_mode.then_some(&sloped_zero);
    if let Some(battery) = battery_recess {
        let (ring, points) = battery_fit::build_battery_pocket_geometry(
            ctx.config,
            &body_id,
            &bodies[index].contours,
            battery,
            footprint_sloped,
            floor_top - ctx.datums.battery_z,
        );
        // Highest `z_front` that still leaves `min_floor` perpendicular stock
        // between the pocket floor and the sloped underside at the pocket entry
        // (or between the tilted cell top and the battery ceiling).
        max_front_for_battery = Some(if sloped_mode {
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
        pocket = Some((ring, points));
    }

    // Resolve the final wedge plane through the shared underside helper so
    // the clip matches the pre-extended shell stock exactly (same chin clamp,
    // same battery front limit, same `z_deepest`).
    let Some(resolved) = ResolvedUnderside::resolve(
        ctx.config,
        ctx.datums,
        &bodies[index].contours,
        old_base,
        floor_top,
        max_front_for_battery,
        &body_id,
        diagnostics,
    ) else {
        return (None, None);
    };
    let sloped = resolved.plane;
    let z_front = resolved.z_front;
    let z_deepest = resolved.z_deepest;
    // Plane frame: local `+Z` (`up`) is the inward plane normal.
    let (plane_x, plane_y, up) = sloped.sloped_frame();

    let mut battery_pose = None;
    let mut underside_floor_offset = ctx.config.bottom_thickness.max(min_floor);
    let mut pocket_to_cut: Option<BatteryPocketCut> = None;
    if let (Some(battery), Some((ring, points))) = (battery_recess, pocket) {
        let center = Vec2 {
            x: (lo.x + hi.x) / 2.0,
            y: (lo.y + hi.y) / 2.0,
        };
        // Perpendicular stock left below the pocket floor along the tilted underside.
        let floor_stock = if sloped_mode {
            let top_offset = sloped.sloped_battery_top_offset(battery);
            let stock_for_ceiling =
                (battery_ceiling_z - top_offset - sloped.height_at(battery.at)) * sloped.cos;
            let stock_for_entry =
                (floor_top - 1e-3 - sloped.max_height_under_polygon(&points)) * sloped.cos;
            ctx.config
                .bottom_thickness
                .min(stock_for_ceiling)
                .min(stock_for_entry)
        } else {
            sloped.perpendicular_thickness(&points, ctx.datums.battery_z)
        };
        let pocket_band = (ctx.datums.battery_z, floor_top);
        let skirt_blocked = overlap_skirt_blocks_pocket(
            ctx,
            &body_id,
            &points,
            &bodies[index].contours,
            diagnostics,
        );
        let hardware_blocked = under_controller_hardware_blocks_pocket(
            ctx,
            battery,
            &points,
            pocket_band,
            &body_id,
            diagnostics,
        );
        if !floor_stock.is_finite() || floor_stock < min_floor - 1e-6 {
            let (label, underside) = if sloped_mode {
                ("sloped battery pocket", "tilted")
            } else {
                ("battery pocket", "sloped")
            };
            diagnostics.push(case_finding(
                "mechanical:battery-tilt-clearance",
                Severity::Error,
                format!(
                    "The {label} would leave only {floor_stock:.2} mm of perpendicular floor \
                     below the {underside} underside; {min_floor:.2} mm is required. The pocket \
                     was not cut."
                ),
                vec!["battery".into(), body_id.clone()],
            ));
        } else if !skirt_blocked
            && !hardware_blocked
            && !check_cnc_pocket_access(
                ctx,
                &body_id,
                &ring,
                &points,
                floor_top - ctx.datums.battery_z,
                &bodies[index].contours,
                diagnostics,
            )
        {
            if !sloped_mode {
                check_weight_overlaps(ctx, diagnostics, &ring, center, Severity::Warning);
                pocket_to_cut = Some(BatteryPocketCut::Horizontal {
                    ring,
                    z_min: ctx.datums.battery_z,
                    z_max: floor_top,
                });
            } else if !check_weight_overlaps(ctx, diagnostics, &ring, center, Severity::Error) {
                underside_floor_offset = floor_stock;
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
                if pocket_tool {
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
        }
    }

    // The shell stock already extends to `z_deepest - 1.0` and joint
    // holes/seats/countersinks arrive pre-extended (Stage 2 + joint lowering),
    // so the wedge only stamps the reference scalars, pockets, and clip here.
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
    // Overlapping skirts share this resolved underside: trim the descending
    // top stock to the offset wedge plane so the skirt lower edge is
    // `max(parting - drop, height_at(xy) + edge_clearance)` at every XY. The
    // flat band stays as extruded (the deepest corner still reaches the drop
    // line); the plane only removes stock poking below the offset wedge. This
    // runs here — not in the shell builders — because CAD requires 3D ops
    // after every 2.5D cut, and this plane is the final bottom authority (chin
    // and battery limits included). Bezel, blind receivers, and manual/port
    // cuts above the plane are untouched, the seam seal lives on other bodies,
    // and no new stock is emitted.
    if let Some(overlap) =
        crate::mechanical::tilt::overlap_spec_for_architecture(&ctx.config.architecture)
    {
        let clearance = overlap.edge_clearance_mm.max(0.0);
        if let Some(top_index) = shell_index(bodies, BodyRole::TopCase) {
            let has_skirt = bodies[top_index]
                .body
                .ops
                .iter()
                .any(|op| op.id().starts_with("overlap-skirt:"));
            if has_skirt {
                let top = &mut bodies[top_index].body;
                let id = unique_op_id_in_ops(&top.ops, "overlap-skirt-clip");
                top.ops.push(BodyOp::ClipPlane {
                    id,
                    origin: Vec3 {
                        x: sloped.origin.x,
                        y: sloped.origin.y,
                        z: sloped.origin.z + clearance,
                    },
                    normal: sloped.normal,
                    semantic: None,
                });
            }
        }
    }
    // A Sandwich bottom starts life as a flat laser-cut `ClosedPlate` sheet;
    // the wedge turns it into a variable-thickness milled/printed foot while
    // its top face (the stack interface) stays flat. Say so instead of
    // silently emitting a sheet DXF that cannot be cut as drawn.
    if matches!(
        ctx.config.architecture,
        EnclosureArchitecture::Sandwich { .. }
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
    // the plane frame's local `+Z` aligns with the plane normal, with the
    // weight's top mating face landing cleanly on the sloped underside (zero
    // solid overlap).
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
    let underside_plane =
        SlopedUnderside::supports_wedge_recess(ctx.config).then_some(SlopedPlaneSpec {
            origin: sloped.origin,
            normal: sloped.normal,
            floor_offset_mm: underside_floor_offset,
        });
    (battery_pose, underside_plane)
}

/// Carve a local interior flat-floor pocket downward into spare solid bottom
/// slab thickness when requested by a flat-bottomed build.
pub(super) fn apply_flat_floor_battery_pocket(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
) {
    if !ctx.datums.battery_recessed || !battery_fit::supports_flat_floor_pocket(ctx.config) {
        return;
    }
    let Some(battery) = ctx
        .config
        .battery
        .as_ref()
        .filter(|battery| battery.recess_in_floor)
    else {
        return;
    };
    let floor_top = ctx.datums.floor_z;
    if floor_top <= ctx.datums.battery_z + 1e-6 {
        return;
    }
    let Some(index) = shell_index(bodies, BodyRole::BottomCase) else {
        return;
    };
    let body_id = bodies[index].body.id.clone();
    let depth = floor_top - ctx.datums.battery_z;
    let min_floor = dfm::bottom_rules(ctx.config)
        .map_or(1.0, |rules| rules.min_pocket_floor.0)
        .max(1.0);
    let floor_stock = ctx.datums.battery_z - ctx.datums.bottom_z;
    if !floor_stock.is_finite() || floor_stock < min_floor - 1e-6 {
        diagnostics.push(case_finding(
            "mechanical:battery-floor-pocket-clearance",
            Severity::Error,
            format!(
                "The flat-floor battery pocket would leave only {floor_stock:.2} mm of solid \
                 floor; {min_floor:.2} mm is required. The pocket was not cut."
            ),
            vec!["battery".into(), body_id],
        ));
        return;
    }
    let (ring, points) = battery_fit::build_battery_pocket_geometry(
        ctx.config,
        &body_id,
        &bodies[index].contours,
        battery,
        None,
        depth,
    );
    let (lo, hi) = contour_bounds(&bodies[index].contours);
    let center = Vec2 {
        x: (lo.x + hi.x) / 2.0,
        y: (lo.y + hi.y) / 2.0,
    };
    let cnc_blocked = check_cnc_pocket_access(
        ctx,
        &body_id,
        &ring,
        &points,
        depth,
        &bodies[index].contours,
        diagnostics,
    );
    let skirt_blocked =
        overlap_skirt_blocks_pocket(ctx, &body_id, &points, &bodies[index].contours, diagnostics);
    let hardware_blocked = under_controller_hardware_blocks_pocket(
        ctx,
        battery,
        &points,
        (ctx.datums.battery_z, floor_top),
        &body_id,
        diagnostics,
    );
    let weight_conflicts = battery_fit::flat_floor_weight_conflicts(
        ctx.config,
        ctx.datums,
        &ring,
        center,
        &bodies[index].contours,
        min_floor,
    );
    let badge_conflicts =
        battery_fit::flat_floor_badge_conflicts(ctx.config, ctx.datums, &ring, center, min_floor);
    for conflict in &weight_conflicts {
        let message = if conflict.fastener_overlap {
            format!(
                "Exposed weight bay '{}' fastener bores intersect the recessed battery pocket. \
                 The pocket was not cut.",
                conflict.weight_id
            )
        } else if conflict.exposed {
            format!(
                "The recessed battery pocket leaves only {:.2} mm of floor web above \
                 exposed weight bay '{}'; {:.2} mm is required. The pocket was not cut.",
                conflict.remaining_web_mm, conflict.weight_id, conflict.required_mm
            )
        } else {
            format!(
                "The recessed battery pocket overlaps weight bay '{}'; review the \
                 underside layout. The pocket was not cut.",
                conflict.weight_id
            )
        };
        diagnostics.push(case_finding(
            "mechanical:battery-weight-overlap",
            Severity::Error,
            message,
            vec!["battery".into(), format!("weight:{}", conflict.weight_id)],
        ));
    }
    for conflict in &badge_conflicts {
        let message = if conflict.remaining_web_mm.is_finite() && conflict.remaining_web_mm <= 0.0 {
            format!(
                "Bottom badge '{}' breaks into the recessed battery pocket ({:.2} mm web; \
                 {:.2} mm is required). The pocket was not cut.",
                conflict.badge_id, conflict.remaining_web_mm, conflict.required_mm
            )
        } else if conflict.remaining_web_mm.is_finite() {
            format!(
                "The recessed battery pocket leaves only {:.2} mm of floor web above bottom \
                 badge '{}'; {:.2} mm is required. The pocket was not cut.",
                conflict.remaining_web_mm, conflict.badge_id, conflict.required_mm
            )
        } else {
            format!(
                "Bottom badge '{}' overlaps the recessed battery pocket. The pocket was not cut.",
                conflict.badge_id
            )
        };
        diagnostics.push(case_finding(
            "mechanical:battery-badge-overlap",
            Severity::Error,
            message,
            vec!["battery".into(), format!("badge:{}", conflict.badge_id)],
        ));
    }
    if cnc_blocked
        || skirt_blocked
        || hardware_blocked
        || !weight_conflicts.is_empty()
        || !badge_conflicts.is_empty()
    {
        return;
    }
    let body = &mut bodies[index].body;
    let id = unique_op_id_in_ops(&body.ops, "battery-pocket");
    body.ops.push(BodyOp::SubtractPrism {
        id,
        ring,
        z_min: ctx.datums.battery_z,
        z_max: floor_top,
        semantic: Some(FeatureSemantic::BatteryPocket),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::datums::{DatumSolveInput, EnclosureDatums};
    use crate::mechanical::keepouts::KeepoutMap;
    use crate::test_support::{
        configuration, definition, part_at, profile, rectangle, switch_document, two_piece_spec,
    };

    fn compile_context<'a>(
        document: &'a ProjectDoc,
        config: &'a MechanicalConfiguration,
        contours: &'a [Contour],
        keepouts: &'a KeepoutMap,
        datums: &'a EnclosureDatums,
    ) -> CompileContext<'a> {
        CompileContext {
            document,
            config,
            contours,
            plate_contours: &[],
            frame_contours: &[],
            plate_foam_contours: &[],
            bottom_foam_contours: &[],
            profile_openings: &[],
            auto_openings: &[],
            component_volumes: &[],
            keepouts,
            datums,
            suspension_bosses: &[],
            battery_mount: None,
            prior_blocked: false,
            underside_tilt: None,
        }
    }

    fn overlapped_config(edge_clearance_mm: f64) -> MechanicalConfiguration {
        let mut spec = two_piece_spec(4.0, None, None);
        spec.overlap = Some(ShellOverlapSpec {
            drop_mm: 6.0,
            skirt_thickness_mm: 2.0,
            radial_clearance_mm: 0.3,
            edge_clearance_mm,
            seam_gasket: None,
        });
        let mut config = configuration("board");
        config.architecture = EnclosureArchitecture::TwoPiece { spec };
        config
    }

    #[test]
    fn skirt_gate_blocks_only_pockets_inside_the_seat_web() {
        let shell = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let interior = vec![
            Vec2 { x: 10.0, y: 10.0 },
            Vec2 { x: 20.0, y: 10.0 },
            Vec2 { x: 20.0, y: 20.0 },
            Vec2 { x: 10.0, y: 20.0 },
        ];
        let near_wall = vec![
            Vec2 { x: 58.5, y: 10.0 },
            Vec2 { x: 59.5, y: 10.0 },
            Vec2 { x: 59.5, y: 20.0 },
            Vec2 { x: 58.5, y: 20.0 },
        ];
        let document = switch_document(vec![], vec![]);
        let config = overlapped_config(2.0);
        let map = KeepoutMap::from_configuration(&config);
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -config.pcb_thickness));
        let ctx = compile_context(&document, &config, &shell, &map, &datums);
        let mut diagnostics = Vec::new();
        assert!(!overlap_skirt_blocks_pocket(
            &ctx,
            "bottom",
            &interior,
            &shell,
            &mut diagnostics
        ));
        assert!(diagnostics.is_empty());
        assert!(overlap_skirt_blocks_pocket(
            &ctx,
            "bottom",
            &near_wall,
            &shell,
            &mut diagnostics
        ));
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].id,
            "mechanical:battery-pocket-skirt-clearance"
        );
        assert_eq!(diagnostics[0].severity, Severity::Error);
        // Flush seams never consult the seat web.
        let plain = configuration("board");
        let plain_map = KeepoutMap::from_configuration(&plain);
        let plain_datums =
            EnclosureDatums::solve(DatumSolveInput::new(&plain, -plain.pcb_thickness));
        let plain_ctx = compile_context(&document, &plain, &shell, &plain_map, &plain_datums);
        let mut diagnostics = Vec::new();
        assert!(!overlap_skirt_blocks_pocket(
            &plain_ctx,
            "bottom",
            &near_wall,
            &shell,
            &mut diagnostics
        ));
        assert!(diagnostics.is_empty());
    }

    fn socketed_mcu_document() -> ProjectDoc {
        let groups = ["left", "right"]
            .iter()
            .map(|id| SocketContactGroup {
                id: id.to_string(),
                pad_ids: Vec::new(),
                positions: (0..12)
                    .map(|row| Vec2 {
                        x: if *id == "left" { -7.62 } else { 7.62 },
                        y: -12.7 + f64::from(row) * 2.54,
                    })
                    .collect(),
                pitch_mm: 2.54,
                orientation_deg: 90.0,
                spacing_mm: None,
                populated_count: 12,
                construction: SocketConstruction::Strip,
                requirement: SocketRequirement::Required,
            })
            .collect();
        let mut mcu_definition = definition("mcu", "controller", None);
        let mut layout_profile = profile("mcu");
        layout_profile.socket_layout = Some(SocketLayout { groups });
        mcu_definition.mechanical_profile = Some(layout_profile);
        let mut part = part_at("mcu", "mcu", 30.0, 20.0);
        part.side = Side::Back;
        part.set_socket_kind(Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: McuPinPreset::MachinedRoundPin,
        }));
        switch_document(vec![part], vec![mcu_definition])
    }

    fn under_controller_battery() -> MechanicalBattery {
        MechanicalBattery {
            at: Vec2 { x: 30.0, y: 21.27 },
            cable_exit: Vec2 { x: 30.0, y: 31.27 },
            size: Vec3 {
                x: 8.0,
                y: 16.0,
                z: 1.0,
            },
            cable_width: Some(2.0),
            angle_deg: 0.0,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: true,
            preset: None,
            placement: BatteryPlacement::UnderController {
                part_id: "mcu".into(),
            },
        }
    }

    #[test]
    fn hardware_gate_blocks_only_shared_z_and_xy_with_socket_hardware() {
        use boardstudio_core_mechanical_base::mechanical::battery_under_controller as under;
        let document = socketed_mcu_document();
        let config = configuration("board");
        let shell = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let map = KeepoutMap::from_configuration(&config);
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -config.pcb_thickness));
        let mut ctx = compile_context(&document, &config, &shell, &map, &datums);
        let battery = under_controller_battery();
        let resolved = under::resolve_under_controller_mount(
            &document,
            "board",
            &document.parts[0],
            &document.definitions[0],
            config.pcb_thickness,
        );
        assert!(resolved.is_ready());
        let (mount, corridor) = (
            resolved.mount.as_ref().unwrap(),
            resolved.corridor.as_ref().unwrap(),
        );
        ctx.battery_mount = Some(mount);
        // A pocket ring across a housing at the corridor band blocks.
        let housing = mount.groups()[0].housing_board[0].clone();
        let mut diagnostics = Vec::new();
        assert!(under_controller_hardware_blocks_pocket(
            &ctx,
            &battery,
            &housing,
            corridor.z_range,
            "bottom",
            &mut diagnostics,
        ));
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].id,
            "mechanical:battery-under-controller-pocket"
        );
        assert_eq!(diagnostics[0].severity, Severity::Error);
        // Disjoint Z, manual placement, and legacy sockets never block.
        let mut diagnostics = Vec::new();
        assert!(!under_controller_hardware_blocks_pocket(
            &ctx,
            &battery,
            &housing,
            (-20.0, -19.0),
            "bottom",
            &mut diagnostics
        ));
        let mut manual = battery.clone();
        manual.placement = BatteryPlacement::Manual;
        assert!(!under_controller_hardware_blocks_pocket(
            &ctx,
            &manual,
            &housing,
            corridor.z_range,
            "bottom",
            &mut diagnostics
        ));
        let mut legacy = document.clone();
        legacy.parts[0].set_socket_kind(Some(SocketKind::PinHeader));
        let mut legacy_ctx = compile_context(&legacy, &config, &shell, &map, &datums);
        let legacy_mount = under::resolve_under_controller_target_mount(
            &legacy,
            "board",
            "mcu",
            config.pcb_thickness,
        )
        .unwrap();
        legacy_ctx.battery_mount = Some(legacy_mount.mount.as_ref().unwrap());
        assert!(!under_controller_hardware_blocks_pocket(
            &legacy_ctx,
            &battery,
            &housing,
            corridor.z_range,
            "bottom",
            &mut diagnostics
        ));
        assert!(diagnostics.is_empty());
    }
}
