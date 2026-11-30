//! Two-piece enclosure geometry shared by the plate mounting architectures.

use super::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, apply_opening_allowance,
    closure_joint, cnc_body_contours, enclosure_openings, mounts, push_issue, suspension_joint,
};
use crate::geometry::{BooleanOverlayRule, overlay_fixed_scale, part_to_world};
use crate::geometry2d::{
    add, centered_rect, convex_hull, distance, inside_outline, paths, points_bounds,
    regular_polygon, scale, shapes_ref_to_contours, sub,
};
use crate::mechanical::{
    clearance::overlaps_pcb, dfm, expanded_outline, is_switch_position, joints,
    keepouts::{KeepoutKind, edge_distance}, placement, plate_case_ir, ports, stack,
};
use crate::model::*;
use std::collections::BTreeMap;

pub(super) struct TwoPieceCompiler {
    pub(super) spec: TwoPieceSpec,
}

impl ArchitectureCompiler for TwoPieceCompiler {
    fn name(&self) -> &'static str {
        "two-piece"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.spec, PlateMount::Separate)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PlateMount {
    Separate,
    Top,
    Bottom,
    Integrated,
}

pub(super) fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    contours.iter().filter(|ring| !ring.hole).cloned().collect()
}

pub(super) fn inset_windows(
    outer: &[Contour],
    inset: f64,
    id: &str,
) -> Result<Vec<Contour>, String> {
    let mut windows = Vec::new();
    for ring in outer {
        windows.extend(
            crate::case::offset_polygon(&ring.points, -inset, id)?
                .into_iter()
                .map(|points| Contour {
                    points,
                    hole: false,
                }),
        );
    }
    if windows.is_empty() {
        return Err(format!("The wall inset leaves no opening in '{id}'."));
    }
    Ok(windows)
}

/// Windows are already clipped to the interior. Keep the shared exterior coordinates
/// verbatim, including when a window contains a solid blocker island.
pub(super) fn frame_profile(outer: &[Contour], windows: &[Contour]) -> Vec<Contour> {
    let mut contours = outer.to_vec();
    contours.extend(windows.iter().cloned().map(|mut ring| {
        ring.hole = !ring.hole;
        ring
    }));
    contours
}

fn profile_overlay(
    subject: &[Contour],
    clip: &[Contour],
    rule: BooleanOverlayRule,
) -> Result<Vec<Contour>, String> {
    let shapes = overlay_fixed_scale(&paths(subject), &paths(clip), rule)?;
    Ok(shapes_ref_to_contours(&shapes))
}

pub(super) fn intersection(subject: &[Contour], clip: &[Contour]) -> Result<Vec<Contour>, String> {
    profile_overlay(subject, clip, BooleanOverlayRule::Intersect)
}

pub(super) fn difference(subject: &[Contour], clip: &[Contour]) -> Result<Vec<Contour>, String> {
    profile_overlay(subject, clip, BooleanOverlayRule::Difference)
}

/// Check the whole fastener footprint against the profile without building a
/// throwaway 16-gon boolean: the disc lies inside exactly when its center is
/// inside and every ring stays at least a radius away.
fn profile_contains(contours: &[Contour], at: Vec2, radius: f64) -> bool {
    inside_outline(at, contours)
        && contours
            .iter()
            .all(|ring| edge_distance(&ring.points, at) >= radius)
}

fn cut_window(windows: &[Contour], points: Vec<Vec2>) -> Result<Vec<Contour>, String> {
    difference(
        windows,
        &[Contour {
            points,
            hole: false,
        }],
    )
}

fn blocker_windows(
    ctx: &CompileContext<'_>,
    blocker: &BlockerSpec,
    cavity: &[Contour],
) -> Result<Vec<Contour>, String> {
    let mut windows: Vec<Contour> = Vec::new();
    // Running AABB of the accumulated windows. A new keycap rectangle strictly
    // outside it unions by concatenation with no overlay call; overlapping
    // rectangles fall back to the boolean union. Touching rectangles also
    // take the overlay path so shared edges merge exactly as before.
    let mut bounds: Option<(Vec2, Vec2)> = None;
    let extend_bounds = |bounds: &mut Option<(Vec2, Vec2)>, points: &[Vec2]| {
        let (lo, hi) = points_bounds(points);
        *bounds = Some(match *bounds {
            Some((blo, bhi)) => (
                Vec2 {
                    x: blo.x.min(lo.x),
                    y: blo.y.min(lo.y),
                },
                Vec2 {
                    x: bhi.x.max(hi.x),
                    y: bhi.y.max(hi.y),
                },
            ),
            None => (lo, hi),
        });
    };
    if let Some(board) = ctx
        .document
        .boards
        .iter()
        .find(|board| board.id == ctx.config.board_id)
    {
        for part in ctx
            .document
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id))
        {
            let Some(definition) = ctx
                .document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
            else {
                continue;
            };
            if !is_switch_position(part, definition) {
                continue;
            }
            let size = part
                .keycap
                .or(definition.keycap)
                .unwrap_or(Vec2 { x: 18.0, y: 18.0 });
            let gap = 2.0 * blocker.gap_mm;
            let points = centered_rect(Vec2 {
                x: size.x + gap,
                y: size.y + gap,
            })
            .map(|point| part_to_world(point, &part.pose, part.side.clone()))
            .to_vec();
            let disjoint = match bounds {
                Some((blo, bhi)) => {
                    let (lo, hi) = points_bounds(&points);
                    hi.x < blo.x || lo.x > bhi.x || hi.y < blo.y || lo.y > bhi.y
                }
                None => true,
            };
            if disjoint {
                extend_bounds(&mut bounds, &points);
                windows.push(Contour {
                    points,
                    hole: false,
                });
            } else {
                windows = profile_overlay(
                    &windows,
                    &[Contour {
                        points: points.clone(),
                        hole: false,
                    }],
                    BooleanOverlayRule::Union,
                )?;
                extend_bounds(&mut bounds, &points);
            }
        }
    }
    if windows.is_empty() {
        windows = cavity.to_vec();
    } else {
        windows = intersection(&windows, cavity)?;
    }
    for region in &blocker.blocked_regions {
        windows = cut_window(&windows, region.clone())?;
    }
    Ok(windows)
}

/// Reserve a connected pad wherever a fastener would otherwise land in a window.
/// The pad reaches the nearest edge so a window never leaves a loose island at a bolt.
pub(super) fn reserve_fastener_material(
    windows: &mut Vec<Contour>,
    mount: &Mount,
) -> Result<(), String> {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter + 1.6) / 2.0;
    let bridge_to = if inside_outline(mount.at, windows) {
        &windows[..]
    } else {
        &[]
    };
    *windows = cut_window(windows, connected_pad(mount.at, radius, bridge_to))?;
    Ok(())
}

fn connected_pad(at: Vec2, radius: f64, bridge_to: &[Contour]) -> Vec<Vec2> {
    let circumscribed = radius / (std::f64::consts::PI / 16.0).cos();
    let pad = regular_polygon(at, circumscribed, circumscribed, 16, true);
    let nearest = bridge_to
        .iter()
        .flat_map(|ring| {
            ring.points
                .iter()
                .zip(ring.points.iter().cycle().skip(1))
                .filter_map(|(&a, &b)| {
                    let delta = sub(b, a);
                    let length_sq = delta.x * delta.x + delta.y * delta.y;
                    let offset = sub(at, a);
                    (length_sq > 0.0).then(|| {
                        add(
                            a,
                            scale(
                                delta,
                                ((offset.x * delta.x + offset.y * delta.y) / length_sq)
                                    .clamp(0.0, 1.0),
                            ),
                        )
                    })
                })
        })
        .min_by(|a, b| distance(*a, at).total_cmp(&distance(*b, at)));
    let Some(edge) = nearest else { return pad };
    convex_hull(
        pad.into_iter()
            .chain(regular_polygon(edge, radius, radius, 16, true))
            .collect(),
    )
}

