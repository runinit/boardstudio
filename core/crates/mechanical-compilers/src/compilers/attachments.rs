//! Modular attachment compiler (underside weights, badges, daughterboard bays,
//! interchangeable port inserts, and local-frame side panels).
//!
//! Runs after Stage 2 architecture compilation: architecture bodies already exist
//! in `out.bodies`, so attachments resolve pockets, joints, and port corridors
//! against the real enclosure. Daughterboard USB-C corridors feed Stage 3 via
//! `out.extra_ports`; port-insert shells stay empty until Stage 3 settles them.
use super::shared::{
    CompileContext, CompiledEnclosure, LegacyCutDedup, push_issue, push_prism_cut,
};
use crate::geometry2d::{add, centered_rect, contour_bounds, inside_outline};
use crate::mechanical::datums::body_z_span;
use crate::mechanical::joints::{JointKind, JointSpec};
use crate::mechanical::ports::{
    AutoPort, THROUGH_WALL as PORT_THROUGH_WALL, daughterboard_port_interface,
    is_walled_enclosure_body, straddled_bodies,
};
use crate::mechanical::profiles::plate_case_ir;
use crate::model::*;

const FASTENER_HOLE_DIAMETER: f64 = 2.2;
const WEIGHT_FASTENER_INSET: f64 = 4.0;
const DB_STANDOFF_BOSS_DIAMETER: f64 = 5.0;
const DB_UNIFIED_HOLE_SPACING_X: f64 = 24.0;
const DB_UNIFIED_HOLE_SPACING_Y: f64 = 12.0;
const DB_CUSTOM_CORNER_INSET: f64 = 3.0;

pub fn compile_attachments(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    if ctx.config.attachments.is_empty() || out.generation_blocked {
        return;
    }
    // Derive the enclosure envelope from the actual built outer shell contours
    // (respecting wide TwoPiece bezels and CNC corner relief), falling back to
    // `ctx.frame_contours` when no outer shell exists yet (H5).
    let shell_contours = body_index_by_role(&out.bodies, BodyRole::BottomCase)
        .or_else(|| body_index_by_role(&out.bodies, BodyRole::TopCase))
        .map(|index| out.bodies[index].contours.as_slice())
        .filter(|contours| !contours.is_empty())
        .unwrap_or(ctx.frame_contours);
    let Some(frame) = FrameGeometry::of(shell_contours) else {
        push_issue(
            out,
            "attachments-no-outline",
            Severity::Warning,
            "Modular attachments were skipped: the enclosure has no usable outline.",
            vec![],
        );
        return;
    };
    compile_weights(ctx, out, &frame);
    compile_badges(ctx, out, &frame);
    // Daughterboard bays run before port inserts so an insert can reference the
    // freshly pushed USB-C corridor via `out.extra_ports`.
    compile_daughterboard(ctx, out, &frame);
    compile_port_inserts(ctx, out);
    compile_side_panels(ctx, out, &frame);
}

/// Enclosure XY bounding box and centroid derived from the frame contours.
struct FrameGeometry {
    lo: Vec2,
    hi: Vec2,
    centroid: Vec2,
}

impl FrameGeometry {
    fn of(contours: &[Contour]) -> Option<Self> {
        let outer: Vec<Contour> = contours
            .iter()
            .filter(|contour| !contour.hole && contour.points.len() >= 3)
            .cloned()
            .collect();
        if outer.is_empty() {
            return None;
        }
        let (lo, hi) = contour_bounds(&outer);
        if ![lo.x, lo.y, hi.x, hi.y].iter().all(|v| v.is_finite()) || hi.x <= lo.x || hi.y <= lo.y {
            return None;
        }
        Some(Self {
            lo,
            hi,
            centroid: Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: (lo.y + hi.y) / 2.0,
            },
        })
    }
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn finite_offset(offset: Vec2) -> bool {
    offset.x.is_finite() && offset.y.is_finite()
}

fn body_index_by_role(bodies: &[CaseIR], role: BodyRole) -> Option<usize> {
    bodies
        .iter()
        .position(|body| body.body.effective_role() == role)
}

