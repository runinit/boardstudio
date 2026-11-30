//! Modular attachment compiler (underside weights, badges, daughterboard bays,
//! interchangeable port inserts, and local-frame side panels).
//!
//! Runs after Stage 2 architecture compilation: architecture bodies already exist
//! in `out.bodies`, so attachments resolve pockets, joints, and port corridors
//! against the real enclosure. Daughterboard USB-C corridors feed Stage 3 via
//! `out.extra_ports`; port-insert shells stay empty until Stage 3 settles them.
use super::super::joints::{JointKind, JointSpec};
use super::super::plate_case_ir;
use super::super::ports::{AutoPort, daughterboard_port_interface};
use super::{CompileContext, CompiledEnclosure, push_issue};
use crate::geometry2d::{add, contour_bounds, distance, inside_outline, scale, sub};
use crate::model::*;
use boardstudio_contracts::polygon_contains;

const FASTENER_HOLE_DIAMETER: f64 = 2.2;
const WEIGHT_FASTENER_INSET: f64 = 4.0;
const DB_STANDOFF_BOSS_DIAMETER: f64 = 5.0;
const DB_UNIFIED_HOLE_SPACING_X: f64 = 24.0;
const DB_UNIFIED_HOLE_SPACING_Y: f64 = 12.0;
const DB_CUSTOM_CORNER_INSET: f64 = 3.0;
/// Corridor overrun past the anchor and the outer wall face. Must match the
/// private `THROUGH_WALL` in `super::super::ports` so split/widen math agrees.
const PORT_THROUGH_WALL: f64 = 0.05;