fn add_blind_closure_seats(
    ctx: &CompileContext<'_>,
    top: &mut CaseIR,
    closures: &[Mount],
    seam: f64,
    seat_depth: f64,
) -> Result<(), (&'static str, String)> {
    if !closures.is_empty() && !mounts::can_receive_blind_screw(ctx.config, "top-case") {
        return Err((
            "blind-receiver",
            "Select a solid upper-shell process for the blind closure receivers.".into(),
        ));
    }
    for mount in closures {
        let (semantic, hardware) =
            mounts::receiver_hardware(ctx.config, "top-case", mount.hole_diameter, 0.0, seat_depth);
        if seat_depth < hardware.thread_diameter * 0.75 {
            return Err((
                "blind-receiver",
                "The bezel needs more stock above the seam for blind closure screws.".into(),
            ));
        }
        let id = format!("seat:{}", mount.id);
        top.body.feature_semantics.insert(id.clone(), semantic);
        top.body
            .features
            .get_or_insert_with(Vec::new)
            .push(CaseFeature::RoundSeat {
                id,
                at: mount.at,
                z: seam,
                height: seat_depth,
                diameter: hardware.pilot_diameter,
            });
    }
    Ok(())
}

fn tabbed_plate(
    core: &[Contour],
    cavity: &[Contour],
    mounts: &[Mount],
    config: &MechanicalConfiguration,
) -> Result<Vec<Contour>, String> {
    let edges = outer_rings(core);
    let mut plate = core.to_vec();
    for mount in mounts.iter().filter(|m| !inside_outline(m.at, &edges)) {
        let points = connected_pad(mount.at, mounts::boss_diameter(config, mount) / 2.0, &edges);
        plate = profile_overlay(
            &plate,
            &[Contour {
                points,
                hole: false,
            }],
            BooleanOverlayRule::Union,
        )?;
    }
    // A tab bridge can enter the plate core but must preserve its apertures.
    difference(&intersection(&plate, cavity)?, &cutout_windows(core))
}

fn cutout_windows(plate: &[Contour]) -> Vec<Contour> {
    plate
        .iter()
        .filter(|ring| ring.hole)
        .map(|ring| Contour {
            hole: false,
            points: ring.points.clone(),
        })
        .collect()
}

pub(super) fn build_two_piece(
    ctx: &CompileContext<'_>,
    spec: &TwoPieceSpec,
    mode: PlateMount,
) -> CompiledEnclosure {
    match build_shells(ctx, spec, mode) {
        Ok(out) => out,
        Err((id, message)) => {
            let mut out = CompiledEnclosure::default();
            push_issue(
                &mut out,
                id,
                Severity::Error,
                &message,
                vec!["bottom".into(), "top-case".into()],
            );
            out
        }
    }
}

