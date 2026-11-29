//! Exterior housing sculpting compiler: typing-angle wedges, flush angled
//! underside weights, exterior top/bottom chamfers, front cherry lips, and
//! horizontal side-panel fastener cross-bores (Wave 6B).
use super::super::plate_case_ir;
use super::CompileContext;
use crate::case::{offset_polygon, prepare};
use crate::geometry2d::contour_bounds;
use crate::model::*;
use std::f64::consts::FRAC_1_SQRT_2;

/// Cross-bore pilot radius (M2.2 clearance) shared by every side-panel fastener.
const CROSS_BORE_RADIUS: f64 = 1.1;

pub(in crate::mechanical) fn compile_sculpting(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
) {
    let profile = &ctx.config.exterior_profile;
    if profile.is_default() && ctx.config.attachments.side_panels.is_empty() {
        return;
    }
    let wedge = apply_typing_wedge(ctx, bodies, diagnostics);
    apply_exterior_chamfers(ctx, bodies, wedge.as_ref(), diagnostics);
    if let Some(lip) = &ctx.config.exterior_profile.cherry_lip {
        apply_cherry_lip(bodies, lip, diagnostics);
    }
    if !ctx.config.attachments.side_panels.is_empty() {
        apply_side_panel_cross_bores(ctx, bodies, diagnostics);
    }
}

/// Sloped underside plane left by the typing wedge:
/// `z = z_front - (y - y_front) * tan`.
struct SlopedBottom {
    z_front: f64,
    y_front: f64,
    tan: f64,
}

impl SlopedBottom {
    fn height_at(&self, y: f64) -> f64 {
        self.z_front - (y - self.y_front) * self.tan
    }
}

fn push_warning(diagnostics: &mut Vec<Finding>, code: &str, message: String, targets: Vec<String>) {
    diagnostics.push(Finding {
        id: format!("mechanical:{code}"),
        severity: Severity::Warning,
        scope: Scope::Case,
        message,
        target_ids: targets,
    });
}

fn push_lower_warning(shell: &CaseIR, diagnostics: &mut Vec<Finding>) {
    push_warning(
        diagnostics,
        "sculpting-lower",
        format!(
            "Case body '{}' keeps its legacy shell; the requested exterior sculpting was skipped.",
            shell.body.id
        ),
        vec![shell.body.id.clone()],
    );
}

fn shell_index(bodies: &[CaseIR], role: BodyRole) -> Option<usize> {
    bodies
        .iter()
        .position(|shell| shell.body.effective_role() == role)
}

fn op_id(op: &BodyOp) -> &str {
    match op {
        BodyOp::Extrude { id, .. }
        | BodyOp::UnionPrism { id, .. }
        | BodyOp::SubtractPrism { id, .. }
        | BodyOp::UnionCylinder { id, .. }
        | BodyOp::SubtractCylinder { id, .. }
        | BodyOp::SubtractCone { id, .. }
        | BodyOp::StepRabbet { id, .. }
        | BodyOp::ClipPlane { id, .. }
        | BodyOp::CrossBore { id, .. } => id,
    }
}

fn unique_op_id(body: &CaseBody, base: &str) -> String {
    if !body.ops.iter().any(|op| op_id(op) == base) {
        return base.to_string();
    }
    let mut counter = 2;
    loop {
        let candidate = format!("{base}:{counter}");
        if !body.ops.iter().any(|op| op_id(op) == candidate) {
            return candidate;
        }
        counter += 1;
    }
}

