use super::*;
use crate::geometry2d::contour_bounds;
use std::f64::consts::FRAC_1_SQRT_2;

pub(super) fn apply_exterior_chamfers(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    wedge: Option<&SlopedBottom>,
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
) {
    let profile = &ctx.config.exterior_profile;
    if profile.top_chamfer_mm.is_finite() && profile.top_chamfer_mm > 0.0 {
        let target = shell_index(bodies, BodyRole::TopCase)
            .or_else(|| shell_index(bodies, BodyRole::BottomCase));
        if let Some(index) = target {
            chamfer_shell_top(
                ctx,
                &mut bodies[index],
                profile.top_chamfer_mm,
                diagnostics,
                fillet_ops,
            );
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
            fillet_ops,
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
    fillet_ops: &mut FilletOps,
) {
    let Some(size) = clamp_chamfer(ctx, shell, requested, "Top", diagnostics) else {
        return;
    };
    if ensure_ops_shell(shell, fillet_ops).is_err() {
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
        let id = unique_op_id_in_ops(&body.ops, &format!("chamfer:top:{edge}"));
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
    fillet_ops: &mut FilletOps,
) {
    let Some(size) = clamp_chamfer(ctx, shell, requested, "Bottom", diagnostics) else {
        return;
    };
    if ensure_ops_shell(shell, fillet_ops).is_err() {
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
        let id = unique_op_id_in_ops(&body.ops, &format!("chamfer:bottom:{edge}"));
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
pub(super) fn apply_cherry_lip(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    lip: &CherryLipSpec,
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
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
    if ensure_ops_shell(shell, fillet_ops).is_err() {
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
    let id = unique_op_id_in_ops(&body.ops, "cherry-lip");
    body.ops.push(BodyOp::ClipPlane {
        id,
        origin,
        normal,
        semantic: Some(FeatureSemantic::ExteriorChamfer),
    });
}