fn build_shells(
    ctx: &CompileContext<'_>,
    spec: &TwoPieceSpec,
    mode: PlateMount,
) -> Result<CompiledEnclosure, (&'static str, String)> {
    spec.validate()
        .map_err(|message| ("two-piece-spec", message))?;
    let d = ctx.datums;
    let config = ctx.config;
    let integrated = mode == PlateMount::Integrated;
    let tabbed = matches!(mode, PlateMount::Top | PlateMount::Bottom);
    let precise = tabbed || integrated;
    let default_seam = if integrated {
        d.plate_bottom - 0.5
    } else {
        d.parting_seam_z
    };
    let seam = spec.parting_seam_z.unwrap_or(default_seam);
    let top_z = d.plate_top.max(spec.bezel_top_height);
    let closure_depth = mounts::INSERT_SEAT_DEPTH.min(top_z - seam - joints::MIN_BLIND_ROOF_MM);
    if !(seam > d.floor_z && seam < top_z) {
        return Err((
            "parting-seam",
            "The parting seam must be above the case floor and below the top of the bezel.".into(),
        ));
    }
    if integrated && seam > d.plate_bottom {
        return Err((
            "parting-seam",
            format!(
                "The integrated plate seam (+{seam:.2} mm) must stay at or below the plate \
                 underside (+{:.2} mm) so the 1.50 mm switch web is never truncated. Lower \
                 parting_seam_z to +{:.2} mm or below.",
                d.plate_bottom, d.plate_bottom
            ),
        ));
    }
    if mode == PlateMount::Top && top_z <= d.plate_top {
        return Err((
            "plate-mount-receiver",
            "Top Mount has a zero-depth receiver. Raise bezel_top_height above the plate top."
                .into(),
        ));
    }
    if mode == PlateMount::Top && seam > d.plate_top {
        return Err((
            "parting-seam",
            "The Top Mount parting seam must stay at or below the upper bearing pads.".into(),
        ));
    }
    if mode == PlateMount::Bottom && top_z <= mounts::head_pocket_ceiling(d.plate_top) {
        return Err((
            "plate-mount-head-clearance",
            "Raise bezel_top_height to enclose the plate screw heads and their 0.40 mm clearance."
                .into(),
        ));
    }
    let geometry_error = |message| ("two-piece-profile", message);
    let revision = ctx.document.revision;
    let wall = config.wall_thickness.max(spec.bezel_margin);
    let wall_height = (seam - d.floor_z).max(0.0);
    let mut out = CompiledEnclosure::default();
    let frame = outer_rings(ctx.frame_contours);
    let bezel_offset = wall - config.wall_thickness;
    let rim = if precise {
        // Earlier generic closure proposals may have enlarged the frame. Size
        // the precision rim once from the PCB, then reserve separate fastener lands.
        expanded_outline(
            &outer_rings(ctx.contours),
            wall + config.clearance,
            revision,
        )
        .map_err(geometry_error)?
    } else if bezel_offset > 0.0 {
        expanded_outline(&frame, bezel_offset, revision).map_err(geometry_error)?
    } else {
        frame
    };
    let radius = dfm::cavity_corner_radius(config, "bottom", wall_height);
    let rim = cnc_body_contours(config, revision, rim, radius, &mut out);
    let core = inset_windows(&rim, wall, "top-case").map_err(geometry_error)?;
    // Leave enough radial room for an entire receiver and its edge clearance
    // beyond the switch plate, without reusing the exterior as the plate outline.
    let fastener_band =
        mounts::M2_CLEARANCE + 2.0 * (placement::radial_wall(config) + config.clearance.max(0.4));
    let extra_rim = if tabbed {
        fastener_band + config.clearance.max(0.4)
    } else if integrated {
        (fastener_band + config.clearance.max(0.4) - wall).max(0.0)
    } else {
        0.0
    };
    let outer = if extra_rim > 0.0 {
        expanded_outline(&rim, extra_rim, revision).map_err(geometry_error)?
    } else {
        rim
    };
    let mut cavity = if tabbed {
        inset_windows(&outer, wall, "top-case").map_err(geometry_error)?
    } else {
        core.clone()
    };

    // The lower skirt and every bezel boolean start on the same grid, even
    // when no closure pad was cut into the cavity.
    cavity = difference(&cavity, &[]).map_err(geometry_error)?;

    // The resolver may have filled the effective configuration with generic
    // proposals before the precision rim was built. Use only saved anchors.
    let authored = ctx.document.mechanical.as_ref().unwrap_or(config);
    let closure_anchors = if precise {
        &authored.closure_mounts
    } else {
        &config.closure_mounts
    };
    let protected = if precise {
        profile_overlay(&core, &outer_rings(ctx.contours), BooleanOverlayRule::Union)
            .map_err(geometry_error)?
    } else {
        Vec::new()
    };
    let mut closures = match closure_anchors {
        Some(anchors) => anchors.clone(),
        None if precise => mounts::outboard_mounts(
            ctx,
            &outer,
            &protected,
            placement::MOUNT_PROPOSAL_PREFIX,
            (d.bottom_z, top_z),
        )
        .map_err(geometry_error)?,
        None => placement::closures(config, ctx.contours, &outer, ctx.keepouts, wall_height),
    };
    if precise && closure_anchors.is_none() && closures.is_empty() {
        return Err((
            "closure-land",
            "No outboard shell closure sites fit around the plate and PCB.".into(),
        ));
    }
    for mount in &mut closures {
        if precise {
            let diameter = mounts::boss_diameter(config, mount);
            let envelope = diameter + 2.0 * config.clearance;
            let radius = envelope / 2.0;
            if overlaps_pcb(mount.at, envelope, &protected)
                || !profile_contains(&outer, mount.at, radius)
            {
                return Err((
                    "closure-land",
                    format!(
                        "Shell closure '{}' requires an outboard land clear of the plate and PCB.",
                        mount.id
                    ),
                ));
            }
            mount.boss_diameter = Some(diameter);
            // The closure column runs from the exterior bottom up to the blind upper receiver.
            reserve_fastener_material(&mut cavity, mount).map_err(geometry_error)?;
        }
        let mut joint = closure_joint(
            mount,
            d,
            config.clearance,
            "top-case",
            vec!["bottom".into()],
            false,
        );
        joint.z_from = d.bottom_z;
        joint.z_to = if precise { seam + closure_depth } else { top_z };
        joint.boss_diameter = None;
        out.joints.push(joint);
    }
    if precise {
        out.suggested_mounts = Some(closures.clone());
    }
    let mut window = match &spec.blocker {
        Some(blocker) => blocker_windows(ctx, blocker, &cavity).map_err(geometry_error)?,
        None => cavity.clone(),
    };
    if !precise {
        for mount in &closures {
            reserve_fastener_material(&mut window, mount).map_err(geometry_error)?;
        }
    }

    apply_opening_allowance(ctx, &mut out);

    let mut bottom = plate_case_ir(
        revision,
        "bottom",
        "Bottom case",
        &config.board_id,
        Some(d.bottom_z),
        d.bottom_thickness,
        outer.clone(),
    );
    bottom.body.kind = CaseKind::Tray;
    bottom.body.role = Some(BodyRole::BottomCase);
    bottom.body.wall_height = Some(wall_height);
    bottom.body.wall_thickness = Some(wall);
    bottom.body.cavity_corner_radius = radius;

    let mut plate_mounts = Vec::new();
    if tabbed {
        let receiver = if mode == PlateMount::Top {
            "top-case"
        } else {
            "bottom"
        };
        if !mounts::can_receive_blind_screw(config, receiver)
            || (mode == PlateMount::Bottom && super::super::rules::uses_sheet_bottom(config))
        {
            return Err((
                "blind-receiver",
                format!(
                    "Select a solid process for '{receiver}' to receive blind suspension screws."
                ),
            ));
        }
        plate_mounts = if authored.mounts.is_empty() {
            mounts::outboard_mounts(ctx, &cavity, &protected, "plate-mount-", (d.floor_z, top_z))
                .map_err(geometry_error)?
        } else {
            authored.mounts.clone()
        };
        if plate_mounts.is_empty() {
            return Err((
                "plate-mount-land",
                "No outboard suspension sites fit next to the plate.".into(),
            ));
        }
        for mount in &mut plate_mounts {
            let diameter = mounts::boss_diameter(config, mount);
            let radius = diameter / 2.0;
            if !profile_contains(&cavity, mount.at, radius) {
                return Err((
                    "plate-mount-land",
                    format!(
                        "Suspension mount '{}' needs clearance from the walls and shell closures.",
                        mount.id
                    ),
                ));
            }
            mount.boss_diameter = Some(diameter);
            let mut pad = mount.clone();
            if mode == PlateMount::Bottom {
                // Preserve solid bezel stock around the head pocket even when an
                // authored lower receiver is narrower than the screw head.
                let cover = mounts::head_pocket_diameter(mount.hole_diameter) + 2.0;
                pad.boss_diameter = Some(diameter.max(cover));
            }
            reserve_fastener_material(&mut window, &pad).map_err(geometry_error)?;
        }
    }

    let receiver_top = if mode == PlateMount::Top {
        top_z.max(d.plate_top + mounts::INSERT_SEAT_DEPTH + joints::MIN_BLIND_ROOF_MM)
    } else {
        top_z
    };
    let plate_contours = out.plate_contours.as_deref().unwrap_or(ctx.plate_contours);
    let cutouts = cutout_windows(plate_contours);
    // On a raised bezel, the upper rim and fastening pads sit on top of the plate.
    // The lower skirt opens to the full plate cavity.
    let lower_skirt = !integrated && seam < d.plate_top && d.plate_top < top_z;
    if !integrated {
        let plate_window = if seam < d.plate_top && !lower_skirt {
            &window
        } else {
            &cavity
        };
        let plate_profile = if tabbed {
            let stock = intersection(plate_contours, &core).map_err(geometry_error)?;
            let safe_cavity =
                inset_windows(&outer, wall + config.clearance.max(0.4), "plate clearance")
                    .map_err(geometry_error)?;
            tabbed_plate(
                &stock,
                &intersection(&safe_cavity, &cavity).map_err(geometry_error)?,
                &plate_mounts,
                config,
            )
        } else {
            intersection(plate_contours, plate_window)
        }
        .map_err(geometry_error)?;
        for mount in &plate_mounts {
            let radius = mount.hole_diameter / 2.0 + config.clearance;
            if !profile_contains(&plate_profile, mount.at, radius)
                || overlaps_pcb(mount.at, 1.8 * mount.hole_diameter, &cutouts)
            {
                return Err((
                    "plate-mount-land",
                    format!(
                        "Suspension mount '{}' requires plate material clear of switch and stabilizer openings.",
                        mount.id,
                    ),
                ));
            }
        }
        let mut plate = plate_case_ir(
            revision,
            "plate",
            "Switch plate",
            &config.board_id,
            Some(d.plate_bottom),
            config.plate_thickness,
            plate_profile,
        );
        plate.body.role = Some(BodyRole::Plate);
        out.bodies.push(plate);
    }
    let top_profile = frame_profile(&outer, &window);
    let mut top = plate_case_ir(
        revision,
        "top-case",
        "Top case",
        &config.board_id,
        Some(seam),
        receiver_top - if lower_skirt { d.plate_top } else { seam },
        top_profile,
    );
    if lower_skirt {
        top.body.kind = CaseKind::Lid;
        top.body.wall_height = Some(d.plate_top - seam);
    }
    top.body.role = Some(BodyRole::TopCase);
    top.body.wall_thickness = Some(wall);
    if precise {
        add_blind_closure_seats(ctx, &mut top, &closures, seam, closure_depth)?;
    }
    let (manual, _) = enclosure_openings(ctx, false);
    add_openings(
        ctx,
        &mut bottom,
        &mut top,
        seam,
        top_z,
        manual,
        &mut out.diagnostics,
    );

    if mode == PlateMount::Separate {
        for mount in ctx.suspension_bosses {
            out.joints.push(suspension_joint(
                mount,
                joints::JointKind::RigidSupport,
                d,
                config,
            ));
        }
    }

    out.stack = stack::build_stack(
        config,
        d.pcb_bottom,
        d.bottom_foam_z,
        d.battery_z,
        d.battery_height,
        d.bottom_z,
    );
    if integrated {
        out.stack.retain(|layer| layer.id != "plate");
    }
    out.stack.push(MechanicalStackLayer {
        id: "top-case".into(),
        z: seam,
        thickness: receiver_top - seam,
    });
    for (id, z, thickness, contours) in [
        (
            "plate-foam",
            d.plate_foam_z,
            d.plate_foam_thickness,
            ctx.plate_foam_contours,
        ),
        (
            "bottom-foam",
            d.bottom_foam_z,
            d.bottom_foam_thickness,
            ctx.bottom_foam_contours,
        ),
    ] {
        if thickness > 0.0 {
            let mut foam = plate_case_ir(
                revision,
                id,
                id,
                &config.board_id,
                Some(z),
                thickness,
                contours.to_vec(),
            );
            foam.body.role = Some(BodyRole::Foam);
            out.bodies.push(foam);
        }
    }
    let shells = out.bodies.len();
    out.bodies.extend([bottom, top]);
    if precise || spec.lip.is_some() {
        let (mut bottom_ops, mut top_ops) = shell_ops(
            ctx,
            &out.bodies[shells..],
            &outer,
            &cavity,
            &cutouts,
            spec.lip.as_ref(),
            (mode, top_z),
        )
        .map_err(geometry_error)?;
        for mount in &plate_mounts {
            let relief = mounts::pcb_relief(ctx, mode, mount, !authored.mounts.is_empty());
            mounts::emit_plate_mount(
                ctx,
                mode,
                mount,
                receiver_top,
                relief,
                (&mut top_ops, &mut out),
            );
            let radius = mounts::boss_diameter(config, mount) / 2.0;
            if mode == PlateMount::Top && receiver_top > top_z {
                top_ops.push(BodyOp::UnionCylinder {
                    id: format!("blind-boss:{}", mount.id),
                    at: mount.at,
                    radius: radius * 0.95,
                    z_min: d.plate_top,
                    z_max: receiver_top,
                    semantic: None,
                });
            }
            if mode == PlateMount::Bottom && relief.is_none() {
                let land = Contour {
                    points: connected_pad(mount.at, radius, &cavity),
                    hole: false,
                };
                let land = intersection(&[land], &outer)
                    .and_then(|land| difference(&land, ctx.contours))
                    .map_err(geometry_error)?;
                bottom_ops.extend(
                    profile_extrusions(
                        &out.bodies[shells],
                        land,
                        &format!("perimeter-land:{}", mount.id),
                        d.floor_z,
                        d.plate_bottom,
                    )
                    .map_err(geometry_error)?,
                );
            }
        }
        out.pending_exact_shells.push(("bottom".into(), bottom_ops));
        out.pending_exact_shells.push(("top-case".into(), top_ops));
    }
    if precise {
        // Stage 4 checks authored hardware against the full stock. Stage 5
        // publishes the separate, clipped tabbed plate for fabrication.
        out.plate_contours = Some(frame_profile(&outer, &cutouts));
    }
    Ok(out)
}