/// Lower a legacy housing shell (`BottomCase` / `TopCase`) into self-consistent
/// `BodyOp`s so sculpting clips and bores compose without mixing legacy
/// `mounts` / `features` / `openings` (rejected by `case::prepare`).
/// `shell.contours` and the scalar `z` / `thickness` / wall fields stay intact
/// so preparation still populates `regions` for DFM and module occupancy.
fn ensure_ops_shell(shell: &mut CaseIR) -> Result<(), String> {
    if !shell.body.ops.is_empty() {
        return Ok(());
    }
    if shell.body.gasket.is_some() || shell.body.pcb_source.is_some() {
        return Err(format!(
            "Case body '{}' keeps its legacy shell while sculpting is active.",
            shell.body.id
        ));
    }
    let thickness = shell.body.thickness;
    let base = shell.body.z.unwrap_or(0.0);
    if !thickness.is_finite() || thickness <= 0.0 || !base.is_finite() {
        return Err(format!(
            "Case body '{}' has no finite positive shell stock to sculpt.",
            shell.body.id
        ));
    }
    let floor_top = base + thickness;
    let wall_height = match shell.body.kind {
        CaseKind::Plate => 0.0,
        _ => shell.body.wall_height.unwrap_or(0.0),
    };
    let wall_height = if wall_height.is_finite() && wall_height > 0.0 {
        wall_height
    } else {
        0.0
    };
    let mut ops = stock_extrusions(shell, base, floor_top, floor_top + wall_height)?;
    let drill_top = floor_top + wall_height;
    for mount in shell.body.mounts.take().into_iter().flatten() {
        let mut hole_top = drill_top;
        if let (Some(diameter), Some(height)) = (mount.boss_diameter, mount.height) {
            hole_top = hole_top.max(floor_top + height);
            ops.push(BodyOp::UnionCylinder {
                id: format!("boss:{}", mount.id),
                at: mount.at,
                radius: diameter / 2.0,
                z_min: floor_top,
                z_max: floor_top + height,
                semantic: None,
            });
        }
        ops.push(BodyOp::SubtractCylinder {
            id: format!("hole:{}", mount.id),
            at: mount.at,
            radius: mount.hole_diameter / 2.0,
            z_min: base,
            z_max: hole_top,
            semantic: None,
        });
    }
    for feature in shell.body.features.take().into_iter().flatten() {
        match feature {
            CaseFeature::RoundSeat {
                id,
                at,
                z,
                height,
                diameter,
            } => ops.push(BodyOp::SubtractCylinder {
                semantic: shell.body.feature_semantics.remove(&id),
                id: format!("{id}:{}", ops.len()),
                at,
                radius: diameter / 2.0,
                z_min: z,
                z_max: z + height,
            }),
            CaseFeature::ConicalSeat {
                id,
                at,
                z,
                height,
                diameter,
                end_diameter,
            } => {
                // `diameter` is the bore at `z`, `end_diameter` at `z + height`.
                let semantic = shell.body.feature_semantics.remove(&id);
                let op_id = format!("{id}:{}", ops.len());
                if diameter == end_diameter {
                    ops.push(BodyOp::SubtractCylinder {
                        id: op_id,
                        at,
                        radius: diameter / 2.0,
                        z_min: z,
                        z_max: z + height,
                        semantic,
                    });
                } else {
                    ops.push(BodyOp::SubtractCone {
                        id: op_id,
                        at,
                        r_bottom: diameter / 2.0,
                        r_top: end_diameter / 2.0,
                        z_min: z,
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
            } => ops.push(BodyOp::UnionPrism {
                semantic: shell.body.feature_semantics.remove(&id),
                id: format!("{id}:{}", ops.len()),
                ring: ExactRing::from_polygon(&points),
                z_min: z,
                z_max: z + height,
                allow_exterior: false,
            }),
        }
    }
    for (index, opening) in shell.body.openings.take().into_iter().flatten().enumerate() {
        let key = format!("opening:{index}");
        ops.push(BodyOp::SubtractPrism {
            semantic: shell.body.feature_semantics.remove(&key),
            id: format!("{key}:{}", ops.len()),
            ring: ExactRing::from_polygon(&opening.points),
            z_min: opening.z,
            z_max: opening.z + opening.height,
        });
    }
    shell.body.allow_multi_shell = shell
        .contours
        .iter()
        .filter(|ring| !ring.hole)
        .nth(1)
        .is_some();
    shell.body.ops = ops;
    Ok(())
}

/// Floor-slab + wall-band stock for a legacy shell, grouped into prepared
/// regions so multi-outline housings lower to one `Extrude` per region.
fn stock_extrusions(
    shell: &CaseIR,
    base: f64,
    floor_top: f64,
    top: f64,
) -> Result<Vec<BodyOp>, String> {
    let template = plate_case_ir(
        shell.revision,
        format!("{}-stock", shell.body.id),
        format!("{} stock", shell.body.id),
        shell.body.board_id.clone(),
        Some(base),
        floor_top - base,
        shell.contours.clone(),
    );
    let prepared = prepare(&CaseAssemblyIR {
        revision: shell.revision,
        bodies: vec![template],
    })?;
    let mut ops = Vec::new();
    for (i, region) in prepared
        .bodies
        .into_iter()
        .flat_map(|body| body.regions)
        .enumerate()
    {
        ops.push(BodyOp::Extrude {
            id: format!("sculpt:floor:{i}"),
            outer: ExactRing::from_polygon(&region.outer),
            holes: region
                .holes
                .iter()
                .map(|hole| ExactRing::from_polygon(hole))
                .collect(),
            z_min: base,
            z_max: floor_top,
            semantic: None,
        });
        if top > floor_top {
            let wall = shell.body.wall_thickness.unwrap_or(0.0);
            if !wall.is_finite() || wall <= 0.0 {
                return Err(format!(
                    "Case body '{}' has no wall thickness for its sculpted wall band.",
                    shell.body.id
                ));
            }
            let mut inner: Vec<ExactRing> = offset_polygon(&region.outer, -wall, &shell.body.id)?
                .iter()
                .map(|ring| ExactRing::from_polygon(ring))
                .collect();
            inner.extend(
                region
                    .holes
                    .iter()
                    .map(|hole| ExactRing::from_polygon(hole)),
            );
            ops.push(BodyOp::Extrude {
                id: format!("sculpt:wall:{i}"),
                outer: ExactRing::from_polygon(&region.outer),
                holes: inner,
                z_min: floor_top,
                z_max: top,
                semantic: None,
            });
        }
    }
    Ok(ops)
}

/// Cut the typing-angle wedge into `BottomCase`, keeping `pcb_top = 0`
/// axis-aligned: the PCB, switches, and plate stay put while the underside
/// plane drops toward the rear so the board tilts toward the user on the desk.
/// Returns the sloped underside plane when the wedge was cut.
fn apply_typing_wedge(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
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
    if ensure_ops_shell(&mut bodies[index]).is_err() {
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
        let enclosure_top = ctx.datums.enclosure_top(ctx.config.architecture.as_ref());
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
    let sloped = SlopedBottom {
        z_front,
        y_front: lo.y,
        tan: theta.tan(),
    };
    let z_rear = sloped.height_at(hi.y);
    // Drop the base stock below the rear wedge corner so the clip keeps a solid.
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
        for op in bodies[index].body.ops.iter_mut() {
            if let BodyOp::Extrude { z_min, .. } = op
                && (*z_min - stock_min).abs() < 1e-6
            {
                *z_min = extended;
            }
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
        y: -theta.sin(),
        z: -theta.cos(),
    };
    let id = unique_op_id(body, "typing-wedge");
    body.ops.push(BodyOp::ClipPlane {
        id,
        origin,
        normal,
        semantic: Some(FeatureSemantic::TypingWedge),
    });
    // Seat exposed underside weights flush on the sloped plane: rotate the
    // local frame by `-theta` about X so local `+Z` aligns with the plane
    // normal `(0, sin(theta), cos(theta))`, with the weight's bottom-face
    // center landing on the plane at its unrotated XY.
    let (sin, cos) = theta.sin_cos();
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
        let z_local = weight.body.z.unwrap_or(0.0);
        let pose = Pose3 {
            origin: Vec3 {
                x: 0.0,
                y: center_y * (1.0 - cos) - z_local * sin,
                z: sloped.height_at(center_y) + center_y * sin - z_local * cos,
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

fn apply_exterior_chamfers(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    wedge: Option<&SlopedBottom>,
    diagnostics: &mut Vec<Finding>,
) {
    let profile = &ctx.config.exterior_profile;
    if profile.top_chamfer_mm.is_finite() && profile.top_chamfer_mm > 0.0 {
        let target = shell_index(bodies, BodyRole::TopCase)
            .or_else(|| shell_index(bodies, BodyRole::BottomCase));
        if let Some(index) = target {
            chamfer_shell_top(ctx, &mut bodies[index], profile.top_chamfer_mm, diagnostics);
        }
    }
    if profile.bottom_chamfer_mm.is_finite()
        && profile.bottom_chamfer_mm > 0.0
        && let Some(index) = shell_index(bodies, BodyRole::BottomCase)
    {
        chamfer_shell_bottom(
            ctx,
            &mut bodies[index],
            profile.bottom_chamfer_mm,
            wedge,
            diagnostics,
        );
    }
}

/// Clamp a chamfer so it can neither pierce the wall nor consume the shell.
fn clamp_chamfer(
    ctx: &CompileContext<'_>,
    shell: &CaseIR,
    requested: f64,
    edge: &str,
    diagnostics: &mut Vec<Finding>,
) -> Option<f64> {
    let wall = shell
        .body
        .wall_thickness
        .unwrap_or(ctx.config.wall_thickness);
    let height = shell.body.thickness + shell.body.wall_height.unwrap_or(0.0);
    let limit = (wall * 0.6).min(height * 0.45);
    if !limit.is_finite() || limit <= 0.0 {
        return None;
    }
    let clamped = requested.min(limit);
    if clamped < requested {
        push_warning(
            diagnostics,
            "exterior-chamfer-clamp",
            format!(
                "{edge} chamfer {requested:.2} mm was clamped to {clamped:.2} mm to preserve the shell walls."
            ),
            vec![shell.body.id.clone()],
        );
    }
    Some(clamped)
}

fn chamfer_shell_top(
    ctx: &CompileContext<'_>,
    shell: &mut CaseIR,
    requested: f64,
    diagnostics: &mut Vec<Finding>,
) {
    let Some(size) = clamp_chamfer(ctx, shell, requested, "Top", diagnostics) else {
        return;
    };
    if ensure_ops_shell(shell).is_err() {
        push_lower_warning(shell, diagnostics);
        return;
    }
    let (lo, hi) = contour_bounds(&shell.contours);
    if hi.x <= lo.x || hi.y <= lo.y {
        return;
    }
    let top_z =
        shell.body.z.unwrap_or(0.0) + shell.body.thickness + shell.body.wall_height.unwrap_or(0.0);
    let cx = (lo.x + hi.x) / 2.0;
    let cy = (lo.y + hi.y) / 2.0;
    let h = FRAC_1_SQRT_2;
    let body = &mut shell.body;
    for (edge, origin, normal) in [
        (
            "front",
            Vec3 {
                x: cx,
                y: lo.y + size,
                z: top_z,
            },
            Vec3 {
                x: 0.0,
                y: -h,
                z: h,
            },
        ),
        (
            "rear",
            Vec3 {
                x: cx,
                y: hi.y - size,
                z: top_z,
            },
            Vec3 { x: 0.0, y: h, z: h },
        ),
        (
            "left",
            Vec3 {
                x: lo.x + size,
                y: cy,
                z: top_z,
            },
            Vec3 {
                x: -h,
                y: 0.0,
                z: h,
            },
        ),
        (
            "right",
            Vec3 {
                x: hi.x - size,
                y: cy,
                z: top_z,
            },
            Vec3 { x: h, y: 0.0, z: h },
        ),
    ] {
        let id = unique_op_id(body, &format!("chamfer:top:{edge}"));
        body.ops.push(BodyOp::ClipPlane {
            id,
            origin,
            normal,
            semantic: Some(FeatureSemantic::ExteriorChamfer),
        });
    }
}

fn chamfer_shell_bottom(
    ctx: &CompileContext<'_>,
    shell: &mut CaseIR,
    requested: f64,
    wedge: Option<&SlopedBottom>,
    diagnostics: &mut Vec<Finding>,
) {
    let Some(size) = clamp_chamfer(ctx, shell, requested, "Bottom", diagnostics) else {
        return;
    };
    if ensure_ops_shell(shell).is_err() {
        push_lower_warning(shell, diagnostics);
        return;
    }
    let (lo, hi) = contour_bounds(&shell.contours);
    if hi.x <= lo.x || hi.y <= lo.y {
        return;
    }
    let base = shell.body.z.unwrap_or(0.0);
    let cx = (lo.x + hi.x) / 2.0;
    let cy = (lo.y + hi.y) / 2.0;
    let h = FRAC_1_SQRT_2;
    // A typing wedge already slopes the front/rear underside, so sloped shells
    // keep only the left/right chamfers, centered on the mid-span plane height.
    let mid_z = wedge.map_or(base, |sloped| sloped.height_at(cy));
    let mut planes = vec![
        (
            "left",
            Vec3 {
                x: lo.x + size,
                y: cy,
                z: mid_z,
            },
            Vec3 {
                x: -h,
                y: 0.0,
                z: -h,
            },
        ),
        (
            "right",
            Vec3 {
                x: hi.x - size,
                y: cy,
                z: mid_z,
            },
            Vec3 {
                x: h,
                y: 0.0,
                z: -h,
            },
        ),
    ];
    if wedge.is_none() {
        planes.push((
            "front",
            Vec3 {
                x: cx,
                y: lo.y + size,
                z: base,
            },
            Vec3 {
                x: 0.0,
                y: -h,
                z: -h,
            },
        ));
        planes.push((
            "rear",
            Vec3 {
                x: cx,
                y: hi.y - size,
                z: base,
            },
            Vec3 {
                x: 0.0,
                y: h,
                z: -h,
            },
        ));
    }
    let body = &mut shell.body;
    for (edge, origin, normal) in planes {
        let id = unique_op_id(body, &format!("chamfer:bottom:{edge}"));
        body.ops.push(BodyOp::ClipPlane {
            id,
            origin,
            normal,
            semantic: Some(FeatureSemantic::ExteriorChamfer),
        });
    }
}

/// Cut the oblique front top-bezel lip across the front edge of `TopCase`
/// (or the single-body `BottomCase`).
fn apply_cherry_lip(bodies: &mut [CaseIR], lip: &CherryLipSpec, diagnostics: &mut Vec<Finding>) {
    if !(lip.height_mm.is_finite()
        && lip.height_mm > 0.0
        && lip.depth_mm.is_finite()
        && lip.depth_mm > 0.0
        && lip.angle_deg.is_finite()
        && lip.angle_deg > 0.0
        && lip.angle_deg < 90.0)
    {
        return;
    }
    let target = shell_index(bodies, BodyRole::TopCase)
        .or_else(|| shell_index(bodies, BodyRole::BottomCase));
    let Some(index) = target else {
        return;
    };
    let shell = &mut bodies[index];
    if ensure_ops_shell(shell).is_err() {
        push_lower_warning(shell, diagnostics);
        return;
    }
    let (lo, hi) = contour_bounds(&shell.contours);
    if hi.x <= lo.x || hi.y <= lo.y {
        return;
    }
    let angle = lip.angle_deg.to_radians();
    let top_z =
        shell.body.z.unwrap_or(0.0) + shell.body.thickness + shell.body.wall_height.unwrap_or(0.0);
    let origin = Vec3 {
        x: (lo.x + hi.x) / 2.0,
        y: lo.y + lip.depth_mm,
        z: top_z,
    };
    let normal = Vec3 {
        x: 0.0,
        y: -angle.sin(),
        z: angle.cos(),
    };
    let body = &mut shell.body;
    let id = unique_op_id(body, "cherry-lip");
    body.ops.push(BodyOp::ClipPlane {
        id,
        origin,
        normal,
        semantic: Some(FeatureSemantic::ExteriorChamfer),
    });
}

/// Drill two horizontal fastener cross-bores per side panel into the host
/// housing shell spanning the panel's mid-height.
fn apply_side_panel_cross_bores(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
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
        if ensure_ops_shell(shell).is_err() {
            push_lower_warning(shell, diagnostics);
            continue;
        }
        let (lo, hi) = contour_bounds(&shell.contours);
        if hi.x <= lo.x || hi.y <= lo.y {
            continue;
        }
        let z0 = shell.body.z.unwrap_or(0.0);
        let floor_top = z0 + shell.body.thickness;
        let wall_height = if shell.body.kind == CaseKind::Plate {
            0.0
        } else {
            shell.body.wall_height.unwrap_or(0.0)
        };
        let zc = if wall_height > 0.0 {
            floor_top + wall_height / 2.0
        } else {
            (z0 + floor_top) / 2.0
        };
        let inset = if spec.inset.is_finite() && spec.inset >= 0.0 {
            spec.inset
        } else {
            0.0
        };
        let (face, span_lo, span_hi) = if horizontal {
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
        let (span_lo, span_hi) = if span_hi > span_lo {
            (span_lo, span_hi)
        } else if horizontal {
            (lo.x, hi.x)
        } else {
            (lo.y, hi.y)
        };
        let wall = shell
            .body
            .wall_thickness
            .unwrap_or(ctx.config.wall_thickness);
        let depth = if wall.is_finite() && wall > 0.0 {
            wall.clamp(1.5, 4.0)
        } else {
            2.0
        };
        let body = &mut shell.body;
        for (k, fraction) in [0.25, 0.75].into_iter().enumerate() {
            let along = span_lo + (span_hi - span_lo) * fraction;
            let origin = if horizontal {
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
            };
            let id = unique_op_id(body, &format!("crossbore:{}:{k}", spec.id));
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
    use super::*;
    use crate::mechanical::resolve;
    use crate::test_support::{configuration, rectangle, switch_document};

    fn pcb() -> Vec<Contour> {
        vec![rectangle(0.0, 0.0, 60.0, 40.0)]
    }

    fn tray_doc(profile: ExteriorProfileSpec, panels: Vec<SidePanelSpec>) -> ProjectDoc {
        let mut doc = switch_document(vec![], vec![]);
        let mut config = configuration("board");
        config.exterior_profile = profile;
        config.attachments.side_panels = panels;
        doc.mechanical = Some(config);
        doc
    }

    fn two_piece_doc(profile: ExteriorProfileSpec) -> ProjectDoc {
        let mut doc = switch_document(vec![], vec![]);
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 4.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        });
        config.exterior_profile = profile;
        doc.mechanical = Some(config);
        doc
    }

    fn body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|shell| shell.body.id == id)
            .unwrap()
    }

    fn clip_plane<'a>(
        shell: &'a CaseIR,
        id: &str,
    ) -> (&'a Vec3, &'a Vec3, &'a Option<FeatureSemantic>) {
        shell
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::ClipPlane {
                    id: op_id,
                    origin,
                    normal,
                    semantic,
                } if op_id == id => Some((origin, normal, semantic)),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn default_profile_leaves_every_body_untouched() {
        let doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        for shell in &assembly.case.bodies {
            assert!(
                shell.body.ops.is_empty(),
                "{} carries sculpting ops",
                shell.body.id
            );
        }
        assert!(
            assembly.diagnostics.iter().all(|finding| {
                !finding.id.starts_with("mechanical:typing-wedge")
                    && !finding.id.starts_with("mechanical:exterior-chamfer")
                    && !finding.id.starts_with("mechanical:sculpting-")
            }),
            "{:?}",
            assembly.diagnostics
        );
    }

    #[test]
    fn typing_wedge_slopes_down_toward_the_rear() {
        let doc = tray_doc(
            ExteriorProfileSpec {
                typing_angle_deg: 6.0,
                ..ExteriorProfileSpec::default()
            },
            vec![],
        );
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        assert!(!bottom.body.ops.is_empty());
        // Contours stay intact so preparation still populates DFM regions.
        assert!(!bottom.contours.is_empty());
        assert!(
            bottom.body.mounts.is_none()
                && bottom.body.features.is_none()
                && bottom.body.openings.is_none(),
            "lowered shells keep zero mixed legacy fields"
        );
        let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
        assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
        let theta = 6.0f64.to_radians();
        assert!((normal.x - 0.0).abs() < 1e-9, "normal = {normal:?}");
        assert!((normal.y + theta.sin()).abs() < 1e-9, "normal = {normal:?}");
        assert!((normal.z + theta.cos()).abs() < 1e-9, "normal = {normal:?}");
        // Sign check: a kept point on the rear plane scores `<= 0` while a
        // point below the front plane (removed wedge) scores `> 0`.
        let (lo, hi) = contour_bounds(&bottom.contours);
        let dot = |p: Vec3| {
            (p.x - origin.x) * normal.x + (p.y - origin.y) * normal.y + (p.z - origin.z) * normal.z
        };
        let z_front = origin.z;
        let z_rear = z_front - (hi.y - lo.y) * theta.tan();
        let rear_bottom = Vec3 {
            x: (lo.x + hi.x) / 2.0,
            y: hi.y,
            z: z_rear,
        };
        let front_below = Vec3 {
            x: (lo.x + hi.x) / 2.0,
            y: lo.y,
            z: z_front - 1.0,
        };
        assert!(dot(rear_bottom) <= 1e-9, "rear bottom must be kept");
        assert!(dot(front_below) > 0.0, "below-front must be removed");
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn front_chin_height_clamps_with_a_warning_when_the_floor_thins() {
        let doc = tray_doc(
            ExteriorProfileSpec {
                typing_angle_deg: 6.0,
                front_chin_height_mm: Some(2.0),
                ..ExteriorProfileSpec::default()
            },
            vec![],
        );
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:typing-wedge-chin"
                    && finding.severity == Severity::Warning
            }),
            "{:?}",
            assembly.diagnostics
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn typing_wedge_seats_exposed_weights_flush_on_the_slope() {
        let mut doc = tray_doc(
            ExteriorProfileSpec {
                typing_angle_deg: 6.0,
                ..ExteriorProfileSpec::default()
            },
            vec![],
        );
        let config = doc.mechanical.as_mut().unwrap();
        config.attachments.weights.push(WeightBaySpec {
            id: "brass".into(),
            name: "Brass".into(),
            exposed: true,
            width: 40.0,
            depth: 20.0,
            thickness: 3.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let weight = body(&assembly, "weight:brass");
        assert!(!weight.body.pose.is_identity());
        assert!(weight.body.pose.validate().is_ok());
        // Local `+Z` aligns with the sloped plane normal `(0, sin, cos)`.
        let theta = 6.0f64.to_radians();
        let z_axis = weight.body.pose.z_axis;
        assert!((z_axis.x - 0.0).abs() < 1e-9);
        assert!((z_axis.y - theta.sin()).abs() < 1e-9);
        assert!((z_axis.z - theta.cos()).abs() < 1e-9);
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn top_and_bottom_chamfers_cut_four_symmetric_edges() {
        let doc = two_piece_doc(ExteriorProfileSpec {
            top_chamfer_mm: 1.0,
            bottom_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        });
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        for (id, prefix) in [("top-case", "chamfer:top"), ("bottom", "chamfer:bottom")] {
            let shell = body(&assembly, id);
            for edge in ["front", "rear", "left", "right"] {
                let (_, _, semantic) = clip_plane(shell, &format!("{prefix}:{edge}"));
                assert_eq!(*semantic, Some(FeatureSemantic::ExteriorChamfer));
            }
        }
        // An oversized chamfer clamps to the wall instead of piercing it.
        let doc = two_piece_doc(ExteriorProfileSpec {
            top_chamfer_mm: 10.0,
            ..ExteriorProfileSpec::default()
        });
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:exterior-chamfer-clamp"
                    && finding.severity == Severity::Warning
            }),
            "{:?}",
            assembly.diagnostics
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn sloped_bottoms_skip_front_and_rear_chamfers() {
        let doc = tray_doc(
            ExteriorProfileSpec {
                typing_angle_deg: 6.0,
                bottom_chamfer_mm: 1.0,
                ..ExteriorProfileSpec::default()
            },
            vec![],
        );
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        let ids: Vec<&str> = bottom
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::ClipPlane { id, .. } if id.starts_with("chamfer:bottom") => {
                    Some(id.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["chamfer:bottom:left", "chamfer:bottom:right"]);
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn cherry_lip_trims_only_the_front_top_corner() {
        let lip = CherryLipSpec {
            height_mm: 2.0,
            depth_mm: 2.0,
            angle_deg: 45.0,
        };
        let doc = two_piece_doc(ExteriorProfileSpec {
            cherry_lip: Some(lip),
            ..ExteriorProfileSpec::default()
        });
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let top = body(&assembly, "top-case");
        let (origin, normal, semantic) = clip_plane(top, "cherry-lip");
        assert_eq!(*semantic, Some(FeatureSemantic::ExteriorChamfer));
        let (lo, _) = contour_bounds(&top.contours);
        let angle = 45.0f64.to_radians();
        assert!((origin.y - (lo.y + 2.0)).abs() < 1e-9);
        assert!((normal.x - 0.0).abs() < 1e-9);
        assert!((normal.y + angle.sin()).abs() < 1e-9);
        assert!((normal.z - angle.cos()).abs() < 1e-9);
        let dot = |p: Vec3| {
            (p.x - origin.x) * normal.x + (p.y - origin.y) * normal.y + (p.z - origin.z) * normal.z
        };
        let cx = origin.x;
        let top_z = origin.z;
        // Front-top corner is removed; the bezel face and interior stay.
        assert!(
            dot(Vec3 {
                x: cx,
                y: lo.y,
                z: top_z
            }) > 0.0
        );
        assert!(
            dot(Vec3 {
                x: cx,
                y: lo.y + 3.0,
                z: top_z - 1.0
            }) < 0.0
        );
        assert!(
            dot(Vec3 {
                x: cx,
                y: lo.y,
                z: top_z - 5.0
            }) < 0.0
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn side_panel_drills_two_inward_horizontal_cross_bores() {
        for side in [AttachmentSide::Left, AttachmentSide::Front] {
            let doc = tray_doc(
                ExteriorProfileSpec::default(),
                vec![SidePanelSpec {
                    id: format!("trim-{side:?}").to_lowercase(),
                    name: "Trim".into(),
                    side,
                    thickness: 1.5,
                    inset: 2.0,
                }],
            );
            let assembly = resolve(&doc, &pcb());
            assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
            let bottom = body(&assembly, "bottom");
            let bores: Vec<(&Vec3, &Vec3, f64, f64, &Option<FeatureSemantic>)> = bottom
                .body
                .ops
                .iter()
                .filter_map(|op| match op {
                    BodyOp::CrossBore {
                        origin,
                        axis,
                        radius,
                        depth,
                        semantic,
                        ..
                    } => Some((origin, axis, *radius, *depth, semantic)),
                    _ => None,
                })
                .collect();
            assert_eq!(bores.len(), 2, "{side:?}: {bottom:?}");
            let (lo, hi) = contour_bounds(&bottom.contours);
            for (origin, axis, radius, depth, semantic) in &bores {
                assert_eq!(**semantic, Some(FeatureSemantic::CrossBore));
                assert!((axis.z - 0.0).abs() < 1e-9, "bore must be horizontal");
                assert!((*radius - 1.1).abs() < 1e-9);
                assert!((*depth - 2.0).abs() < 1e-9);
                match side {
                    AttachmentSide::Left => {
                        assert!((axis.x - 1.0).abs() < 1e-9);
                        assert!((origin.x - lo.x).abs() < 1e-9);
                    }
                    AttachmentSide::Front => {
                        assert!((axis.y - 1.0).abs() < 1e-9);
                        assert!((origin.y - lo.y).abs() < 1e-9);
                    }
                    _ => unreachable!(),
                }
            }
            // Bores land at 25% and 75% along the inset panel span.
            let (span_lo, span_hi) = match side {
                AttachmentSide::Left => (lo.y + 2.0, hi.y - 2.0),
                _ => (lo.x + 2.0, hi.x - 2.0),
            };
            let mut along: Vec<f64> = bores
                .iter()
                .map(|(origin, _, _, _, _)| {
                    if side == AttachmentSide::Left {
                        (origin.y - span_lo) / (span_hi - span_lo)
                    } else {
                        (origin.x - span_lo) / (span_hi - span_lo)
                    }
                })
                .collect();
            along.sort_by(|a, b| a.partial_cmp(b).unwrap());
            assert!((along[0] - 0.25).abs() < 1e-9, "{along:?}");
            assert!((along[1] - 0.75).abs() < 1e-9, "{along:?}");
            assert!(crate::case::prepare(&assembly.case).is_ok());
        }
    }
}
