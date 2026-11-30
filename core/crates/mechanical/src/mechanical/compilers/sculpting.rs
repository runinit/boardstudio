//! Exterior housing sculpting compiler: typing-angle wedges, flush angled
//! underside weights, exterior top/bottom chamfers, front cherry lips, and
//! horizontal side-panel fastener cross-bores (Wave 6B).
use super::super::plate_case_ir;
use super::CompileContext;
use super::two_piece::lower_legacy_features_to_ops;
use crate::case::{offset_polygon, prepare};
use crate::geometry2d::contour_bounds;
use crate::mechanical::joints::{blind_seat_points, near_blind_seat};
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
        apply_cherry_lip(ctx, bodies, lip, diagnostics);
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
    sin: f64,
    cos: f64,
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

/// Returns `(slab_z_min, slab_z_max, wall_z_min, wall_z_max)` for a legacy shell.
/// Matches `cad/core/src/layered.rs`: `Tray` puts the floor slab below its walls,
/// `Lid` puts its walls below the roof slab, and `Plate` has only the slab.
fn shell_stock_bands(body: &CaseBody) -> Option<(f64, f64, f64, f64)> {
    let thickness = body.thickness;
    let base = body.z.unwrap_or(0.0);
    if !thickness.is_finite() || thickness <= 0.0 || !base.is_finite() {
        return None;
    }
    let raw_wall = match body.kind {
        CaseKind::Plate => 0.0,
        _ => body.wall_height.unwrap_or(0.0),
    };
    let wall_height = if raw_wall.is_finite() && raw_wall > 0.0 {
        raw_wall
    } else {
        0.0
    };
    Some(match body.kind {
        CaseKind::Lid => {
            let wall_top = base + wall_height;
            (wall_top, wall_top + thickness, base, wall_top)
        }
        CaseKind::Tray | CaseKind::Plate => {
            let floor_top = base + thickness;
            (base, floor_top, floor_top, floor_top + wall_height)
        }
    })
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
    let Some((slab_z_min, slab_z_max, wall_z_min, wall_z_max)) = shell_stock_bands(&shell.body)
    else {
        return Err(format!(
            "Case body '{}' has no finite positive shell stock to sculpt.",
            shell.body.id
        ));
    };
    let base = slab_z_min.min(wall_z_min);
    let total_top = slab_z_max.max(wall_z_max);
    let is_lid = shell.body.kind == CaseKind::Lid;
    let mut ops = stock_extrusions(shell, slab_z_min, slab_z_max, wall_z_min, wall_z_max)?;
    // Blind receivers terminate in bounded seat bores; skip their mount drills
    // so bores never punch through the far exterior face. Boss unions stay.
    let blind_seats = blind_seat_points(
        shell.body.features.as_deref().unwrap_or(&[]),
        &shell.body.feature_semantics,
    );
    let mounts = shell
        .body
        .mounts
        .take()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    for mount in &mounts {
        let mut hole_low = base;
        let mut hole_high = total_top;
        if let (Some(diameter), Some(height)) = (mount.boss_diameter, mount.height) {
            let boss_z = if is_lid {
                wall_z_max - height
            } else {
                slab_z_max
            };
            hole_low = hole_low.min(boss_z);
            hole_high = hole_high.max(boss_z + height);
            ops.push(BodyOp::UnionCylinder {
                id: format!("boss:{}", mount.id),
                at: mount.at,
                radius: diameter / 2.0,
                z_min: boss_z,
                z_max: boss_z + height,
                semantic: None,
            });
        }
        if near_blind_seat(mount.at, &blind_seats) {
            continue;
        }
        ops.push(BodyOp::SubtractCylinder {
            id: format!("hole:{}", mount.id),
            at: mount.at,
            radius: mount.hole_diameter / 2.0,
            z_min: hole_low,
            z_max: hole_high,
            semantic: None,
        });
    }
    let features = shell
        .body
        .features
        .take()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let saved_semantics = shell.body.feature_semantics.clone();
    if let Err(message) =
        lower_legacy_features_to_ops(&features, &mut shell.body.feature_semantics, &mut ops)
    {
        // Callers keep the legacy shell on error, so restore it intact.
        shell.body.mounts = Some(mounts);
        shell.body.features = Some(features);
        shell.body.feature_semantics = saved_semantics;
        return Err(message);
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

/// Slab + wall-band stock for a legacy shell, grouped into prepared
/// regions so multi-outline housings lower to one `Extrude` per region.
/// Preserves `CaseKind::Lid` wall-below-roof orientation and CNC `cavity_corner_radius`.
fn stock_extrusions(
    shell: &CaseIR,
    slab_z_min: f64,
    slab_z_max: f64,
    wall_z_min: f64,
    wall_z_max: f64,
) -> Result<Vec<BodyOp>, String> {
    let template = plate_case_ir(
        shell.revision,
        format!("{}-stock", shell.body.id),
        format!("{} stock", shell.body.id),
        shell.body.board_id.clone(),
        Some(slab_z_min),
        slab_z_max - slab_z_min,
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
            id: format!("sculpt:slab:{i}"),
            outer: ExactRing::from_polygon(&region.outer),
            holes: region
                .holes
                .iter()
                .map(|hole| ExactRing::from_polygon(hole))
                .collect(),
            z_min: slab_z_min,
            z_max: slab_z_max,
            semantic: None,
        });
        if wall_z_max > wall_z_min {
            let wall = shell.body.wall_thickness.unwrap_or(0.0);
            if !wall.is_finite() || wall <= 0.0 {
                return Err(format!(
                    "Case body '{}' has no wall thickness for its sculpted wall band.",
                    shell.body.id
                ));
            }
            let raw_inner = offset_polygon(&region.outer, -wall, &shell.body.id)?;
            let inner_polys = if let Some(radius) = shell.body.cavity_corner_radius {
                crate::case::fillet_profile(&region.outer, &raw_inner, &region.outer, radius, false)
                    .map(|(_, holes)| holes)
                    .unwrap_or(raw_inner)
            } else {
                raw_inner
            };
            let mut inner: Vec<ExactRing> = inner_polys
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
                z_min: wall_z_min,
                z_max: wall_z_max,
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
            let ext_id = unique_op_id(body_ref, op_id(&ext));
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
    let id = unique_op_id(body, "typing-wedge");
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
    // A typing wedge already slopes the front/rear underside; on sloped shells,
    // tilt the left/right bottom chamfer planes along the exact bisector of the
    // vertical side wall `(±1, 0, 0)` and the sloped underside `(0, -sin, -cos)`
    // so the chamfer width stays uniform `size` from front to rear.
    let (mid_z, ny, nz) = match wedge {
        Some(sloped) => (sloped.height_at(cy), -h * sloped.sin, -h * sloped.cos),
        None => (base, 0.0, -h),
    };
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
                y: ny,
                z: nz,
            },
        ),
        (
            "right",
            Vec3 {
                x: hi.x - size,
                y: cy,
                z: mid_z,
            },
            Vec3 { x: h, y: ny, z: nz },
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
/// (or the single-body `BottomCase`), clamping both depth and height to safe
/// wall/shell bounds so `height_mm`, `depth_mm`, and `angle_deg` all govern
/// the cut cleanly.
fn apply_cherry_lip(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    lip: &CherryLipSpec,
    diagnostics: &mut Vec<Finding>,
) {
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
    let wall = shell
        .body
        .wall_thickness
        .unwrap_or(ctx.config.wall_thickness);
    let shell_height = shell.body.thickness + shell.body.wall_height.unwrap_or(0.0);
    let max_depth = (wall * 0.85).min((hi.y - lo.y) * 0.25);
    let max_height = shell_height * 0.45;
    if !max_depth.is_finite() || max_depth <= 0.0 || !max_height.is_finite() || max_height <= 0.0 {
        return;
    }
    let depth_limit = lip.depth_mm.min(max_depth);
    let height_limit = lip.height_mm.min(max_height);
    if depth_limit < lip.depth_mm || height_limit < lip.height_mm {
        push_warning(
            diagnostics,
            "cherry-lip-clamp",
            format!(
                "Cherry lip ({:.2} mm × {:.2} mm) was clamped to ({depth_limit:.2} mm × {height_limit:.2} mm) \
                 to preserve the front bezel wall.",
                lip.depth_mm, lip.height_mm
            ),
            vec![shell.body.id.clone()],
        );
    }
    let angle = lip.angle_deg.to_radians();
    let tan_angle = angle.tan();
    let eff_depth = if depth_limit * tan_angle <= height_limit {
        depth_limit
    } else {
        (height_limit / tan_angle).min(depth_limit)
    };
    let top_z =
        shell.body.z.unwrap_or(0.0) + shell.body.thickness + shell.body.wall_height.unwrap_or(0.0);
    let origin = Vec3 {
        x: (lo.x + hi.x) / 2.0,
        y: lo.y + eff_depth,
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
    let bx_lo = p0.x.min(p1.x) - pad;
    let bx_hi = p0.x.max(p1.x) + pad;
    let by_lo = p0.y.min(p1.y) - pad;
    let by_hi = p0.y.max(p1.y) + pad;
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
    fn ops_lowering_translates_every_feature_variant_and_bounds_blind_drills() {
        let mut shell = plate_case_ir(
            0,
            "bottom",
            "Bottom case",
            "board",
            Some(-6.0),
            2.0,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        shell.body.kind = CaseKind::Tray;
        shell.body.wall_height = Some(8.0);
        shell.body.wall_thickness = Some(2.0);
        shell.body.mounts = Some(vec![Mount {
            id: "post".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(6.0),
            height: Some(4.4),
        }]);
        shell.body.features = Some(vec![
            CaseFeature::RoundSeat {
                id: "seat:post".into(),
                at: Vec2 { x: 10.0, y: 10.0 },
                z: -4.0,
                height: 2.0,
                diameter: 3.2,
            },
            CaseFeature::ConicalSeat {
                id: "cone".into(),
                at: Vec2 { x: 30.0, y: 20.0 },
                z: -6.0,
                height: 1.0,
                diameter: 4.0,
                end_diameter: 2.2,
            },
            CaseFeature::SupportPrism {
                id: "rib".into(),
                points: vec![
                    Vec2 { x: 40.0, y: 10.0 },
                    Vec2 { x: 44.0, y: 10.0 },
                    Vec2 { x: 44.0, y: 14.0 },
                    Vec2 { x: 40.0, y: 14.0 },
                ],
                z: -4.0,
                height: 1.0,
            },
        ]);
        shell
            .body
            .feature_semantics
            .insert("seat:post".into(), FeatureSemantic::HeatSetInsert);
        ensure_ops_shell(&mut shell).unwrap();
        let ops = &shell.body.ops;
        assert!(
            ops.iter()
                .any(|op| matches!(op, BodyOp::UnionCylinder { id, .. } if id == "boss:post")),
            "boss union stays: {ops:?}"
        );
        assert!(
            !ops.iter()
                .any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id == "hole:post")),
            "blind drill suppressed: {ops:?}"
        );
        assert!(
            ops.iter().any(
                |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("seat:post"))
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
            shell.body.mounts.is_none() && shell.body.features.is_none(),
            "lowered shells keep zero mixed legacy fields"
        );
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
                assert!(
                    (*depth - 1.5).abs() < 1e-9,
                    "blind depth stays inside 2 mm wall"
                );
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

    #[test]
    fn lower_skirt_lid_lowering_keeps_walls_below_roof() {
        let doc = two_piece_doc(ExteriorProfileSpec {
            top_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        });
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let top = body(&assembly, "top-case");
        assert_eq!(top.body.kind, CaseKind::Lid);
        let slab = top
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::Extrude {
                    id, z_min, z_max, ..
                } if id.starts_with("sculpt:slab:") => Some((*z_min, *z_max)),
                _ => None,
            })
            .expect("lowered lid must have a roof slab Extrude");
        let wall = top
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::Extrude {
                    id, z_min, z_max, ..
                } if id.starts_with("sculpt:wall:") => Some((*z_min, *z_max)),
                _ => None,
            })
            .expect("lowered lid must have a skirt wall Extrude");
        assert!(
            wall.1 <= slab.0 + 1e-9,
            "Lid walls {wall:?} must sit below roof slab {slab:?}"
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn typing_wedge_extends_bottom_entry_holes_and_removes_buried_exposed_weight_pocket() {
        let mut doc = two_piece_doc(ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            ..ExteriorProfileSpec::default()
        });
        let config = doc.mechanical.as_mut().unwrap();
        config.closure_mounts = Some(vec![Mount {
            id: "closure-1".into(),
            at: Vec2 { x: 4.0, y: 20.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: Some(5.0),
            height: None,
        }]);
        config.attachments.weights.push(WeightBaySpec {
            id: "brass".into(),
            name: "Brass".into(),
            exposed: true,
            width: 30.0,
            depth: 16.0,
            thickness: 3.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        let z_rear = bottom.body.z.unwrap();
        // Bottom-entry closure screw hole extends all the way through the rear wedge stock.
        let hole_z_min = bottom
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::SubtractCylinder { id, z_min, .. } if id.contains("closure-1") => {
                    Some(*z_min)
                }
                _ => None,
            })
            .expect("closure hole must exist");
        assert!(
            hole_z_min <= z_rear - 1.0 + 1e-6,
            "hole z_min {hole_z_min} must extend below z_rear {z_rear}"
        );
        // Horizontal exposed weight pocket is removed with a warning rather than buried.
        assert!(
            !bottom.body.ops.iter().any(|op| matches!(
                op,
                BodyOp::SubtractPrism {
                    semantic: Some(FeatureSemantic::WeightPocket),
                    ..
                }
            )),
            "buried horizontal exposed weight pocket must be removed"
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|f| f.id == "mechanical:typing-wedge-exposed-weight"),
            "{:?}",
            assembly.diagnostics
        );
        // Weight top face sits flush on the sloped underside (zero overlap into BottomCase).
        let weight = body(&assembly, "weight:brass");
        let (wlo, whi) = contour_bounds(&weight.contours);
        let cy = (wlo.y + whi.y) / 2.0;
        let z_top = weight.body.z.unwrap_or(0.0) + weight.body.thickness;
        let world_top = weight.body.pose.transform_point(Vec3 {
            x: 0.0,
            y: cy,
            z: z_top,
        });
        let (origin, normal, _) = clip_plane(bottom, "typing-wedge");
        let sd = (world_top.x - origin.x) * normal.x
            + (world_top.y - origin.y) * normal.y
            + (world_top.z - origin.z) * normal.z;
        assert!(
            sd.abs() < 1e-6,
            "exposed weight top face must lie on wedge plane (sd={sd})"
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn wedged_bottom_chamfers_follow_sloped_underside_plane() {
        let doc = tray_doc(
            ExteriorProfileSpec {
                typing_angle_deg: 7.0,
                bottom_chamfer_mm: 1.0,
                ..ExteriorProfileSpec::default()
            },
            vec![],
        );
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        let (w_orig, _, _) = clip_plane(bottom, "typing-wedge");
        let (lo, hi) = contour_bounds(&bottom.contours);
        let theta = 7.0f64.to_radians();
        let (sin, cos) = theta.sin_cos();
        let tan = theta.tan();
        let sloped_z = |y: f64| w_orig.z - (y - lo.y) * tan;

        for (edge, edge_x, nx) in [
            ("left", lo.x, -FRAC_1_SQRT_2),
            ("right", hi.x, FRAC_1_SQRT_2),
        ] {
            let (orig, normal, _) = clip_plane(bottom, &format!("chamfer:bottom:{edge}"));
            assert!((normal.x - nx).abs() < 1e-9);
            assert!((normal.y + FRAC_1_SQRT_2 * sin).abs() < 1e-9);
            assert!((normal.z + FRAC_1_SQRT_2 * cos).abs() < 1e-9);
            let sd = |y: f64| {
                let p = Vec3 {
                    x: edge_x,
                    y,
                    z: sloped_z(y),
                };
                (p.x - orig.x) * normal.x + (p.y - orig.y) * normal.y + (p.z - orig.z) * normal.z
            };
            assert!(
                (sd(lo.y) - sd(hi.y)).abs() < 1e-9,
                "chamfer depth must stay uniform from front {} to rear {}",
                sd(lo.y),
                sd(hi.y)
            );
            assert!(sd(lo.y) > 0.5, "bottom sloped edge must be clipped");
        }
    }

    #[test]
    fn cnc_cavity_corner_radius_preserved_when_sculpting_lowers_shell() {
        let mut doc = tray_doc(
            ExteriorProfileSpec {
                top_chamfer_mm: 1.0,
                ..ExteriorProfileSpec::default()
            },
            vec![],
        );
        let config = doc.mechanical.as_mut().unwrap();
        config.method = PlateMethod::Cnc;
        let mut proc = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        config.part_processes = Some(vec![proc]);
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        assert!(bottom.body.cavity_corner_radius.is_some());
        let wall_holes = bottom
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::Extrude { id, holes, .. } if id.starts_with("sculpt:wall:") => Some(holes),
                _ => None,
            })
            .expect("CNC sculpted tray must have wall Extrude");
        assert!(
            wall_holes.iter().any(|ring| ring.segments.len() > 4),
            "CNC cavity corner fillet must be preserved in lowered wall hole"
        );
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn cherry_lip_height_bounds_the_bevel_and_clamps_safely() {
        let doc = two_piece_doc(ExteriorProfileSpec {
            cherry_lip: Some(CherryLipSpec {
                height_mm: 1.0,
                depth_mm: 3.0,
                angle_deg: 45.0,
            }),
            ..ExteriorProfileSpec::default()
        });
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let top = body(&assembly, "top-case");
        let (origin, _, _) = clip_plane(top, "cherry-lip");
        let (lo, _) = contour_bounds(&top.contours);
        // At 45 deg, height_mm=1.0 caps effective depth to 1.0 mm (not 3.0 mm).
        assert!(
            (origin.y - (lo.y + 1.0)).abs() < 1e-6,
            "origin.y {} should reflect height_mm cap of 1.0 mm",
            origin.y - lo.y
        );

        let oversized = two_piece_doc(ExteriorProfileSpec {
            cherry_lip: Some(CherryLipSpec {
                height_mm: 20.0,
                depth_mm: 20.0,
                angle_deg: 45.0,
            }),
            ..ExteriorProfileSpec::default()
        });
        let assembly = resolve(&oversized, &pcb());
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|f| f.id == "mechanical:cherry-lip-clamp"),
            "{:?}",
            assembly.diagnostics
        );
    }

    #[test]
    fn side_panel_on_non_orthogonal_outline_skips_cross_bores_with_warning() {
        // Octagonal outline with angled left edge (no vertical segment at `lo.x`).
        let octagon = vec![Contour {
            points: vec![
                Vec2 { x: 10.0, y: 0.0 },
                Vec2 { x: 50.0, y: 0.0 },
                Vec2 { x: 60.0, y: 20.0 },
                Vec2 { x: 50.0, y: 40.0 },
                Vec2 { x: 10.0, y: 40.0 },
                Vec2 { x: 0.0, y: 20.0 },
            ],
            hole: false,
        }];
        let doc = tray_doc(
            ExteriorProfileSpec::default(),
            vec![SidePanelSpec {
                id: "left-trim".into(),
                name: "Left Trim".into(),
                side: AttachmentSide::Left,
                thickness: 1.5,
                inset: 2.0,
            }],
        );
        let assembly = resolve(&doc, &octagon);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        assert!(
            !bottom
                .body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::CrossBore { .. })),
            "non-orthogonal side must not emit failing CrossBore ops"
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|f| f.id == "mechanical:crossbore-skipped"),
            "{:?}",
            assembly.diagnostics
        );
    }

    fn angle_profile(angle: f64) -> ExteriorProfileSpec {
        ExteriorProfileSpec {
            typing_angle_deg: angle,
            ..ExteriorProfileSpec::default()
        }
    }

    fn arch_doc(architecture: EnclosureArchitecture, profile: ExteriorProfileSpec) -> ProjectDoc {
        let mut doc = switch_document(vec![], vec![]);
        let mut config = configuration("board");
        config.architecture = Some(architecture);
        config.exterior_profile = profile;
        doc.mechanical = Some(config);
        doc
    }

    fn mount_two_piece() -> TwoPieceSpec {
        TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 4.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
        }
    }

    fn sandwich_layers() -> Vec<StackLayerSpec> {
        [
            ("base", StackLayerKind::ClosedPlate, 3.0),
            ("mid", StackLayerKind::OpenMidFrame, 8.1),
            ("plate", StackLayerKind::SwitchPlate, 1.5),
            ("bezel", StackLayerKind::OpenMidFrame, 3.0),
        ]
        .into_iter()
        .map(|(id, kind, thickness)| StackLayerSpec {
            id: id.into(),
            name: id.into(),
            kind,
            thickness,
            inset: None,
        })
        .collect()
    }

    fn gasket_fixture_doc(
        profile: ExteriorProfileSpec,
        carrier: GasketCarrier,
        closure: Option<CaseClosureSpec>,
    ) -> (ProjectDoc, Vec<Contour>) {
        let input: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
        ))
        .unwrap();
        let mut document: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
        let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
        let config = document.mechanical.as_mut().unwrap();
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier,
            plate_mode: PlateMode::Plated,
            compression: Some(GasketCompressionSpec::poron_default()),
            closure,
            two_piece: None,
        });
        config.exterior_profile = profile;
        (document, contours)
    }

    /// Exact typing-wedge contract shared by every architecture: the wedge
    /// plane passes through the front base (`z_front == flat_base`) and drops
    /// to `z_rear` at the rear edge, the floor/mating interface
    /// (`body.z + thickness == flat_top`) never moves, the front floor never
    /// thins, stock extends 1 mm below the rear corner for the clip, and the
    /// lowered `BodyOp` body carries zero legacy fields with empty prepared
    /// cavities.
    #[track_caller]
    fn assert_typing_wedge(
        assembly: &MechanicalAssembly,
        angle_deg: f64,
        flat_base: f64,
        flat_top: f64,
        label: &str,
    ) {
        assert!(
            !assembly.generation_blocked,
            "{label} @{angle_deg}: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .all(|finding| finding.id != "mechanical:sculpting-lower"),
            "{label} @{angle_deg} skipped the wedge: {:?}",
            assembly.diagnostics
        );
        let prepared = crate::case::prepare(&assembly.case)
            .unwrap_or_else(|error| panic!("{label} @{angle_deg} prepare: {error}"));
        for (shell, prep) in assembly.case.bodies.iter().zip(&prepared.bodies) {
            if shell.body.ops.is_empty() {
                continue;
            }
            assert!(
                shell
                    .body
                    .mounts
                    .as_ref()
                    .is_none_or(|mounts| mounts.is_empty())
                    && shell
                        .body
                        .features
                        .as_ref()
                        .is_none_or(|features| features.is_empty())
                    && shell
                        .body
                        .openings
                        .as_ref()
                        .is_none_or(|openings| openings.is_empty()),
                "{label} @{angle_deg}: {} mixes BodyOp ops with legacy fields",
                shell.body.id
            );
            assert!(
                prep.regions.iter().all(|region| region.cavities.is_empty()),
                "{label} @{angle_deg}: {} prepared cavities must stay empty for BodyOp bodies",
                shell.body.id
            );
        }
        let bottom = assembly
            .case
            .bodies
            .iter()
            .find(|shell| shell.body.effective_role() == BodyRole::BottomCase)
            .unwrap_or_else(|| panic!("{label} @{angle_deg}: missing BottomCase"));
        let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
        assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
        let theta = angle_deg.to_radians();
        assert!((normal.x - 0.0).abs() < 1e-9, "{label} normal = {normal:?}");
        assert!(
            (normal.y + theta.sin()).abs() < 1e-9,
            "{label} normal = {normal:?}"
        );
        assert!(
            (normal.z + theta.cos()).abs() < 1e-9,
            "{label} normal = {normal:?}"
        );
        let (lo, hi) = contour_bounds(&bottom.contours);
        let z_front = origin.z;
        let z_rear = z_front - (hi.y - lo.y) * theta.tan();
        assert!(
            (origin.y - lo.y).abs() < 1e-9,
            "{label} @{angle_deg}: wedge datum must sit on the front edge"
        );
        assert!(
            (z_front - flat_base).abs() < 1e-6,
            "{label} @{angle_deg}: z_front {z_front} != flat base {flat_base}"
        );
        assert!(
            (bottom.body.z.unwrap() - z_rear).abs() < 1e-6,
            "{label} @{angle_deg}: body.z {:?} != z_rear {z_rear}",
            bottom.body.z
        );
        // The wedge only adds material under the floor toward the rear: the
        // floor top / mating interface and the front floor thickness are exact.
        assert!(
            (bottom.body.z.unwrap() + bottom.body.thickness - flat_top).abs() < 1e-6,
            "{label} @{angle_deg}: floor top moved from {flat_top}"
        );
        assert!(
            (flat_top - z_front - (flat_top - flat_base)).abs() < 1e-6,
            "{label} @{angle_deg}: front floor thinned"
        );
        let slab_min = bottom
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::Extrude { z_min, .. } => Some(*z_min),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            (slab_min - (z_rear - 1.0)).abs() < 1e-6,
            "{label} @{angle_deg}: stock min {slab_min} != z_rear - 1.0 ({})",
            z_rear - 1.0
        );
    }

    #[test]
    fn customizable_typing_angles_wedge_every_architecture() {
        type Builder = fn(ExteriorProfileSpec) -> (ProjectDoc, Vec<Contour>);
        let cases: [(&str, Builder); 9] = [
            ("tray-recessed", |profile| {
                (tray_doc(profile, vec![]), pcb())
            }),
            ("tray-low-profile", |profile| {
                let mut doc = tray_doc(profile, vec![]);
                doc.mechanical.as_mut().unwrap().tray_profile = Some(TrayProfile::LowProfile);
                (doc, pcb())
            }),
            ("top-mount", |profile| {
                (
                    arch_doc(
                        EnclosureArchitecture::TopMount {
                            two_piece: mount_two_piece(),
                        },
                        profile,
                    ),
                    pcb(),
                )
            }),
            ("bottom-mount", |profile| {
                (
                    arch_doc(
                        EnclosureArchitecture::BottomMount {
                            two_piece: mount_two_piece(),
                        },
                        profile,
                    ),
                    pcb(),
                )
            }),
            ("integrated-plate", |profile| {
                (
                    arch_doc(
                        EnclosureArchitecture::IntegratedPlate {
                            two_piece: mount_two_piece(),
                        },
                        profile,
                    ),
                    pcb(),
                )
            }),
            ("sandwich", |profile| {
                (
                    arch_doc(
                        EnclosureArchitecture::Sandwich {
                            layers: sandwich_layers(),
                        },
                        profile,
                    ),
                    pcb(),
                )
            }),
            ("gasket-plate-screws", |profile| {
                gasket_fixture_doc(
                    profile,
                    GasketCarrier::Plate,
                    Some(CaseClosureSpec::Screws { hardware_id: None }),
                )
            }),
            ("gasket-pcb-screws", |profile| {
                gasket_fixture_doc(
                    profile,
                    GasketCarrier::Pcb,
                    Some(CaseClosureSpec::Screws { hardware_id: None }),
                )
            }),
            ("gasket-pcb-magnets", |profile| {
                gasket_fixture_doc(
                    profile,
                    GasketCarrier::Pcb,
                    Some(CaseClosureSpec::Magnets {
                        diameter_mm: 3.0,
                        depth_mm: 2.1,
                        step_height_mm: 3.0,
                        radial_clearance_mm: 0.15,
                        min_per_half: 4,
                    }),
                )
            }),
        ];
        for (label, build) in cases {
            let (flat_doc, contours) = build(ExteriorProfileSpec::default());
            let flat = resolve(&flat_doc, &contours);
            assert!(
                !flat.generation_blocked,
                "{label} flat baseline blocked: {:?}",
                flat.diagnostics
            );
            let flat_bottom = flat
                .case
                .bodies
                .iter()
                .find(|shell| shell.body.effective_role() == BodyRole::BottomCase)
                .unwrap_or_else(|| panic!("{label} flat: missing BottomCase"));
            let flat_base = flat_bottom.body.z.unwrap();
            let flat_top = flat_base + flat_bottom.body.thickness;
            for angle in [4.5, 6.0, 8.0, 12.0] {
                let (doc, contours) = build(angle_profile(angle));
                let assembly = resolve(&doc, &contours);
                assert_typing_wedge(&assembly, angle, flat_base, flat_top, label);
            }
        }
    }

    #[test]
    fn sandwich_typing_wedge_warns_that_the_bottom_plate_leaves_flat_sheet() {
        let doc = arch_doc(
            EnclosureArchitecture::Sandwich {
                layers: sandwich_layers(),
            },
            angle_profile(6.0),
        );
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:typing-wedge-sandwich"
                    && finding.severity == Severity::Warning
            }),
            "{:?}",
            assembly.diagnostics
        );
        let bottom = body(&assembly, "bottom");
        let (_, _, semantic) = clip_plane(bottom, "typing-wedge");
        assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }

    #[test]
    fn split_two_half_tray_tilts_both_halves_on_one_datum() {
        // 10 mm inter-half gap so the expanded frame outline stays two
        // disjoint outer rings (a 4 mm gap would merge under the wall offset).
        let halves = vec![
            rectangle(0.0, 0.0, 25.0, 40.0),
            rectangle(35.0, 0.0, 60.0, 40.0),
        ];
        let flat = resolve(&tray_doc(ExteriorProfileSpec::default(), vec![]), &halves);
        assert!(!flat.generation_blocked, "{:?}", flat.diagnostics);
        let flat_bottom = body(&flat, "bottom");
        let flat_base = flat_bottom.body.z.unwrap();
        let flat_top = flat_base + flat_bottom.body.thickness;

        let doc = tray_doc(angle_profile(6.5), vec![]);
        let assembly = resolve(&doc, &halves);
        assert_typing_wedge(&assembly, 6.5, flat_base, flat_top, "split-tray");
        let bottom = body(&assembly, "bottom");
        assert!(
            bottom.body.allow_multi_shell,
            "split halves must lower with allow_multi_shell preserved"
        );
        let slabs: Vec<(f64, f64)> = bottom
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::Extrude {
                    id, z_min, z_max, ..
                } if id.starts_with("sculpt:slab:") => Some((*z_min, *z_max)),
                _ => None,
            })
            .collect();
        assert_eq!(slabs.len(), 2, "one slab per half: {:?}", bottom.body.ops);
        assert_eq!(
            slabs[0], slabs[1],
            "both halves share identical wedge stock bounds"
        );
        let prepared = crate::case::prepare(&assembly.case).unwrap();
        let prepared_bottom = prepared
            .bodies
            .iter()
            .find(|prep| prep.body.id == "bottom")
            .unwrap();
        assert_eq!(prepared_bottom.regions.len(), 2);
    }
}