fn add_openings(
    ctx: &CompileContext<'_>,
    bottom: &mut CaseIR,
    top: &mut CaseIR,
    seam: f64,
    top_z: f64,
    manual: Vec<CaseOpening>,
    diagnostics: &mut Vec<Finding>,
) {
    for opening in manual {
        for (body, low, high) in [
            (&mut *bottom, ctx.datums.bottom_z, seam),
            (&mut *top, seam, top_z),
        ] {
            let z = opening.z.max(low);
            let end = (opening.z + opening.height).min(high);
            if end > z {
                body.body
                    .openings
                    .get_or_insert_with(Vec::new)
                    .push(CaseOpening {
                        points: opening.points.clone(),
                        z,
                        height: end - z,
                    });
            }
        }
    }
    for port in ctx.auto_openings {
        let opening = &port.opening;
        let crosses_seam = opening.z < seam && opening.z + opening.height > seam;
        let body = if opening.z < seam {
            &mut *bottom
        } else {
            &mut *top
        };
        let openings = body.body.openings.get_or_insert_with(Vec::new);
        let index = openings.len();
        openings.push(opening.clone());
        body.body
            .feature_semantics
            .insert(format!("opening:{index}"), FeatureSemantic::PortCutout);
        if !crosses_seam {
            // Refit single-body ports to the actual bezel. Stage 3 owns multi-body clipping.
            ports::fit_openings(
                std::slice::from_mut(body),
                std::slice::from_ref(port),
                &[],
                true,
                diagnostics,
            );
        }
    }
}

fn profile_extrusions(
    template: &CaseIR,
    contours: Vec<Contour>,
    id: &str,
    z_min: f64,
    z_max: f64,
) -> Result<Vec<BodyOp>, String> {
    if z_max <= z_min {
        return Ok(Vec::new());
    }
    let body = plate_case_ir(
        template.revision,
        id,
        id,
        &template.body.board_id,
        Some(z_min),
        z_max - z_min,
        contours,
    );
    let prepared = crate::case::prepare(&CaseAssemblyIR {
        revision: template.revision,
        bodies: vec![body],
    })?;
    Ok(prepared
        .bodies
        .into_iter()
        .flat_map(|body| body.regions)
        .enumerate()
        .map(|(i, region)| BodyOp::Extrude {
            id: format!("{id}:{i}"),
            outer: ExactRing::from_polygon(&region.outer),
            holes: region
                .holes
                .iter()
                .map(|hole| ExactRing::from_polygon(hole))
                .collect(),
            z_min,
            z_max,
            semantic: None,
        })
        .collect())
}