pub(in crate::mechanical) fn compile_attachments(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
) {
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

/// Counter-clockwise rectangle ring centered at (`cx`, `cy`).
fn rect_points(cx: f64, cy: f64, width: f64, depth: f64) -> Vec<Vec2> {
    let (hx, hy) = (width / 2.0, depth / 2.0);
    vec![
        Vec2 {
            x: cx - hx,
            y: cy - hy,
        },
        Vec2 {
            x: cx + hx,
            y: cy - hy,
        },
        Vec2 {
            x: cx + hx,
            y: cy + hy,
        },
        Vec2 {
            x: cx - hx,
            y: cy + hy,
        },
    ]
}

fn body_index_by_role(bodies: &[CaseIR], role: BodyRole) -> Option<usize> {
    bodies
        .iter()
        .position(|body| body.body.effective_role() == role)
}

/// World Z span of a body: walls extend a non-Plate body above its skin.
fn body_span(body: &CaseIR) -> Option<(f64, f64)> {
    let z = body.body.z?;
    let wall = if body.body.kind == CaseKind::Plate {
        0.0
    } else {
        body.body.wall_height.unwrap_or(0.0)
    };
    let top = z + body.body.thickness + wall;
    (top > z).then_some((z, top))
}

/// Start-edge anchors of a 4-point port corridor, mirroring Stage 3's
/// `straddled_bodies` derivation: the corridor must start inside one wall ring
/// for the split to reach that body.
fn corridor_anchors(port: &CaseOpening) -> Option<[Vec2; 3]> {
    let [start, end, _, other_start] = port.points.as_slice() else {
        return None;
    };
    let length = distance(*start, *end);
    if !length.is_finite()
        || length <= 1e-9
        || !port.z.is_finite()
        || !port.height.is_finite()
        || port.height <= 0.0
    {
        return None;
    }
    let outward = scale(sub(*end, *start), 1.0 / length);
    let first = add(*start, scale(outward, PORT_THROUGH_WALL));
    let last = add(*other_start, scale(outward, PORT_THROUGH_WALL));
    let mid = scale(add(first, last), 0.5);
    Some([first, mid, last])
}

fn is_walled_enclosure_body(body: &CaseIR) -> bool {
    matches!(
        body.body.effective_role(),
        BodyRole::BottomCase | BodyRole::TopCase | BodyRole::MidLayer
    )
}

/// Cut a pocket opening into `bodies[index]` tagged with `semantic`.
///
/// Bodies carrying `BodyOp` ops receive an equivalent `BodyOp::SubtractPrism`
/// so attachment pockets compose seamlessly with `TwoPiece` lips and
/// `IntegratedPlate` shells without violating the kernel's no-mixed-ops rule.
fn push_pocket(
    out: &mut CompiledEnclosure,
    index: usize,
    points: Vec<Vec2>,
    z: f64,
    height: f64,
    semantic: FeatureSemantic,
) -> bool {
    let body = &mut out.bodies[index].body;
    if !body.ops.is_empty() {
        let op_id = format!("attachment-pocket:{}", body.ops.len());
        body.ops.push(BodyOp::SubtractPrism {
            id: op_id,
            ring: ExactRing::from_polygon(&points),
            z_min: z,
            z_max: z + height,
            semantic: Some(semantic),
        });
        return true;
    }
    let openings = body.openings.get_or_insert_with(Vec::new);
    let at = openings.len();
    openings.push(CaseOpening { points, z, height });
    body.feature_semantics
        .insert(format!("opening:{at}"), semantic);
    true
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
        let cx = frame.centroid.x + spec.offset.x;
        let cy = frame.centroid.y + spec.offset.y;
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
        let points = rect_points(cx, cy, spec.width, spec.depth);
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
            push_pocket(
                out,
                bottom,
                points,
                z,
                pocket_depth,
                FeatureSemantic::WeightPocket,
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
    let cx = frame.centroid.x + spec.offset.x;
    let cy = frame.centroid.y + spec.offset.y;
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
        .filter(|index| body_span(&out.bodies[*index]).is_some());
    let z = match host
        .and_then(|index| body_span(&out.bodies[index]).map(|(lo, top)| (index, lo, top)))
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
    let points = rect_points(cx, cy, spec.width, spec.height);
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
        push_pocket(
            out,
            host,
            points,
            z,
            spec.thickness,
            FeatureSemantic::ReliefSlot,
        );
    }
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
    let wall_mid_z = (ctx.datums.bottom_z + enclosure_top) / 2.0;
    // Each basis below is right-handed (`x × y = z`) with local `+Z` outward.
    let (face, x_axis, y_axis, z_axis) = match side {
        AttachmentSide::Rear => (
            Vec3 {
                x: frame.centroid.x + spec.offset.x,
                y: frame.hi.y,
                z: wall_mid_z + spec.offset.y,
            },
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
        ),
        AttachmentSide::Front => (
            Vec3 {
                x: frame.centroid.x + spec.offset.x,
                y: frame.lo.y,
                z: wall_mid_z + spec.offset.y,
            },
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            Vec3 {
                x: 0.0,
                y: -1.0,
                z: 0.0,
            },
        ),
        AttachmentSide::Right => (
            Vec3 {
                x: frame.hi.x,
                y: frame.centroid.y + spec.offset.x,
                z: wall_mid_z + spec.offset.y,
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
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        ),
        _ => (
            Vec3 {
                x: frame.lo.x,
                y: frame.centroid.y + spec.offset.x,
                z: wall_mid_z + spec.offset.y,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            Vec3 {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            },
        ),
    };
    let pose = Pose3 {
        origin: Vec3 {
            x: face.x - z_axis.x * spec.thickness,
            y: face.y - z_axis.y * spec.thickness,
            z: face.z - z_axis.z * spec.thickness,
        },
        x_axis,
        y_axis,
        z_axis,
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
            points: rect_points(0.0, 0.0, spec.width, spec.height),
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
        let (canonical_travel, _, _) = super::super::datums::effective_gasket_travel(ctx.config);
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
        if super::is_gasket_architecture(ctx.config) {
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
        let opening = ctx
            .auto_openings
            .iter()
            .find(|port| port.part_id == spec.port_id)
            .map(|port| &port.opening)
            .or_else(|| {
                out.extra_ports
                    .iter()
                    .find(|port| port.part_id == spec.port_id)
                    .map(|port| &port.opening)
            });
        let Some(opening) = opening else {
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
        let straddles = corridor_anchors(opening).is_some_and(|anchors| {
            let top = opening.z + opening.height;
            out.bodies
                .iter()
                .filter(|body| {
                    is_walled_enclosure_body(body)
                        && body_span(body).is_some_and(|(lo, hi)| top > lo && opening.z < hi)
                        && body.contours.iter().any(|ring| {
                            !ring.hole
                                && anchors
                                    .iter()
                                    .all(|anchor| polygon_contains(&ring.points, *anchor))
                        })
                })
                .count()
                >= 2
        });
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
        // posed onto the housing side; every basis below is right-handed
        // (`x × y = z`) with local `+Z` along the outward face normal.
        let (length, height, origin, x_axis, y_axis, z_axis) = match spec.side {
            AttachmentSide::Rear => (
                frame.hi.x - frame.lo.x - 2.0 * spec.inset,
                enclosure_top - ctx.datums.bottom_z - 2.0 * spec.inset,
                Vec3 {
                    x: frame.hi.x - spec.inset,
                    y: frame.hi.y,
                    z: ctx.datums.bottom_z + spec.inset,
                },
                Vec3 {
                    x: -1.0,
                    y: 0.0,
                    z: 0.0,
                },
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0,
                },
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            ),
            AttachmentSide::Front => (
                frame.hi.x - frame.lo.x - 2.0 * spec.inset,
                enclosure_top - ctx.datums.bottom_z - 2.0 * spec.inset,
                Vec3 {
                    x: frame.lo.x + spec.inset,
                    y: frame.lo.y,
                    z: ctx.datums.bottom_z + spec.inset,
                },
                Vec3 {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0,
                },
                Vec3 {
                    x: 0.0,
                    y: -1.0,
                    z: 0.0,
                },
            ),
            AttachmentSide::Right => (
                frame.hi.y - frame.lo.y - 2.0 * spec.inset,
                enclosure_top - ctx.datums.bottom_z - 2.0 * spec.inset,
                Vec3 {
                    x: frame.hi.x,
                    y: frame.lo.y + spec.inset,
                    z: ctx.datums.bottom_z + spec.inset,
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
                Vec3 {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            ),
            AttachmentSide::Left => (
                frame.hi.y - frame.lo.y - 2.0 * spec.inset,
                enclosure_top - ctx.datums.bottom_z - 2.0 * spec.inset,
                Vec3 {
                    x: frame.lo.x,
                    y: frame.hi.y - spec.inset,
                    z: ctx.datums.bottom_z + spec.inset,
                },
                Vec3 {
                    x: 0.0,
                    y: -1.0,
                    z: 0.0,
                },
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0,
                },
                Vec3 {
                    x: -1.0,
                    y: 0.0,
                    z: 0.0,
                },
            ),
            AttachmentSide::Top => (
                frame.hi.x - frame.lo.x - 2.0 * spec.inset,
                frame.hi.y - frame.lo.y - 2.0 * spec.inset,
                Vec3 {
                    x: frame.lo.x + spec.inset,
                    y: frame.lo.y + spec.inset,
                    z: enclosure_top,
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
            ),
            AttachmentSide::Bottom => (
                frame.hi.x - frame.lo.x - 2.0 * spec.inset,
                frame.hi.y - frame.lo.y - 2.0 * spec.inset,
                Vec3 {
                    x: frame.lo.x + spec.inset,
                    y: frame.lo.y + spec.inset,
                    z: ctx.datums.bottom_z - spec.thickness,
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
            ),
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
mod tests {
    use super::super::super::datums::EnclosureDatums;
    use super::super::super::keepouts::KeepoutMap;
    use super::*;
    use crate::test_support::*;

    /// Owned inputs for a [`CompileContext`]; every slice borrows from here.
    struct Harness {
        document: ProjectDoc,
        config: MechanicalConfiguration,
        contours: Vec<Contour>,
        datums: EnclosureDatums,
        keepouts: KeepoutMap,
    }

    impl Harness {
        fn new(config: MechanicalConfiguration) -> Self {
            let document = switch_document(Vec::new(), Vec::new());
            let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
            let datums = EnclosureDatums::solve(&config, -8.0, 0.0);
            let keepouts = KeepoutMap::from_configuration(&config);
            Self {
                document,
                config,
                contours,
                datums,
                keepouts,
            }
        }

        fn context<'a>(&'a self, auto_openings: &'a [AutoPort]) -> CompileContext<'a> {
            CompileContext {
                document: &self.document,
                config: &self.config,
                contours: &self.contours,
                plate_contours: &self.contours,
                frame_contours: &self.contours,
                plate_foam_contours: &[],
                bottom_foam_contours: &[],
                profile_openings: &[],
                auto_openings,
                component_volumes: &[],
                keepouts: &self.keepouts,
                datums: &self.datums,
                suspension_bosses: &[],
                prior_blocked: false,
            }
        }
    }

    /// Full `resolve` with `mutate` applied to the tray configuration.
    fn resolve_with(
        mutate: impl FnOnce(&mut MechanicalConfiguration),
    ) -> (MechanicalAssembly, MechanicalConfiguration) {
        let mut document = switch_document(Vec::new(), Vec::new());
        let mut config = configuration("board");
        mutate(&mut config);
        document.mechanical = Some(config.clone());
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        let assembly = super::super::super::resolve(&document, &contours);
        (assembly, config)
    }

    fn body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.id == id)
            .unwrap_or_else(|| panic!("expected body {id:?}"))
    }

    fn has_diagnostic(assembly: &MechanicalAssembly, id: &str) -> bool {
        assembly.diagnostics.iter().any(|finding| finding.id == id)
    }

    fn assert_prepares(assembly: &MechanicalAssembly) {
        assert!(
            crate::case::prepare(&assembly.case).is_ok(),
            "case::prepare failed: {:?}",
            crate::case::prepare(&assembly.case).err()
        );
        assert!(
            !assembly
                .diagnostics
                .iter()
                .any(|finding| finding.severity == Severity::Error),
            "unexpected errors: {:?}",
            assembly.diagnostics
        );
    }

    fn weight_spec(id: &str, exposed: bool) -> WeightBaySpec {
        WeightBaySpec {
            id: id.into(),
            name: format!("{id} weight"),
            exposed,
            width: 40.0,
            depth: 20.0,
            thickness: 3.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        }
    }

    fn badge_spec(id: &str, side: AttachmentSide) -> BadgeSpec {
        BadgeSpec {
            id: id.into(),
            name: format!("{id} badge"),
            side,
            width: 20.0,
            height: 10.0,
            thickness: 1.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        }
    }

    #[test]
    fn empty_attachments_emit_nothing() {
        let (assembly, _) = resolve_with(|_| {});
        assert!(
            assembly.case.bodies.iter().all(|body| !matches!(
                body.body.effective_role(),
                BodyRole::Weight | BodyRole::Badge | BodyRole::PortInsert | BodyRole::SidePanel
            )),
            "no attachment bodies without attachments"
        );
        assert_prepares(&assembly);
    }

    #[test]
    fn blocked_generation_returns_early() {
        let mut config = configuration("board");
        config.attachments.weights.push(weight_spec("brass", true));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure {
            generation_blocked: true,
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&[]), &mut out);
        assert!(out.bodies.is_empty());
        assert!(out.joints.is_empty());
        assert!(out.extra_ports.is_empty());
        assert!(out.diagnostics.is_empty());
    }

    #[test]
    fn exposed_weight_sits_flush_with_pocket_fasteners_and_stack_layer() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(weight_spec("brass", true));
        });
        assert_prepares(&assembly);
        let bottom = body(&assembly, "bottom");
        let bottom_z = bottom.body.z.unwrap();
        let weight = body(&assembly, "weight:brass");
        assert_eq!(weight.body.name, "brass weight");
        assert_eq!(weight.body.role, Some(BodyRole::Weight));
        assert_eq!(weight.body.kind, CaseKind::Plate);
        assert_eq!(weight.body.z, Some(bottom_z));
        assert_eq!(weight.body.thickness, 3.0);
        let (lo, hi) = crate::geometry2d::points_bounds(&weight.contours[0].points);
        assert!((lo.x - 20.0).abs() < 1e-9);
        assert!((hi.x - 60.0).abs() < 1e-9);
        assert!((lo.y - 10.0).abs() < 1e-9);
        assert!((hi.y - 30.0).abs() < 1e-9);

        let openings = bottom.body.openings.as_ref().unwrap();
        let expected_pocket_depth = (bottom.body.thickness - 0.8).clamp(0.4, 3.0);
        let pocket = openings
            .iter()
            .find(|opening| {
                opening.z == bottom_z && (opening.height - expected_pocket_depth).abs() < 1e-9
            })
            .expect("weight pocket in bottom");
        assert_eq!(pocket.points.len(), 4);
        let position = openings.iter().position(|o| o == pocket).unwrap();
        assert_eq!(
            bottom
                .body
                .feature_semantics
                .get(&format!("opening:{position}")),
            Some(&FeatureSemantic::WeightPocket)
        );

        let fasteners: Vec<_> = bottom
            .body
            .mounts
            .as_ref()
            .unwrap()
            .iter()
            .filter(|mount| mount.id.starts_with("weight-fastener:brass:"))
            .collect();
        assert_eq!(fasteners.len(), 4);
        for mount in &fasteners {
            assert_eq!(mount.hole_diameter, FASTENER_HOLE_DIAMETER);
        }
        let weight_holes = weight
            .body
            .mounts
            .as_ref()
            .unwrap()
            .iter()
            .filter(|mount| mount.id.starts_with("weight-fastener:brass:"))
            .count();
        assert_eq!(weight_holes, 4);

        let layer = assembly
            .stack
            .iter()
            .find(|layer| layer.id == "weight:brass")
            .expect("weight stack layer");
        assert_eq!((layer.z, layer.thickness), (bottom_z, 3.0));
        assert!(
            assembly
                .pcb_mount_requirements
                .iter()
                .all(|requirement| { !requirement.id.starts_with("weight-fastener:") }),
            "weight fasteners need no PCB holes"
        );
    }

    #[test]
    fn recessed_weight_sits_on_the_cavity_floor() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(weight_spec("steel", false));
        });
        assert_prepares(&assembly);
        let bottom = body(&assembly, "bottom");
        let floor_z = bottom.body.z.unwrap() + bottom.body.thickness;
        let expected_recess = (bottom.body.thickness - 0.8).clamp(0.4, 3.0);
        let expected_z = floor_z - expected_recess;
        let weight = body(&assembly, "weight:steel");
        let weight_z = weight.body.z.unwrap();
        assert!(
            (weight_z - expected_z).abs() < 1e-9,
            "recessed weight seats into the bottom floor: {weight_z} vs {expected_z}"
        );
        let openings = bottom.body.openings.as_ref().unwrap();
        assert!(
            openings.iter().any(|opening| {
                (opening.z - expected_z).abs() < 1e-9
                    && (opening.height - expected_recess).abs() < 1e-9
            }),
            "recessed pocket milled into bottom floor: {openings:?}"
        );
    }

    #[test]
    fn oversize_weight_warns_but_still_prepares() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(WeightBaySpec {
                width: 200.0,
                depth: 200.0,
                ..weight_spec("huge", true)
            });
        });
        assert!(has_diagnostic(&assembly, "mechanical:weight-footprint"));
        assert!(body(&assembly, "weight:huge").body.role == Some(BodyRole::Weight));
        assert_prepares(&assembly);
    }

    #[test]
    fn invalid_weight_dimensions_are_skipped() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(WeightBaySpec {
                width: 0.0,
                ..weight_spec("broken", true)
            });
        });
        assert!(has_diagnostic(&assembly, "mechanical:weight-invalid"));
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .all(|body| body.body.id != "weight:broken")
        );
        assert_prepares(&assembly);
    }

    #[test]
    fn weight_fastener_joints_carry_absolute_z_without_pcb_holes() {
        let mut config = configuration("board");
        config.attachments.weights.push(weight_spec("brass", true));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        // Seed the bottom shell the fasteners thread into.
        let mut bottom = plate_case_ir(
            harness.document.revision,
            "bottom",
            "bottom",
            "board",
            Some(harness.datums.bottom_z),
            harness.datums.bottom_thickness,
            harness.contours.clone(),
        );
        bottom.body.role = Some(BodyRole::BottomCase);
        out.bodies.push(bottom);
        compile_attachments(&harness.context(&[]), &mut out);
        let joints: Vec<_> = out
            .joints
            .iter()
            .filter(|joint| joint.kind == JointKind::WeightFastener)
            .collect();
        assert_eq!(joints.len(), 4);
        let expected_pocket_depth = (harness.datums.bottom_thickness - 0.8).clamp(0.4, 3.0);
        for joint in joints {
            assert!(!joint.needs_pcb_hole);
            assert_eq!(joint.receiver_body_id, "bottom");
            assert_eq!(joint.pass_through_body_ids, vec!["weight:brass"]);
            // Seat anchors in the remaining roof above the pocket, not inside removed material.
            assert!(
                (joint.z_from - (harness.datums.bottom_z + expected_pocket_depth)).abs() < 1e-9
            );
            assert_eq!(joint.z_to, harness.datums.floor_z);
            assert!(joint.axis.z > 0.0);
        }
    }

    #[test]
    fn badges_cover_all_sides_with_valid_poses() {
        let (assembly, _) = resolve_with(|config| {
            for (id, side) in [
                ("top", AttachmentSide::Top),
                ("bottom", AttachmentSide::Bottom),
                ("front", AttachmentSide::Front),
                ("rear", AttachmentSide::Rear),
                ("left", AttachmentSide::Left),
                ("right", AttachmentSide::Right),
            ] {
                config.attachments.badges.push(badge_spec(id, side));
            }
        });
        assert_prepares(&assembly);
        for id in ["top", "bottom", "front", "rear", "left", "right"] {
            let badge = body(&assembly, &format!("badge:{id}"));
            assert_eq!(badge.body.role, Some(BodyRole::Badge));
            assert_eq!(badge.body.kind, CaseKind::Plate);
            assert_eq!(badge.body.thickness, 1.0);
            assert!(
                badge.body.pose.validate().is_ok(),
                "{id} pose must be right-handed orthonormal"
            );
        }
        // Flat badges stay in world XY; wall badges carry a rotated frame.
        assert!(body(&assembly, "badge:top").body.pose.is_identity());
        assert!(body(&assembly, "badge:bottom").body.pose.is_identity());
        for id in ["front", "rear", "left", "right"] {
            assert!(
                !body(&assembly, &format!("badge:{id}"))
                    .body
                    .pose
                    .is_identity(),
                "{id} badge pose must be non-identity"
            );
        }
        // The tray housing has no top case, so the top badge sits proud with a
        // warning while the bottom badge recesses into the bottom shell.
        assert!(has_diagnostic(&assembly, "mechanical:badge-no-host"));
        let bottom = body(&assembly, "bottom");
        let bottom_z = bottom.body.z.unwrap();
        assert_eq!(body(&assembly, "badge:bottom").body.z, Some(bottom_z));
        let openings = bottom.body.openings.as_ref().unwrap();
        assert!(
            openings
                .iter()
                .any(|opening| opening.z == bottom_z && opening.height == 1.0),
            "bottom badge pocket: {openings:?}"
        );
    }

    #[test]
    fn wall_badge_poses_face_outward() {
        let mut config = configuration("board");
        config
            .attachments
            .badges
            .push(badge_spec("rear", AttachmentSide::Rear));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        compile_attachments(&harness.context(&[]), &mut out);
        let badge = out
            .bodies
            .iter()
            .find(|body| body.body.id == "badge:rear")
            .expect("rear badge");
        let pose = &badge.body.pose;
        assert!(pose.validate().is_ok());
        // Local +Z (the badge face normal) points out the rear wall (+Y).
        assert_eq!(
            pose.transform_vector(Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0
            }),
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0
            }
        );
        // The badge outer face sits flush with the rear wall face (y = 40).
        let face = pose.transform_point(Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        });
        assert!((face.y - 40.0).abs() < 1e-9);
        assert!((face.x - 40.0).abs() < 1e-9);
    }

    fn daughterboard_spec(preset: DaughterboardPreset) -> DaughterboardSpec {
        DaughterboardSpec {
            id: "db1".into(),
            preset,
            width: 36.0,
            depth: 20.0,
            thickness: 1.6,
            offset: Vec2 { x: 0.0, y: 0.0 },
        }
    }

    #[test]
    fn daughterboard_cuts_bay_with_mounts() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.daughterboard =
                Some(daughterboard_spec(DaughterboardPreset::Custom));
        });
        assert_prepares(&assembly);
        let bottom = body(&assembly, "bottom");
        let floor_z = bottom.body.z.unwrap() + bottom.body.thickness;
        // Standoffs sit intact on the solid bottom floor without a cavity-level pocket
        // deleting them across the same Z span (H1).
        let openings = bottom.body.openings.as_deref().unwrap_or(&[]);
        assert!(
            !openings
                .iter()
                .any(|opening| (opening.z - floor_z).abs() < 1e-9 && opening.height == 1.6),
            "daughterboard cavity pocket must not delete standoffs: {openings:?}"
        );
        let mounts: Vec<_> = bottom
            .body
            .mounts
            .as_ref()
            .unwrap()
            .iter()
            .filter(|mount| mount.id.starts_with("daughterboard-mount:db1:"))
            .collect();
        assert_eq!(mounts.len(), 4);
        assert!(mounts.iter().all(|mount| mount.kind == MountKind::Boss));
        assert!(
            assembly
                .pcb_mount_requirements
                .iter()
                .all(|requirement| { !requirement.id.starts_with("daughterboard-mount:") }),
            "daughterboard mounts need no PCB holes"
        );
    }

    #[test]
    fn two_piece_with_lip_and_integrated_plate_compose_cleanly_with_attachments() {
        for architecture in [
            EnclosureArchitecture::TwoPiece {
                spec: TwoPieceSpec {
                    bezel_top_height: 8.0,
                    bezel_margin: 3.0,
                    parting_seam_z: Some(3.5),
                    lip: Some(AlignmentLipSpec {
                        width: 1.0,
                        height: 1.2,
                        radial_clearance: 0.15,
                        vertical_clearance: 0.15,
                    }),
                    blocker: None,
                },
            },
            EnclosureArchitecture::IntegratedPlate {
                two_piece: TwoPieceSpec {
                    bezel_top_height: 8.0,
                    bezel_margin: 3.0,
                    parting_seam_z: Some(3.5),
                    lip: None,
                    blocker: None,
                },
            },
        ] {
            let (assembly, _) = resolve_with(|config| {
                config.architecture = Some(architecture);
                config.bottom_thickness = 3.0;
                config.attachments.weights.push(WeightBaySpec {
                    thickness: 1.5,
                    ..weight_spec("brass", true)
                });
                config.attachments.daughterboard =
                    Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
            });
            assert_prepares(&assembly);
            assert!(
                !assembly
                    .diagnostics
                    .iter()
                    .any(|f| f.id == "mechanical:weight-footprint"),
                "ops shells must keep footprint contours so weights do not falsely warn: {:?}",
                assembly.diagnostics
            );
            let bottom = body(&assembly, "bottom");
            assert!(
                !bottom.contours.is_empty(),
                "ops shell keeps footprint contours"
            );
            assert!(!bottom.body.ops.is_empty(), "lowered to BodyOp ops");
            assert!(bottom.body.ops.iter().any(|op| matches!(
                op,
                BodyOp::SubtractPrism {
                    semantic: Some(FeatureSemantic::WeightPocket),
                    ..
                }
            )));
            let db_bosses = bottom
                .body
                .ops
                .iter()
                .filter(|op| {
                    matches!(op, BodyOp::UnionCylinder { id, .. } if id.starts_with("boss:daughterboard-mount:"))
                })
                .count();
            assert_eq!(db_bosses, 4);
            let has_port = assembly.case.bodies.iter().any(|b| {
                b.body.ops.iter().any(|op| {
                    matches!(
                        op,
                        BodyOp::SubtractPrism {
                            semantic: Some(FeatureSemantic::PortCutout),
                            ..
                        }
                    )
                })
            });
            assert!(
                has_port,
                "daughterboard USB-C corridor must be cut into ops shells"
            );
        }
    }

    #[test]
    fn daughterboard_mounts_follow_preset_spacing() {
        for (preset, width, depth, expected) in [
            (DaughterboardPreset::UnifiedC3, 36.0, 20.0, (24.0, 12.0)),
            (DaughterboardPreset::UnifiedS1, 20.0, 10.0, (20.0, 10.0)),
            (DaughterboardPreset::Custom, 30.0, 18.0, (24.0, 12.0)),
        ] {
            let mut config = configuration("board");
            config.attachments.daughterboard = Some(DaughterboardSpec {
                width,
                depth,
                ..daughterboard_spec(preset)
            });
            let harness = Harness::new(config);
            let mut out = CompiledEnclosure::default();
            compile_attachments(&harness.context(&[]), &mut out);
            let mut joints: Vec<_> = out
                .joints
                .iter()
                .filter(|joint| joint.kind == JointKind::DaughterboardMount)
                .collect();
            assert_eq!(joints.len(), 4, "{preset:?} emits four standoffs");
            joints.sort_by(|a, b| a.at.x.total_cmp(&b.at.x).then(a.at.y.total_cmp(&b.at.y)));
            let (span_x, span_y) = expected;
            assert!((joints[3].at.x - joints[0].at.x - span_x).abs() < 1e-9);
            assert!((joints[3].at.y - joints[0].at.y - span_y).abs() < 1e-9);
            for joint in joints {
                assert!(!joint.needs_pcb_hole);
                assert_eq!(joint.z_from, harness.datums.floor_z);
                assert_eq!(joint.z_to, harness.datums.floor_z + 1.6);
            }
        }
    }

    #[test]
    fn daughterboard_emits_a_rear_usb_c_corridor() {
        let mut config = configuration("board");
        config.attachments.daughterboard = Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        compile_attachments(&harness.context(&[]), &mut out);
        assert_eq!(out.extra_ports.len(), 1);
        let port = &out.extra_ports[0];
        assert_eq!(port.part_id, "db1:usb-c");
        // Bay center (40, 20), rear edge y = 30; the corridor runs from just
        // inside the bay through the rear wall face (y = 40).
        assert_eq!(port.opening.points.len(), 4);
        let (lo, hi) = crate::geometry2d::points_bounds(&port.opening.points);
        assert!(lo.y < 30.0);
        assert!(hi.y > 40.0);
        assert!((hi.x - lo.x - (12.0 + 2.0 * 0.2)).abs() < 1e-9);
        assert!((lo.x + hi.x - 80.0).abs() < 1e-9);
        let floor_z = harness.datums.floor_z;
        assert!((port.opening.z - (floor_z + 1.6 - 0.2)).abs() < 1e-9);
        assert!((port.opening.height - (6.5 + 2.0 * 0.2)).abs() < 1e-9);
    }

    fn port_insert_spec(id: &str, port_id: &str) -> PortInsertSpec {
        PortInsertSpec {
            id: id.into(),
            port_id: port_id.into(),
            width: 14.0,
            height: 4.5,
            depth: 3.0,
        }
    }

    #[test]
    fn port_insert_without_a_seam_warns_and_omits_the_shell() {
        let (assembly, _) = resolve_with(|config| {
            config
                .attachments
                .port_inserts
                .push(port_insert_spec("usb-insert", "mcu"));
        });
        assert!(has_diagnostic(
            &assembly,
            "mechanical:port-insert-single-body"
        ));
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .all(|body| body.body.effective_role() != BodyRole::PortInsert),
            "no unsettled shell without a seam"
        );
        assert_prepares(&assembly);
    }

    /// Walled two-body housing sharing the harness frame contours.
    fn two_body_seed(revision: u64, contours: Vec<Contour>) -> Vec<CaseIR> {
        vec![
            walled_seed(
                revision,
                "bottom",
                BodyRole::BottomCase,
                -10.0,
                8.0,
                &contours,
            ),
            walled_seed(revision, "top-case", BodyRole::TopCase, 0.0, 6.0, &contours),
        ]
    }

    fn walled_seed(
        revision: u64,
        id: &str,
        role: BodyRole,
        z: f64,
        wall_height: f64,
        contours: &[Contour],
    ) -> CaseIR {
        CaseIR {
            revision,
            body: CaseBody {
                id: id.into(),
                name: id.into(),
                role: Some(role),
                z: Some(z),
                wall_height: Some(wall_height),
                wall_thickness: Some(2.0),
                thickness: 2.0,
                clearance: 0.0,
                kind: CaseKind::Tray,
                board_id: "board".into(),
                ..CaseBody::default()
            },
            contours: contours.to_vec(),
        }
    }

    #[test]
    fn port_insert_settles_across_a_straddled_seam() {
        let mut config = configuration("board");
        config
            .attachments
            .port_inserts
            .push(port_insert_spec("usb-insert", "mcu"));
        let harness = Harness::new(config);
        // Port corridor through the shared wall (y = 40) spanning z = [-6, 2]:
        // bottom covers [-10, 0], top-case covers [0, 8].
        let automatic = vec![AutoPort {
            part_id: "mcu".into(),
            max_reach: 24.0,
            corner_radius: 0.0,
            opening: CaseOpening {
                points: vec![
                    Vec2 { x: 35.0, y: 20.0 },
                    Vec2 { x: 35.0, y: 40.05 },
                    Vec2 { x: 45.0, y: 40.05 },
                    Vec2 { x: 45.0, y: 20.0 },
                ],
                z: -6.0,
                height: 8.0,
            },
        }];
        let mut out = CompiledEnclosure {
            bodies: two_body_seed(harness.document.revision, harness.contours.clone()),
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&automatic), &mut out);
        let shell = out
            .bodies
            .iter()
            .find(|body| body.body.id == "usb-insert")
            .expect("pre-allocated insert shell");
        assert_eq!(shell.body.role, Some(BodyRole::PortInsert));
        assert!(shell.contours.is_empty());

        let mut findings = Vec::new();
        super::super::super::ports::fit_openings(
            &mut out.bodies,
            &automatic,
            &harness.config.attachments.port_inserts,
            false,
            &mut findings,
        );
        assert!(findings.is_empty(), "{findings:?}");
        let shell = out
            .bodies
            .iter()
            .find(|body| body.body.id == "usb-insert")
            .expect("settled insert shell");
        assert_eq!(shell.contours.len(), 1);
        assert_eq!(shell.contours[0].points.len(), 4);
        assert!(shell.body.z.is_some());
        assert_eq!(shell.body.thickness, 4.5);
        assert!(
            crate::case::prepare(&CaseAssemblyIR {
                revision: harness.document.revision,
                bodies: out.bodies.clone(),
            })
            .is_ok(),
            "settled inserts prepare cleanly"
        );
    }

    #[test]
    fn port_insert_for_an_unknown_port_warns() {
        let mut config = configuration("board");
        config
            .attachments
            .port_inserts
            .push(port_insert_spec("usb-insert", "ghost"));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure {
            bodies: two_body_seed(harness.document.revision, harness.contours.clone()),
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&[]), &mut out);
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(out.diagnostics[0].id, "mechanical:port-insert-unknown-port");
        assert!(out.bodies.iter().all(|body| body.body.id != "usb-insert"));
    }

    #[test]
    fn daughterboard_usb_c_port_accepts_a_matching_insert() {
        let mut config = configuration("board");
        config.attachments.daughterboard = Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
        config
            .attachments
            .port_inserts
            .push(port_insert_spec("db-insert", "db1:usb-c"));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure {
            bodies: two_body_seed(harness.document.revision, harness.contours.clone()),
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&[]), &mut out);
        assert_eq!(out.extra_ports.len(), 1);
        assert!(
            out.bodies.iter().any(|body| body.body.id == "db-insert"),
            "insert shell allocated for the daughterboard corridor: {:?}",
            out.diagnostics
        );
    }

    fn side_panel_spec(id: &str, side: AttachmentSide) -> SidePanelSpec {
        SidePanelSpec {
            id: id.into(),
            name: format!("{id} panel"),
            side,
            thickness: 1.5,
            inset: 2.0,
        }
    }

    #[test]
    fn side_panels_mount_every_side_with_valid_poses() {
        let (assembly, _) = resolve_with(|config| {
            for (id, side) in [
                ("rear", AttachmentSide::Rear),
                ("front", AttachmentSide::Front),
                ("left", AttachmentSide::Left),
                ("right", AttachmentSide::Right),
            ] {
                config
                    .attachments
                    .side_panels
                    .push(side_panel_spec(id, side));
            }
        });
        assert_prepares(&assembly);
        for id in ["rear", "front", "left", "right"] {
            let panel = body(&assembly, &format!("side-panel:{id}"));
            assert_eq!(panel.body.role, Some(BodyRole::SidePanel));
            assert_eq!(panel.body.kind, CaseKind::Plate);
            assert_eq!(panel.body.thickness, 1.5);
            assert!(
                panel.body.pose.validate().is_ok(),
                "{id} pose must be right-handed orthonormal"
            );
            assert!(
                !panel.body.pose.is_identity(),
                "{id} panel pose must be non-identity"
            );
            // Local `[0..length] x [0..height]` construction frame.
            let (lo, hi) = crate::geometry2d::points_bounds(&panel.contours[0].points);
            assert_eq!((lo.x, lo.y), (0.0, 0.0));
            assert!(hi.x > 0.0 && hi.y > 0.0);
        }
    }

    #[test]
    fn side_panel_poses_land_on_their_walls() {
        let mut config = configuration("board");
        config
            .attachments
            .side_panels
            .push(side_panel_spec("rear", AttachmentSide::Rear));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        compile_attachments(&harness.context(&[]), &mut out);
        let panel = out
            .bodies
            .iter()
            .find(|body| body.body.id == "side-panel:rear")
            .expect("rear panel");
        let pose = &panel.body.pose;
        assert!(pose.validate().is_ok());
        // Local origin lands on the rear wall face (y = 40); local +Z exits.
        assert!((pose.origin.y - 40.0).abs() < 1e-9);
        assert_eq!(
            pose.transform_vector(Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0
            }),
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0
            }
        );
        // The far local corner maps back inside the enclosure footprint.
        let (lo, hi) = crate::geometry2d::points_bounds(&panel.contours[0].points);
        let far = pose.transform_point(Vec3 {
            x: hi.x,
            y: hi.y,
            z: 0.0,
        });
        assert!((far.x - 2.0).abs() < 1e-9);
        assert!((far.y - 40.0).abs() < 1e-9);
        assert!(far.z > harness.datums.bottom_z);
        let _ = lo;
    }

    #[test]
    fn invalid_specs_are_skipped_with_warnings() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.badges.push(BadgeSpec {
                width: 0.0,
                ..badge_spec("broken", AttachmentSide::Top)
            });
            config.attachments.daughterboard = Some(DaughterboardSpec {
                depth: f64::NAN,
                ..daughterboard_spec(DaughterboardPreset::Custom)
            });
            config.attachments.side_panels.push(SidePanelSpec {
                thickness: -1.0,
                ..side_panel_spec("broken", AttachmentSide::Rear)
            });
        });
        assert!(has_diagnostic(&assembly, "mechanical:badge-invalid"));
        assert!(has_diagnostic(
            &assembly,
            "mechanical:daughterboard-invalid"
        ));
        assert!(has_diagnostic(&assembly, "mechanical:side-panel-invalid"));
        assert_prepares(&assembly);
    }
}