fn compile_weights(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure, frame: &FrameGeometry) {
    let bottom = body_index_by_role(&out.bodies, BodyRole::BottomCase);
    for spec in &ctx.config.attachments.weights {
        if ![spec.width, spec.depth, spec.thickness]
            .iter()
            .all(|v| positive_finite(*v))
            || !finite_offset(spec.offset)
        {
            push_issue(
                out,
                "weight-invalid",
                Severity::Warning,
                &format!(
                    "Weight bay {} has invalid dimensions; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        let center = add(frame.centroid, spec.offset);
        let (cx, cy) = (center.x, center.y);
        // Preserve a minimum 0.8 mm structural roof/floor behind weight pockets so
        // exposed weights never punch a through-hole and recessed weights sit in
        // real bottom material rather than floating in empty cavity air (H2).
        let max_pocket_depth = (ctx.datums.bottom_thickness - 0.8).max(0.4);
        let pocket_depth = spec.thickness.min(max_pocket_depth);
        if spec.thickness > max_pocket_depth + 1e-6 {
            push_issue(
                out,
                "weight-thickness",
                Severity::Warning,
                &format!(
                    "Weight bay {} thickness ({:.2} mm) leaves less than 0.8 mm of bottom floor; pocket depth was clamped to {:.2} mm.",
                    spec.id, spec.thickness, pocket_depth
                ),
                vec![format!("weight:{}", spec.id)],
            );
        }
        let z = if spec.exposed {
            ctx.datums.bottom_z
        } else {
            ctx.datums.floor_z - pocket_depth
        };
        let body_id = format!("weight:{}", spec.id);
        let points: Vec<Vec2> = centered_rect(Vec2 {
            x: spec.width,
            y: spec.depth,
        })
        .into_iter()
        .map(|p| add(center, p))
        .collect();
        let mut body = plate_case_ir(
            ctx.document.revision,
            body_id.clone(),
            spec.name.clone(),
            ctx.config.board_id.clone(),
            Some(z),
            spec.thickness,
            vec![Contour {
                points: points.clone(),
                hole: false,
            }],
        );
        body.body.role = Some(BodyRole::Weight);
        out.bodies.push(body);
        out.stack.push(MechanicalStackLayer {
            id: body_id.clone(),
            z,
            thickness: spec.thickness,
        });
        if let Some(bottom) = bottom {
            if !points
                .iter()
                .all(|point| inside_outline(*point, &out.bodies[bottom].contours))
            {
                push_issue(
                    out,
                    "weight-footprint",
                    Severity::Warning,
                    &format!("Weight bay {} exceeds the bottom footprint.", spec.id),
                    vec![body_id.clone()],
                );
            }
            push_prism_cut(
                &mut out.bodies[bottom].body,
                "attachment-pocket",
                ExactRing::from_polygon(&points),
                CaseOpening {
                    points,
                    z,
                    height: pocket_depth,
                },
                Some(FeatureSemantic::WeightPocket),
                Some(FeatureSemantic::WeightPocket),
                LegacyCutDedup::Append,
            );
        }
        let receiver = bottom
            .map(|index| out.bodies[index].body.id.clone())
            .unwrap_or_default();
        // Fastener seats anchor in the remaining structural roof/floor behind the pocket:
        // upward from the pocket roof into `floor_z` for exposed weights, downward from
        // the pocket floor into `bottom_z` for recessed weights.
        let (axis_z, z_from, z_to) = if spec.exposed {
            (1.0, z + pocket_depth, ctx.datums.floor_z)
        } else {
            (-1.0, z, ctx.datums.bottom_z)
        };
        let remaining_stock = (z_to - z_from).abs();
        if !spec.exposed && remaining_stock <= 1.50 + 1e-6 {
            push_issue(
                out,
                "weight-fastener-adhesive",
                Severity::Warning,
                &format!(
                    "Remaining bottom floor ({remaining_stock:.2} mm) under recessed weight '{}' cannot host a blind receiver with 1.50 mm roof; omit bottom screws and retain with adhesive or thicken the floor.",
                    spec.id
                ),
                vec![body_id],
            );
            continue;
        }
        let inset_x = WEIGHT_FASTENER_INSET.min(spec.width / 4.0);
        let inset_y = WEIGHT_FASTENER_INSET.min(spec.depth / 4.0);
        for (corner, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .into_iter()
            .enumerate()
        {
            let at = Vec2 {
                x: cx + sx * (spec.width / 2.0 - inset_x),
                y: cy + sy * (spec.depth / 2.0 - inset_y),
            };
            // Fasteners outside the bottom shell would fail `case::prepare`,
            // so an oversized weight keeps its warning but drops those joints.
            if let Some(bottom) = bottom
                && !inside_outline(at, &out.bodies[bottom].contours)
            {
                continue;
            }
            out.joints.push(JointSpec {
                id: format!("weight-fastener:{}:{corner}", spec.id),
                kind: JointKind::WeightFastener,
                at,
                axis: Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: axis_z,
                },
                z_from,
                z_to,
                hole_diameter: FASTENER_HOLE_DIAMETER,
                boss_diameter: None,
                receiver_body_id: receiver.clone(),
                pass_through_body_ids: vec![body_id.clone()],
                needs_pcb_hole: false,
                pcb_keepout_diameter: None,
                hardware: None,
            });
        }
    }
}

fn compile_badges(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure, frame: &FrameGeometry) {
    for spec in &ctx.config.attachments.badges {
        if ![spec.width, spec.height, spec.thickness]
            .iter()
            .all(|v| positive_finite(*v))
            || !finite_offset(spec.offset)
        {
            push_issue(
                out,
                "badge-invalid",
                Severity::Warning,
                &format!("Badge {} has invalid dimensions; it was skipped.", spec.id),
                vec![],
            );
            continue;
        }
        let body_id = format!("badge:{}", spec.id);
        match spec.side {
            AttachmentSide::Top | AttachmentSide::Bottom => {
                compile_flat_badge(ctx, out, frame, spec, &body_id);
            }
            side => compile_wall_badge(ctx, out, frame, spec, &body_id, side),
        }
    }
}

/// Badges recessed into the top or bottom exterior face in world XY.
fn compile_flat_badge(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
    spec: &BadgeSpec,
    body_id: &str,
) {
    let center = add(frame.centroid, spec.offset);
    let host_role = if spec.side == AttachmentSide::Top {
        BodyRole::TopCase
    } else {
        BodyRole::BottomCase
    };
    // Recess the badge so its outer face sits flush with the host exterior
    // face: just under the top face for top badges, flush with the bottom
    // face for bottom badges (like an exposed weight). Without a host (a top
    // badge on a single-shell case) the badge sits proud of the enclosure
    // top instead of hiding inside the plate.
    let host = body_index_by_role(&out.bodies, host_role)
        .filter(|index| body_z_span(&out.bodies[*index]).is_some());
    let z = match host
        .and_then(|index| body_z_span(&out.bodies[index]).map(|(lo, top)| (index, lo, top)))
    {
        Some((_, lo, _)) if spec.side == AttachmentSide::Bottom => lo,
        Some((_, _, top)) => top - spec.thickness,
        None => ctx.datums.enclosure_top_for_config(ctx.config),
    };
    if host.is_none() {
        push_issue(
            out,
            "badge-no-host",
            Severity::Warning,
            &format!(
                "Badge {} has no host body; it sits on the enclosure surface without a pocket.",
                spec.id
            ),
            vec![body_id.to_owned()],
        );
    }
    let points: Vec<Vec2> = centered_rect(Vec2 {
        x: spec.width,
        y: spec.height,
    })
    .into_iter()
    .map(|p| add(center, p))
    .collect();
    let mut body = plate_case_ir(
        ctx.document.revision,
        body_id.to_owned(),
        spec.name.clone(),
        ctx.config.board_id.clone(),
        Some(z),
        spec.thickness,
        vec![Contour {
            points: points.clone(),
            hole: false,
        }],
    );
    body.body.role = Some(BodyRole::Badge);
    out.bodies.push(body);
    if let Some(host) = host {
        // `FeatureSemantic` has no badge-pocket variant (contracts are owned by
        // another lane), so the recess reuses the generic milled-relief tag.
        push_prism_cut(
            &mut out.bodies[host].body,
            "attachment-pocket",
            ExactRing::from_polygon(&points),
            CaseOpening {
                points,
                z,
                height: spec.thickness,
            },
            Some(FeatureSemantic::ReliefSlot),
            Some(FeatureSemantic::ReliefSlot),
            LegacyCutDedup::Append,
        );
    }
}

struct WallFrame {
    length: f64,
    height: f64,
    corner: Vec3,
    center: Vec3,
    x_axis: Vec3,
    y_axis: Vec3,
    z_axis: Vec3,
}

/// Right-handed (`x × y = z`) local frame on a vertical enclosure wall with
/// `+Z` pointing outward and `+Y` pointing upward (`+Z` in world space).
fn wall_frame(
    side: AttachmentSide,
    frame: &FrameGeometry,
    bottom_z: f64,
    enclosure_top: f64,
) -> Option<WallFrame> {
    let height = enclosure_top - bottom_z;
    let wall_mid_z = (bottom_z + enclosure_top) / 2.0;
    let span_x = frame.hi.x - frame.lo.x;
    let span_y = frame.hi.y - frame.lo.y;
    let (length, corner, center, x_axis, z_axis) = match side {
        AttachmentSide::Rear => (
            span_x,
            Vec3 {
                x: frame.hi.x,
                y: frame.hi.y,
                z: bottom_z,
            },
            Vec3 {
                x: frame.centroid.x,
                y: frame.hi.y,
                z: wall_mid_z,
            },
            Vec3 {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
        ),
        AttachmentSide::Front => (
            span_x,
            Vec3 {
                x: frame.lo.x,
                y: frame.lo.y,
                z: bottom_z,
            },
            Vec3 {
                x: frame.centroid.x,
                y: frame.lo.y,
                z: wall_mid_z,
            },
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: -1.0,
                z: 0.0,
            },
        ),
        AttachmentSide::Right => (
            span_y,
            Vec3 {
                x: frame.hi.x,
                y: frame.lo.y,
                z: bottom_z,
            },
            Vec3 {
                x: frame.hi.x,
                y: frame.centroid.y,
                z: wall_mid_z,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        ),
        AttachmentSide::Left => (
            span_y,
            Vec3 {
                x: frame.lo.x,
                y: frame.hi.y,
                z: bottom_z,
            },
            Vec3 {
                x: frame.lo.x,
                y: frame.centroid.y,
                z: wall_mid_z,
            },
            Vec3 {
                x: 0.0,
                y: -1.0,
                z: 0.0,
            },
            Vec3 {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            },
        ),
        AttachmentSide::Top | AttachmentSide::Bottom => return None,
    };
    Some(WallFrame {
        length,
        height,
        corner,
        center,
        x_axis,
        y_axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_axis,
    })
}

/// Badges mounted flush against a vertical outer wall in a local frame.
///
/// The local rect is centered on the wall-face anchor with local `+Z` along the
/// outward wall normal, so the badge occupies `[face - thickness, face]`.
fn compile_wall_badge(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
    spec: &BadgeSpec,
    body_id: &str,
    side: AttachmentSide,
) {
    let enclosure_top = ctx.datums.enclosure_top_for_config(ctx.config);
    let Some(wall) = wall_frame(side, frame, ctx.datums.bottom_z, enclosure_top) else {
        return;
    };
    let face = Vec3 {
        x: wall.center.x + wall.x_axis.x.abs() * spec.offset.x,
        y: wall.center.y + wall.x_axis.y.abs() * spec.offset.x,
        z: wall.center.z + spec.offset.y,
    };
    let pose = Pose3 {
        origin: Vec3 {
            x: face.x - wall.z_axis.x * spec.thickness,
            y: face.y - wall.z_axis.y * spec.thickness,
            z: face.z - wall.z_axis.z * spec.thickness,
        },
        x_axis: wall.x_axis,
        y_axis: wall.y_axis,
        z_axis: wall.z_axis,
    };
    if pose.validate().is_err() {
        push_issue(
            out,
            "badge-pose",
            Severity::Warning,
            &format!(
                "Badge {} has a degenerate wall placement; it was skipped.",
                spec.id
            ),
            vec![body_id.to_owned()],
        );
        return;
    }
    // CAD builds posed bodies in local space (`z` is the local base) and then
    // applies the pose, so the rect stays centered on the local origin.
    let mut body = plate_case_ir(
        ctx.document.revision,
        body_id.to_owned(),
        spec.name.clone(),
        ctx.config.board_id.clone(),
        Some(0.0),
        spec.thickness,
        vec![Contour {
            points: centered_rect(Vec2 {
                x: spec.width,
                y: spec.height,
            })
            .to_vec(),
            hole: false,
        }],
    );
    body.body.role = Some(BodyRole::Badge);
    body.body.pose = pose;
    out.bodies.push(body);
}

fn compile_daughterboard(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
) {
    let Some(spec) = ctx.config.attachments.daughterboard.as_ref() else {
        return;
    };
    if ![spec.width, spec.depth, spec.thickness]
        .iter()
        .all(|v| positive_finite(*v))
        || !finite_offset(spec.offset)
    {
        push_issue(
            out,
            "daughterboard-invalid",
            Severity::Warning,
            &format!(
                "Daughterboard bay {} has invalid dimensions; it was skipped.",
                spec.id
            ),
            vec![],
        );
        return;
    }
    let bay_center = Vec2 {
        x: frame.centroid.x + spec.offset.x,
        y: frame.centroid.y + spec.offset.y,
    };
    let bay_floor_z = ctx.datums.floor_z;
    // Daughterboard standoffs rise from `bay_floor_z` into the empty cavity above;
    // do not subtract a cavity-height pocket across the same Z span, which would
    // delete the standoffs on legacy bodies (H1).
    let receiver = body_index_by_role(&out.bodies, BodyRole::BottomCase)
        .map(|index| out.bodies[index].body.id.clone())
        .unwrap_or_default();
    // Unified bays share the standard 24 x 12 mm hole spacing clamped inside
    // the bay; custom bays inset 3 mm from each corner.
    let (spacing_x, spacing_y) = match spec.preset {
        DaughterboardPreset::UnifiedC3
        | DaughterboardPreset::UnifiedS1
        | DaughterboardPreset::UnifiedC5 => (
            DB_UNIFIED_HOLE_SPACING_X.min(spec.width),
            DB_UNIFIED_HOLE_SPACING_Y.min(spec.depth),
        ),
        DaughterboardPreset::Custom => (
            (spec.width - 2.0 * DB_CUSTOM_CORNER_INSET).max(0.0),
            (spec.depth - 2.0 * DB_CUSTOM_CORNER_INSET).max(0.0),
        ),
    };
    for (corner, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .into_iter()
        .enumerate()
    {
        let at = Vec2 {
            x: bay_center.x + sx * spacing_x / 2.0,
            y: bay_center.y + sy * spacing_y / 2.0,
        };
        // Standoffs outside the bottom shell would fail `case::prepare`.
        if let Some(bottom) = body_index_by_role(&out.bodies, BodyRole::BottomCase)
            && !inside_outline(at, &out.bodies[bottom].contours)
        {
            continue;
        }
        out.joints.push(JointSpec {
            id: format!("daughterboard-mount:{}:{corner}", spec.id),
            kind: JointKind::DaughterboardMount,
            at,
            axis: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            z_from: bay_floor_z,
            z_to: bay_floor_z + spec.thickness,
            hole_diameter: FASTENER_HOLE_DIAMETER,
            boss_diameter: Some(DB_STANDOFF_BOSS_DIAMETER),
            receiver_body_id: receiver.clone(),
            pass_through_body_ids: Vec::new(),
            needs_pcb_hole: false,
            pcb_keepout_diameter: None,
            hardware: None,
        });
    }
    if let Some(EnclosureArchitecture::Gasket {
        carrier: GasketCarrier::Pcb,
        compression,
        ..
    }) = &ctx.config.architecture
    {
        let (canonical_travel, _, _) =
            crate::mechanical::datums::effective_gasket_travel(ctx.config);
        let downward_travel = compression
            .as_ref()
            .map_or(canonical_travel, |c| c.downward_travel_mm)
            .max(0.0);
        let ffc_clearance =
            (ctx.datums.pcb_bottom - downward_travel) - (bay_floor_z + spec.thickness);
        if ffc_clearance < 2.0 - 1e-6 {
            push_issue(
                out,
                "daughterboard-ffc-clearance",
                Severity::Warning,
                &format!(
                    "Floating-PCB daughterboard bay '{}' leaves only {ffc_clearance:.2} mm of vertical FFC/JST-SH routing clearance below max PCB travel (requires >= 2.00 mm).",
                    spec.id
                ),
                vec![format!("daughterboard:{}", spec.id)],
            );
        }
    }
    push_daughterboard_port(ctx, out, frame, spec, bay_floor_z);
}

/// Rear USB-C access corridor for a daughterboard bay, resolved against the
/// enclosure's rear wall and handed to Stage 3 through `out.extra_ports`.
fn push_daughterboard_port(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
    spec: &DaughterboardSpec,
    bay_floor_z: f64,
) {
    let interface = daughterboard_port_interface(spec);
    // The interface anchor is bay-relative; the absolute anchor is the bay
    // center (`frame.centroid + spec.offset`) plus the rear-edge inset.
    let anchor = Vec2 {
        x: frame.centroid.x + interface.at.x,
        y: frame.centroid.y + interface.at.y,
    };
    let reach = frame.hi.y - anchor.y;
    if !reach.is_finite() || reach <= 0.0 {
        push_issue(
            out,
            "daughterboard-port-unreachable",
            Severity::Warning,
            &format!(
                "Daughterboard bay {} cannot reach the rear wall; its USB-C opening was skipped.",
                spec.id
            ),
            vec![],
        );
        return;
    }
    let length = interface.out.x.hypot(interface.out.y);
    let outward = if length.is_finite() && length > 1e-9 {
        Vec2 {
            x: interface.out.x / length,
            y: interface.out.y / length,
        }
    } else {
        Vec2 { x: 0.0, y: 1.0 }
    };
    let lateral = Vec2 {
        x: -outward.y,
        y: outward.x,
    };
    let pad = ctx.config.clearance.max(0.2);
    let offset = Vec2 {
        x: lateral.x * (interface.width / 2.0 + pad),
        y: lateral.y * (interface.width / 2.0 + pad),
    };
    let start = Vec2 {
        x: anchor.x - outward.x * PORT_THROUGH_WALL,
        y: anchor.y - outward.y * PORT_THROUGH_WALL,
    };
    let end = Vec2 {
        x: anchor.x + outward.x * (reach + PORT_THROUGH_WALL),
        y: anchor.y + outward.y * (reach + PORT_THROUGH_WALL),
    };
    let bottom = bay_floor_z + spec.thickness + interface.z_bottom - pad;
    let top = bay_floor_z + spec.thickness + interface.z_bottom + interface.height + pad;
    out.extra_ports.push(AutoPort {
        part_id: format!("{}:usb-c", spec.id),
        max_reach: (reach + PORT_THROUGH_WALL + 4.0).max(18.0),
        corner_radius: interface.corner_radius,
        opening: CaseOpening {
            points: vec![
                Vec2 {
                    x: start.x - offset.x,
                    y: start.y - offset.y,
                },
                Vec2 {
                    x: end.x - offset.x,
                    y: end.y - offset.y,
                },
                Vec2 {
                    x: end.x + offset.x,
                    y: end.y + offset.y,
                },
                Vec2 {
                    x: start.x + offset.x,
                    y: start.y + offset.y,
                },
            ],
            z: bottom,
            height: top - bottom,
        },
    });
}

fn compile_port_inserts(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    if ctx.config.attachments.port_inserts.is_empty() {
        return;
    }
    let walled = out
        .bodies
        .iter()
        .filter(|body| is_walled_enclosure_body(body))
        .count();
    for spec in &ctx.config.attachments.port_inserts {
        if spec.id.trim().is_empty()
            || spec.port_id.trim().is_empty()
            || ![spec.width, spec.height, spec.depth]
                .iter()
                .all(|v| positive_finite(*v))
        {
            push_issue(
                out,
                "port-insert-invalid",
                Severity::Warning,
                &format!(
                    "Port insert {} has invalid dimensions; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        // An unsettled shell (empty contours, zero thickness) fails
        // `case::prepare`, so only allocate when Stage 3 can settle it: a
        // multi-body housing whose seam the referenced port straddles.
        if walled < 2 {
            push_issue(
                out,
                "port-insert-single-body",
                Severity::Warning,
                &format!(
                    "Port insert {} requires a multi-body seam-straddling port; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        if super::shared::is_gasket_architecture(ctx.config) {
            push_issue(
                out,
                "port-insert-gasket",
                Severity::Warning,
                &format!(
                    "Port insert {} requires a split seam-straddling port; gasket housings pre-distribute ports without splitting, so it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        let port = ctx
            .auto_openings
            .iter()
            .chain(out.extra_ports.iter())
            .find(|port| port.part_id == spec.port_id);
        let Some(port) = port else {
            push_issue(
                out,
                "port-insert-unknown-port",
                Severity::Warning,
                &format!(
                    "Port insert {} references unknown port {}; it was skipped.",
                    spec.id, spec.port_id
                ),
                vec![],
            );
            continue;
        };
        let straddles = straddled_bodies(&out.bodies, &port.opening, port.max_reach).len() >= 2;
        if !straddles {
            push_issue(
                out,
                "port-insert-no-seam",
                Severity::Warning,
                &format!(
                    "Port insert {} does not straddle a multi-body seam; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        // The id must match `ports::emit_port_insert`'s lookup exactly; Stage 3
        // settles the plug footprint, Z, and thickness from the straddled port.
        let mut shell = plate_case_ir(
            ctx.document.revision,
            spec.id.clone(),
            spec.id.clone(),
            ctx.config.board_id.clone(),
            None,
            0.0,
            Vec::new(),
        );
        shell.body.role = Some(BodyRole::PortInsert);
        out.bodies.push(shell);
    }
}

fn compile_side_panels(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
) {
    let enclosure_top = ctx.datums.enclosure_top_for_config(ctx.config);
    for spec in &ctx.config.attachments.side_panels {
        if spec.id.trim().is_empty()
            || !positive_finite(spec.thickness)
            || !spec.inset.is_finite()
            || spec.inset < 0.0
        {
            push_issue(
                out,
                "side-panel-invalid",
                Severity::Warning,
                &format!(
                    "Side panel {} has invalid dimensions; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        // Panels are built in body-local `[0..length] x [0..height]` space and
        // posed onto the housing side.
        let (length, height, origin, x_axis, y_axis, z_axis) =
            if let Some(wall) = wall_frame(spec.side, frame, ctx.datums.bottom_z, enclosure_top) {
                (
                    wall.length - 2.0 * spec.inset,
                    wall.height - 2.0 * spec.inset,
                    Vec3 {
                        x: wall.corner.x + wall.x_axis.x * spec.inset,
                        y: wall.corner.y + wall.x_axis.y * spec.inset,
                        z: wall.corner.z + spec.inset,
                    },
                    wall.x_axis,
                    wall.y_axis,
                    wall.z_axis,
                )
            } else {
                (
                    frame.hi.x - frame.lo.x - 2.0 * spec.inset,
                    frame.hi.y - frame.lo.y - 2.0 * spec.inset,
                    Vec3 {
                        x: frame.lo.x + spec.inset,
                        y: frame.lo.y + spec.inset,
                        z: if spec.side == AttachmentSide::Top {
                            enclosure_top
                        } else {
                            ctx.datums.bottom_z - spec.thickness
                        },
                    },
                    Vec3 {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    Vec3 {
                        x: 0.0,
                        y: 1.0,
                        z: 0.0,
                    },
                    Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0,
                    },
                )
            };
        if ![length, height].iter().all(|v| positive_finite(*v)) {
            push_issue(
                out,
                "side-panel-extent",
                Severity::Warning,
                &format!(
                    "Side panel {} does not fit the enclosure extent; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        let pose = Pose3 {
            origin,
            x_axis,
            y_axis,
            z_axis,
        };
        if pose.validate().is_err() {
            push_issue(
                out,
                "side-panel-pose",
                Severity::Warning,
                &format!(
                    "Side panel {} has a degenerate placement; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        let body_id = format!("side-panel:{}", spec.id);
        let mut body = plate_case_ir(
            ctx.document.revision,
            body_id,
            spec.name.clone(),
            ctx.config.board_id.clone(),
            Some(0.0),
            spec.thickness,
            vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: length, y: 0.0 },
                    Vec2 {
                        x: length,
                        y: height,
                    },
                    Vec2 { x: 0.0, y: height },
                ],
                hole: false,
            }],
        );
        body.body.role = Some(BodyRole::SidePanel);
        body.body.pose = pose;
        out.bodies.push(body);
    }
}

#[cfg(test)]
mod tests;