fn shell_ops(
    ctx: &CompileContext<'_>,
    shells: &[CaseIR],
    outer: &[Contour],
    cavity: &[Contour],
    cutouts: &[Contour],
    lip: Option<&AlignmentLipSpec>,
    (mode, top_z): (PlateMount, f64),
) -> Result<(Vec<BodyOp>, Vec<BodyOp>), String> {
    let [bottom, top] = shells else {
        return Err("The enclosure requires a bottom and a top shell.".into());
    };
    let d = ctx.datums;
    let seam = top.body.z.unwrap_or(d.parting_seam_z);
    let lip_height = lip.map_or(0.0, |lip| lip.height);
    let mut bottom_ops = profile_extrusions(
        bottom,
        outer.to_vec(),
        "bottom-stock",
        d.bottom_z,
        seam + lip_height,
    )?;
    let cavity = if let Some(radius) = bottom.body.cavity_corner_radius {
        outer
            .iter()
            .flat_map(|ring| {
                let owned: Vec<_> = cavity
                    .iter()
                    .filter(|hole| {
                        boardstudio_contracts::polygon_contains(&ring.points, hole.points[0])
                    })
                    .map(|hole| hole.points.clone())
                    .collect();
                crate::case::fillet_profile(&ring.points, &owned, &ring.points, radius, false)
                    .map_or(owned, |(_, rounded)| rounded)
                    .into_iter()
                    .map(|points| Contour {
                        points,
                        hole: false,
                    })
            })
            .collect()
    } else {
        cavity.to_vec()
    };
    bottom_ops.extend(
        cavity
            .iter()
            .enumerate()
            .map(|(i, window)| BodyOp::SubtractPrism {
                id: format!("cavity:{i}"),
                ring: ExactRing::from_polygon(&window.points),
                z_min: d.floor_z,
                z_max: seam + lip_height,
                semantic: None,
            }),
    );

    let mut top_ops = if mode == PlateMount::Integrated {
        let mut ops = profile_extrusions(
            top,
            difference(outer, &cavity)?,
            "lower-bezel",
            seam,
            d.plate_bottom,
        )?;
        ops.extend(profile_extrusions(
            top,
            difference(outer, cutouts)?,
            "integrated-plate",
            d.plate_bottom,
            d.plate_top,
        )?);
        ops.extend(profile_extrusions(
            top,
            top.contours.clone(),
            "upper-bezel",
            d.plate_top,
            top_z,
        )?);
        ops
    } else {
        let ledge_z = seam + top.body.wall_height.unwrap_or(0.0);
        let mut ops = profile_extrusions(
            top,
            frame_profile(outer, &cavity),
            "lower-skirt",
            seam,
            ledge_z,
        )?;
        ops.extend(profile_extrusions(
            top,
            top.contours.clone(),
            "top-bezel",
            ledge_z,
            top_z,
        )?);
        ops
    };

    if let Some(lip) = lip {
        let inset = lip.width + lip.radial_clearance;
        let depth = lip.height + lip.vertical_clearance;
        if lip.width >= bottom.body.wall_thickness.unwrap_or(0.0)
            || lip.radial_clearance >= lip.width
            || seam + depth >= top_z
        {
            return Err("The alignment lip and its clearance must fit within the mating wall and bezel height.".into());
        }
        let rabbet_rings = if lip.radial_clearance == 0.0 {
            outer.to_vec()
        } else {
            expanded_outline(outer, 2.0 * lip.radial_clearance, ctx.document.revision)?
        };
        for (i, ring) in outer.iter().enumerate() {
            bottom_ops.push(BodyOp::StepRabbet {
                id: format!("alignment-lip:{i}"),
                ring: ExactRing::from_polygon(&ring.points),
                z_min: seam,
                z_max: seam + lip.height,
                inset: lip.width,
                semantic: Some(FeatureSemantic::AlignmentLip),
            });
        }
        for (i, ring) in rabbet_rings.iter().enumerate() {
            top_ops.push(BodyOp::StepRabbet {
                id: format!("alignment-rabbet:{i}"),
                ring: ExactRing::from_polygon(&ring.points),
                z_min: seam,
                z_max: seam + depth,
                inset: -inset,
                semantic: Some(FeatureSemantic::AlignmentLip),
            });
        }
    }
    if mode == PlateMount::Integrated && seam < d.plate_bottom {
        for (index, keepout) in ctx.keepouts.entries().iter().enumerate() {
            let z_min = seam.max(keepout.z_range.0);
            let z_max = d.plate_bottom.min(keepout.z_range.1);
            let (rings, z_min, z_max) = match keepout.kind {
                KeepoutKind::SwitchCutout => (
                    crate::case::offset_polygon(
                        &keepout.points,
                        ctx.config.clearance.max(0.4),
                        "switch clip relief",
                    )?,
                    seam,
                    d.plate_bottom,
                ),
                KeepoutKind::Stabilizer | KeepoutKind::ComponentBody if z_max > z_min => {
                    (vec![keepout.points.clone()], z_min, z_max)
                }
                _ => continue,
            };
            for (ring_index, points) in rings.iter().enumerate() {
                top_ops.push(BodyOp::SubtractPrism {
                    id: format!("underside-relief:{index}:{ring_index}"),
                    ring: ExactRing::from_polygon(points),
                    z_min,
                    z_max,
                    semantic: Some(FeatureSemantic::ReliefSlot),
                });
            }
        }
    }
    Ok((bottom_ops, top_ops))
}

/// Lower legacy [`CaseFeature`]s to exact-shell [`BodyOp`]s.
///
/// Shared by [`lower_pending_exact_shells`] and `sculpting::ensure_ops_shell` so
/// `SupportPrism`, `RoundSeat`, and `ConicalSeat` lower identically everywhere.
/// Returns an explicit error naming the first feature that cannot lower instead
/// of silently dropping it. Equal-diameter conical seats lower to cylinders.
pub(super) fn lower_legacy_features_to_ops(
    features: &[CaseFeature],
    semantics: &mut BTreeMap<String, FeatureSemantic>,
    ops: &mut Vec<BodyOp>,
) -> Result<(), String> {
    for feature in features {
        match feature {
            CaseFeature::RoundSeat {
                id,
                at,
                z,
                height,
                diameter,
            } => {
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (round-seat) has an invalid Z span ({z} + {height})."
                    ));
                }
                if !diameter.is_finite() || *diameter <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (round-seat) has an invalid diameter ({diameter})."
                    ));
                }
                ops.push(BodyOp::SubtractCylinder {
                    semantic: semantics.remove(id),
                    id: format!("{id}:{}", ops.len()),
                    at: *at,
                    radius: diameter / 2.0,
                    z_min: *z,
                    z_max: z + height,
                });
            }
            CaseFeature::ConicalSeat {
                id,
                at,
                z,
                height,
                diameter,
                end_diameter,
            } => {
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (conical-seat) has an invalid Z span ({z} + {height})."
                    ));
                }
                if !diameter.is_finite()
                    || !end_diameter.is_finite()
                    || *diameter <= 0.0
                    || *end_diameter <= 0.0
                {
                    return Err(format!(
                        "Feature '{id}' (conical-seat) has invalid diameters \
                         ({diameter} -> {end_diameter})."
                    ));
                }
                // `diameter` is the bore at `z`, `end_diameter` at `z + height`.
                let semantic = semantics.remove(id);
                let op_id = format!("{id}:{}", ops.len());
                if diameter == end_diameter {
                    ops.push(BodyOp::SubtractCylinder {
                        id: op_id,
                        at: *at,
                        radius: diameter / 2.0,
                        z_min: *z,
                        z_max: z + height,
                        semantic,
                    });
                } else {
                    ops.push(BodyOp::SubtractCone {
                        id: op_id,
                        at: *at,
                        r_bottom: diameter / 2.0,
                        r_top: end_diameter / 2.0,
                        z_min: *z,
                        z_max: z + height,
                        semantic,
                    });
                }
            }
            CaseFeature::SupportPrism {
                id,
                points,
                z,
                height,
            } => {
                if points.len() < 3 {
                    return Err(format!(
                        "Feature '{id}' (support-prism) needs at least 3 ring points."
                    ));
                }
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (support-prism) has an invalid Z span ({z} + {height})."
                    ));
                }
                ops.push(BodyOp::UnionPrism {
                    semantic: semantics.remove(id),
                    id: format!("{id}:{}", ops.len()),
                    ring: ExactRing::from_polygon(points),
                    z_min: *z,
                    z_max: z + height,
                    allow_exterior: false,
                });
            }
        }
    }
    Ok(())
}

/// Lower deferred exact `BodyOp` shells at the end of Stage 3, after attachments,
/// compiled joints, seam-split ports/inserts, and module openings have all settled
/// against the shells' real footprint contours. Preserves `shell.contours` so kernel
/// preparation still populates `PreparedCaseIR.regions` for DFM and module occupancy.
///
/// Returns one error [`Finding`] per shell whose legacy features cannot lower.
/// Callers must merge these into the assembly diagnostics and block generation.
pub(in crate::mechanical) fn lower_pending_exact_shells(
    bodies: &mut [CaseIR],
    mut pending: Vec<(String, Vec<BodyOp>)>,
) -> Vec<Finding> {
    if pending.is_empty() {
        return Vec::new();
    }
    // If bottom carries an upward alignment lip, relieve it wherever top-case openings
    // dip below `lip_top` (including seam-split ports and daughterboard corridors).
    let lip_top = pending
        .iter()
        .find(|(id, _)| id == "bottom")
        .and_then(|(_, ops)| {
            ops.iter().find_map(|op| match op {
                BodyOp::StepRabbet { z_max, .. } => Some(*z_max),
                _ => None,
            })
        });
    if let Some(lip_top) = lip_top
        && let Some(top_openings) = bodies
            .iter()
            .find(|b| b.body.id == "top-case")
            .and_then(|b| b.body.openings.as_ref())
            .cloned()
        && let Some((_, bottom_ops)) = pending.iter_mut().find(|(id, _)| id == "bottom")
    {
        for (index, opening) in top_openings.iter().enumerate() {
            let z_max = (opening.z + opening.height).min(lip_top);
            if z_max > opening.z {
                bottom_ops.push(BodyOp::SubtractPrism {
                    id: format!("lip-clearance:{index}"),
                    ring: ExactRing::from_polygon(&opening.points),
                    z_min: opening.z,
                    z_max,
                    semantic: None,
                });
            }
        }
    }
    let mut diagnostics = Vec::new();
    for (body_id, mut ops) in pending {
        let Some(shell) = bodies.iter_mut().find(|b| b.body.id == body_id) else {
            continue;
        };
        let body = &mut shell.body;
        let base = body.z.unwrap_or(0.0);
        let top = base + body.thickness + body.wall_height.unwrap_or(0.0);
        // Blind receivers terminate in bounded seat bores; skip their mount drills
        // so bores never punch through the far exterior face. Boss unions stay.
        let blind_seats = joints::blind_seat_points(
            body.features.as_deref().unwrap_or(&[]),
            &body.feature_semantics,
        );
        for mount in body.mounts.take().into_iter().flatten() {
            let mut drill_top = top;
            if let (Some(diameter), Some(height)) = (mount.boss_diameter, mount.height) {
                // Lid bosses hang from the roof slab (`wall_z_max - height`, matching
                // `sculpting::ensure_ops_shell`); tray bosses rise from the floor slab.
                let is_lid = body.kind == CaseKind::Lid;
                let boss_base = if is_lid {
                    base + body.wall_height.unwrap_or(0.0) - height
                } else {
                    base + body.thickness
                };
                drill_top = drill_top.max(boss_base + height);
                ops.push(BodyOp::UnionCylinder {
                    id: format!("boss:{}", mount.id),
                    at: mount.at,
                    radius: diameter / 2.0,
                    z_min: boss_base,
                    z_max: boss_base + height,
                    semantic: None,
                });
            }
            if joints::near_blind_seat(mount.at, &blind_seats) {
                continue;
            }
            ops.push(BodyOp::SubtractCylinder {
                id: format!("hole:{}", mount.id),
                at: mount.at,
                radius: mount.hole_diameter / 2.0,
                z_min: base,
                z_max: drill_top,
                semantic: None,
            });
        }
        let features = body
            .features
            .take()
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        if let Err(message) =
            lower_legacy_features_to_ops(&features, &mut body.feature_semantics, &mut ops)
        {
            diagnostics.push(Finding {
                id: "mechanical:exact-shell-lowering".into(),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec![body_id.clone()],
            });
        }
        for (index, opening) in body.openings.take().into_iter().flatten().enumerate() {
            let key = format!("opening:{index}");
            ops.push(BodyOp::SubtractPrism {
                semantic: body.feature_semantics.remove(&key),
                id: format!("{key}:{}", ops.len()),
                ring: ExactRing::from_polygon(&opening.points),
                z_min: opening.z,
                z_max: opening.z + opening.height,
            });
        }
        body.allow_multi_shell = shell
            .contours
            .iter()
            .filter(|ring| !ring.hole)
            .nth(1)
            .is_some();
        body.cavity_corner_radius = None;
        body.ops = ops;
    }
    diagnostics
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::mechanical::{datums::EnclosureDatums, keepouts::KeepoutMap, resolve};
    use crate::test_support::{configuration, definition, part_at, rectangle, switch_document};

    pub(in crate::mechanical::compilers) fn spec() -> TwoPieceSpec {
        TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 4.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
        }
    }

    pub(in crate::mechanical::compilers) fn document(
        architecture: EnclosureArchitecture,
    ) -> ProjectDoc {
        let mut doc = switch_document(vec![], vec![]);
        let mut config = configuration("board");
        config.architecture = Some(architecture);
        config.closure_mounts = Some(vec![fastener("case-screw", 2.0, 8.0)]);
        doc.mechanical = Some(config);
        doc
    }

    pub(in crate::mechanical::compilers) fn fastener(id: &str, x: f64, y: f64) -> Mount {
        Mount {
            id: id.into(),
            at: Vec2 { x, y },
            kind: MountKind::Hole,
            hole_diameter: 2.0,
            boss_diameter: Some(5.0),
            height: None,
        }
    }

    pub(in crate::mechanical::compilers) fn compile(
        doc: &ProjectDoc,
        pcb: &[Contour],
        compiler: impl ArchitectureCompiler,
    ) -> CompiledEnclosure {
        let config = doc.mechanical.as_ref().unwrap();
        let frame =
            expanded_outline(pcb, config.wall_thickness + config.clearance, doc.revision).unwrap();
        let d = EnclosureDatums::solve(config, -config.pcb_thickness, config.battery_height);
        compiler.compile(&CompileContext {
            document: doc,
            config,
            contours: pcb,
            plate_contours: &frame,
            frame_contours: &frame,
            plate_foam_contours: pcb,
            bottom_foam_contours: pcb,
            profile_openings: &[],
            auto_openings: &[],
            component_volumes: &[],
            keepouts: &KeepoutMap::from_configuration(config),
            datums: &d,
            suspension_bosses: &[],
            prior_blocked: false,
        })
    }

    pub(in crate::mechanical::compilers) fn body(
        assembly: &MechanicalAssembly,
        id: &str,
    ) -> CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == id)
            .unwrap()
            .clone()
    }

    #[test]
    fn choc_top_mount_keeps_untouched_cavity_walls_exact_across_the_ledge() {
        let choc = crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|def| def.id == "generator:ceoloide/switch_choc_v1_v2")
            .unwrap();
        let parts = [0.0, 17.0]
            .into_iter()
            .flat_map(|y| {
                let id = &choc.id;
                [0.0, 18.0]
                    .into_iter()
                    .map(move |x| part_at(&format!("sw-{x}-{y}"), id, x, y))
            })
            .collect();
        let mut doc = switch_document(parts, vec![choc]);
        let mut config = configuration("board");
        config.mount = MechanicalMount::Rigid;
        config.plate_thickness = 1.3;
        config.plate_to_pcb = 2.2;
        config.architecture = Some(EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                bezel_margin: 2.0,
                parting_seam_z: Some(3.0),
                ..spec()
            },
        });
        doc.mechanical = Some(config);
        let pcb = [rectangle(-9.123, -8.456, 27.123, 25.456)];
        doc.boards[0].outline_ids.push("choc-outline".into());
        doc.outline.push(OutlineFeature::Polygon {
            anchor_part_id: None,
            id: "choc-outline".into(),
            points: pcb[0].points.clone(),
            operation: Operation::Add,
        });
        let assembly = resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let top = body(&assembly, "top-case");
        let profile = |prefix: &str, expected| {
            top.body
                .ops
                .iter()
                .find_map(|op| match op {
                    BodyOp::Extrude {
                        id,
                        holes,
                        z_min,
                        z_max,
                        ..
                    } if id.starts_with(prefix) => {
                        assert_eq!((*z_min, *z_max), expected);
                        Some(&holes[0])
                    }
                    _ => None,
                })
                .unwrap()
        };
        let lower = profile("lower-skirt", (3.0, 3.5));
        let upper = profile("top-bezel", (3.5, 8.0));
        let vertices = |ring: &ExactRing| {
            std::iter::once(ring.start)
                .chain(ring.segments.iter().map(|edge| match edge {
                    RingSegment::Line { end } | RingSegment::Arc { end, .. } => *end,
                }))
                .map(|p| (p.x.to_bits(), p.y.to_bits()))
                .collect::<std::collections::BTreeSet<_>>()
        };
        let lower = vertices(lower);
        let upper = vertices(upper);
        assert!(
            upper.len() > lower.len(),
            "bearing pads should modify the bezel window"
        );
        assert!(
            lower.is_subset(&upper),
            "untouched cavity corners drifted: {:?}",
            lower.difference(&upper).collect::<Vec<_>>()
        );
        let prepared = crate::case::prepare(&assembly.case).unwrap();
        assert!(
            prepared
                .bodies
                .iter()
                .any(|entry| entry.body.id == "top-case")
        );
    }

    #[test]
    fn two_piece_bezel_and_blocker_windows_keep_unoccupied_slots_solid() {
        let mut two_piece = spec();
        two_piece.blocker = Some(BlockerSpec {
            gap_mm: 1.0,
            blocked_regions: vec![rectangle(12.0, 8.0, 16.0, 25.0).points],
        });
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = switch_document(
            vec![
                part_at("a", "switch", 20.0, 20.0),
                part_at("b", "switch", 39.05, 20.0),
                part_at("c", "switch", 77.15, 20.0),
            ],
            vec![switch],
        );
        doc.parts.push(part_at("off-board", "switch", 58.1, 20.0));
        doc.mechanical = document(EnclosureArchitecture::TwoPiece { spec: two_piece }).mechanical;
        let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 96.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        let top = body(&assembly, "top-case");
        assert_eq!(top.body.kind, CaseKind::Lid);
        assert_eq!(top.body.wall_height, Some(1.5));
        assert_eq!(bottom.body.wall_thickness, Some(4.0));
        assert_eq!(
            bottom.body.z.unwrap() + bottom.body.thickness + bottom.body.wall_height.unwrap(),
            top.body.z.unwrap()
        );
        assert_eq!(
            top.body.z.unwrap() + top.body.thickness + top.body.wall_height.unwrap_or(0.0),
            8.0
        );
        assert_eq!(
            crate::geometry2d::contour_bounds(&bottom.contours),
            crate::geometry2d::contour_bounds(&top.contours)
        );
        for x in [20.0, 29.525, 39.05, 77.15] {
            assert!(
                !inside_outline(Vec2 { x, y: 20.0 }, &top.contours),
                "window at x={x}"
            );
        }
        for x in [14.0, 58.1] {
            assert!(
                inside_outline(Vec2 { x, y: 20.0 }, &top.contours),
                "blocker at x={x}"
            );
        }
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn usb_cutout_follows_the_parting_seam_with_and_without_an_alignment_lip() {
        let mut usb = definition("usb", "connector", None);
        usb.port_interfaces.push(PortInterface {
            id: "usb".into(),
            label: "USB-C".into(),
            at: Vec2 { x: 0.0, y: 0.0 },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 9.0,
            z_bottom: 1.5,
            height: 4.5,
            corner_radius: 0.0,
            max_reach: None,
        });
        let mut doc = switch_document(vec![part_at("jack", "usb", 30.0, 35.0)], vec![usb]);
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let lip = AlignmentLipSpec {
            width: 1.0,
            height: 0.8,
            radial_clearance: 0.2,
            vertical_clearance: 0.15,
        };
        for alignment in [None, Some(lip.clone())] {
            let mut spec = spec();
            spec.parting_seam_z = Some(3.0);
            spec.lip = alignment.clone();
            doc.mechanical = document(EnclosureArchitecture::TwoPiece { spec }).mechanical;
            let assembly = resolve(&doc, &pcb);
            assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
            assert!(crate::case::prepare(&assembly.case).is_ok());
            for (id, low, high) in [("bottom", 1.3, 3.0), ("top-case", 3.0, 6.2)] {
                let shell = body(&assembly, id);
                let span = if alignment.is_some() {
                    let mut ops = shell.body.ops.iter();
                    let Some(BodyOp::StepRabbet {
                        z_min,
                        z_max,
                        inset,
                        ..
                    }) = ops.find(|op| {
                        matches!(
                            op,
                            BodyOp::StepRabbet {
                                semantic: Some(FeatureSemantic::AlignmentLip),
                                ..
                            }
                        )
                    })
                    else {
                        panic!("missing lip or rabbet on {id}");
                    };
                    assert_eq!(*z_min, 3.0);
                    let (expected_inset, expected_depth) = if id == "bottom" {
                        (1.0, 0.8)
                    } else {
                        (-1.2, 0.95)
                    };
                    assert_eq!(*inset, expected_inset);
                    assert!((z_max - z_min - expected_depth).abs() < 1e-9);
                    let spans: Vec<_> = shell
                        .body
                        .ops
                        .iter()
                        .filter_map(|op| match op {
                            BodyOp::SubtractPrism {
                                z_min,
                                z_max,
                                semantic: Some(FeatureSemantic::PortCutout),
                                ..
                            } => Some((*z_min, *z_max)),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(spans.len(), 1);
                    if id == "bottom" {
                        assert!(shell.body.ops.iter().any(|op| matches!(
                            op, BodyOp::SubtractPrism { id, z_min, z_max, .. }
                                if id.starts_with("lip-clearance:") && (*z_min, *z_max) == (3.0, 3.8)
                        )));
                    }
                    assert!(shell.body.openings.is_none());
                    spans[0]
                } else {
                    let openings = shell.body.openings.unwrap();
                    assert_eq!(openings.len(), 1);
                    (openings[0].z, openings[0].z + openings[0].height)
                };
                assert!(
                    (span.0 - low).abs() < 1e-9 && (span.1 - high).abs() < 1e-9,
                    "{id}: {span:?}"
                );
            }
        }
    }

    #[test]
    fn seam_must_be_strictly_between_floor_and_bezel_top() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        for seam in [-3.0, 8.0] {
            let spec = TwoPieceSpec {
                parting_seam_z: Some(seam),
                ..spec()
            };
            let doc = document(EnclosureArchitecture::TwoPiece { spec });
            let assembly = resolve(&doc, &pcb);
            assert!(assembly.generation_blocked);
            assert!(
                assembly
                    .diagnostics
                    .iter()
                    .any(|finding| finding.id == "mechanical:parting-seam"
                        && finding.severity == Severity::Error)
            );
        }
    }

    #[test]
    fn shared_lowering_translates_every_feature_variant() {
        let mut semantics = BTreeMap::from([
            ("seat".into(), FeatureSemantic::HeatSetInsert),
            ("cone".into(), FeatureSemantic::Countersink),
        ]);
        let mut ops = Vec::new();
        lower_legacy_features_to_ops(
            &[
                CaseFeature::RoundSeat {
                    id: "seat".into(),
                    at: Vec2 { x: 10.0, y: 10.0 },
                    z: 3.5,
                    height: 2.0,
                    diameter: 3.2,
                },
                CaseFeature::ConicalSeat {
                    id: "cone".into(),
                    at: Vec2 { x: 20.0, y: 20.0 },
                    z: 3.5,
                    height: 1.0,
                    diameter: 4.0,
                    end_diameter: 2.2,
                },
                CaseFeature::SupportPrism {
                    id: "rib".into(),
                    points: vec![
                        Vec2 { x: 30.0, y: 30.0 },
                        Vec2 { x: 34.0, y: 30.0 },
                        Vec2 { x: 34.0, y: 34.0 },
                        Vec2 { x: 30.0, y: 34.0 },
                    ],
                    z: 3.5,
                    height: 1.0,
                },
                // Equal-diameter cones lower to straight cylinders.
                CaseFeature::ConicalSeat {
                    id: "straight".into(),
                    at: Vec2 { x: 40.0, y: 20.0 },
                    z: 3.5,
                    height: 1.0,
                    diameter: 2.2,
                    end_diameter: 2.2,
                },
            ],
            &mut semantics,
            &mut ops,
        )
        .unwrap();
        assert!(
            matches!(&ops[0], BodyOp::SubtractCylinder { id, radius, z_min, z_max, semantic, .. }
                if id.starts_with("seat") && (*radius - 1.6).abs() < 1e-9
                    && (*z_min, *z_max) == (3.5, 5.5)
                    && *semantic == Some(FeatureSemantic::HeatSetInsert)),
            "{ops:?}"
        );
        assert!(
            matches!(&ops[1], BodyOp::SubtractCone { id, r_bottom, r_top, semantic, .. }
                if id.starts_with("cone") && (*r_bottom - 2.0).abs() < 1e-9
                    && (*r_top - 1.1).abs() < 1e-9
                    && *semantic == Some(FeatureSemantic::Countersink)),
            "{ops:?}"
        );
        assert!(
            matches!(&ops[2], BodyOp::UnionPrism { id, z_min, z_max, allow_exterior, .. }
                if id.starts_with("rib") && (*z_min, *z_max) == (3.5, 4.5) && !allow_exterior),
            "{ops:?}"
        );
        assert!(
            matches!(&ops[3], BodyOp::SubtractCylinder { id, .. } if id.starts_with("straight")),
            "{ops:?}"
        );
        assert!(semantics.is_empty(), "{semantics:?}");
    }

    #[test]
    fn shared_lowering_reports_degenerate_features_instead_of_dropping_them() {
        for (feature, fragment) in [
            (
                CaseFeature::RoundSeat {
                    id: "flat".into(),
                    at: Vec2 { x: 0.0, y: 0.0 },
                    z: 0.0,
                    height: 0.0,
                    diameter: 2.0,
                },
                "'flat'",
            ),
            (
                CaseFeature::SupportPrism {
                    id: "line".into(),
                    points: vec![Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 1.0, y: 0.0 }],
                    z: 0.0,
                    height: 1.0,
                },
                "'line'",
            ),
        ] {
            let error = lower_legacy_features_to_ops(
                std::slice::from_ref(&feature),
                &mut BTreeMap::new(),
                &mut Vec::new(),
            )
            .unwrap_err();
            assert!(error.contains(fragment), "{error}");
        }
    }

    #[test]
    fn pending_shells_lower_every_variant_and_bound_blind_drills() {
        let mut shell = plate_case_ir(
            0,
            "top-case",
            "Top case",
            "board",
            Some(3.5),
            4.5,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        shell.body.mounts = Some(vec![
            Mount {
                id: "blind".into(),
                at: Vec2 { x: 10.0, y: 10.0 },
                kind: MountKind::Hole,
                hole_diameter: 2.2,
                boss_diameter: None,
                height: None,
            },
            Mount {
                id: "through".into(),
                at: Vec2 { x: 50.0, y: 30.0 },
                kind: MountKind::Hole,
                hole_diameter: 2.2,
                boss_diameter: None,
                height: None,
            },
        ]);
        shell.body.features = Some(vec![
            CaseFeature::RoundSeat {
                id: "seat:blind".into(),
                at: Vec2 { x: 10.0, y: 10.0 },
                z: 5.0,
                height: 1.5,
                diameter: 3.2,
            },
            CaseFeature::ConicalSeat {
                id: "cone".into(),
                at: Vec2 { x: 20.0, y: 20.0 },
                z: 6.5,
                height: 1.0,
                diameter: 4.0,
                end_diameter: 2.2,
            },
            CaseFeature::SupportPrism {
                id: "rib".into(),
                points: vec![
                    Vec2 { x: 30.0, y: 30.0 },
                    Vec2 { x: 34.0, y: 30.0 },
                    Vec2 { x: 34.0, y: 34.0 },
                    Vec2 { x: 30.0, y: 34.0 },
                ],
                z: 3.5,
                height: 1.0,
            },
        ]);
        shell
            .body
            .feature_semantics
            .insert("seat:blind".into(), FeatureSemantic::HeatSetInsert);
        let stock = vec![BodyOp::Extrude {
            id: "stock:0".into(),
            outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 60.0, 40.0).points),
            holes: Vec::new(),
            z_min: 3.5,
            z_max: 8.0,
            semantic: None,
        }];
        let mut bodies = vec![shell];
        let diagnostics = lower_pending_exact_shells(&mut bodies, vec![("top-case".into(), stock)]);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let ops = &bodies[0].body.ops;
        assert!(
            ops.iter().any(
                |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("seat:blind"))
            ),
            "round seat lowers: {ops:?}"
        );
        assert!(
            ops.iter()
                .any(|op| matches!(op, BodyOp::SubtractCone { id, .. } if id.starts_with("cone"))),
            "conical seat lowers: {ops:?}"
        );
        assert!(
            ops.iter()
                .any(|op| matches!(op, BodyOp::UnionPrism { id, .. } if id.starts_with("rib"))),
            "support prism lowers: {ops:?}"
        );
        assert!(
            !ops.iter()
                .any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id == "hole:blind")),
            "blind drill suppressed: {ops:?}"
        );
        assert!(
            ops.iter().any(
                |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id == "hole:through")
            ),
            "through drill stays: {ops:?}"
        );
        // Invalid features surface as error diagnostics, never silent drops.
        let mut shell = plate_case_ir(
            0,
            "top-case",
            "Top case",
            "board",
            Some(3.5),
            4.5,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        shell.body.features = Some(vec![CaseFeature::RoundSeat {
            id: "flat".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            z: 5.0,
            height: 0.0,
            diameter: 3.2,
        }]);
        let mut bodies = vec![shell];
        let diagnostics =
            lower_pending_exact_shells(&mut bodies, vec![("top-case".into(), vec![])]);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].id, "mechanical:exact-shell-lowering");
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert!(
            diagnostics[0].message.contains("'flat'"),
            "{}",
            diagnostics[0].message
        );
    }

    #[test]
    fn integrated_plate_rejects_seams_above_plate_bottom() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let spec = TwoPieceSpec {
            parting_seam_z: Some(4.0),
            ..spec()
        };
        let doc = document(EnclosureArchitecture::IntegratedPlate { two_piece: spec });
        let assembly = resolve(&doc, &pcb);
        assert!(assembly.generation_blocked);
        let finding = assembly
            .diagnostics
            .iter()
            .find(|finding| finding.id == "mechanical:parting-seam")
            .unwrap();
        assert_eq!(finding.severity, Severity::Error);
        assert!(
            finding.message.contains("switch web"),
            "{}",
            finding.message
        );
    }

    #[test]
    fn lid_boss_hangs_from_the_roof_slab() {
        // Lid stock: walls `[2.0, 6.0)`, roof slab `[6.0, 8.0]`. Lid bosses hang
        // from `wall_z_max - height` (matching `sculpting::ensure_ops_shell`);
        // the drifted `base + thickness` would float the boss `[4.0, 7.0]`
        // half-embedded in the roof slab.
        let mut shell = plate_case_ir(
            0,
            "top-case",
            "Top case",
            "board",
            Some(2.0),
            2.0,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        shell.body.kind = CaseKind::Lid;
        shell.body.wall_height = Some(4.0);
        shell.body.mounts = Some(vec![Mount {
            id: "lid-boss".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            kind: MountKind::Boss,
            hole_diameter: 2.0,
            boss_diameter: Some(5.0),
            height: Some(3.0),
        }]);
        let stock = vec![BodyOp::Extrude {
            id: "stock:0".into(),
            outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 60.0, 40.0).points),
            holes: Vec::new(),
            z_min: 2.0,
            z_max: 8.0,
            semantic: None,
        }];
        let mut bodies = vec![shell];
        let diagnostics = lower_pending_exact_shells(&mut bodies, vec![("top-case".into(), stock)]);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let ops = &bodies[0].body.ops;
        let mut boss = None;
        let mut drill = None;
        for op in ops {
            match op {
                BodyOp::UnionCylinder {
                    id, z_min, z_max, ..
                } if id == "boss:lid-boss" => boss = Some((*z_min, *z_max)),
                BodyOp::SubtractCylinder {
                    id, z_min, z_max, ..
                } if id == "hole:lid-boss" => drill = Some((*z_min, *z_max)),
                _ => {}
            }
        }
        assert_eq!(
            boss.unwrap_or_else(|| panic!("lid boss lowers: {ops:?}")),
            (3.0, 6.0)
        );
        assert_eq!(
            drill.unwrap_or_else(|| panic!("lid drill lowers: {ops:?}")),
            (2.0, 8.0)
        );
    }
}
