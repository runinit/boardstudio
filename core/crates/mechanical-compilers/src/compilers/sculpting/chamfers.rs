use super::*;
use crate::geometry2d::contour_bounds;

pub(super) fn apply_exterior_chamfers(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
) {
    let profile = &ctx.config.exterior_profile;
    if profile.top_chamfer_mm.is_finite() && profile.top_chamfer_mm > 0.0 {
        for index in top_shell_indices(bodies) {
            chamfer_shell_perimeter(
                ctx,
                &mut bodies[index],
                profile.top_chamfer_mm,
                true,
                diagnostics,
            );
        }
    }
    if profile.bottom_chamfer_mm.is_finite() && profile.bottom_chamfer_mm > 0.0 {
        for shell in bodies
            .iter_mut()
            .filter(|shell| shell.body.role == BodyRole::BottomCase)
        {
            chamfer_shell_perimeter(ctx, shell, profile.bottom_chamfer_mm, false, diagnostics);
        }
    }
}

fn top_shell_indices(bodies: &[CaseIR]) -> Vec<usize> {
    let top_cases: Vec<usize> = bodies
        .iter()
        .enumerate()
        .filter(|(_, shell)| shell.body.role == BodyRole::TopCase)
        .map(|(index, _)| index)
        .collect();
    if !top_cases.is_empty() {
        return top_cases;
    }
    let integrated_lids: Vec<usize> = bodies
        .iter()
        .enumerate()
        .filter(|(_, shell)| shell.body.is_lid_shell())
        .map(|(index, _)| index)
        .collect();
    if !integrated_lids.is_empty() {
        return integrated_lids;
    }
    bodies
        .iter()
        .enumerate()
        .filter(|(_, shell)| shell.body.role == BodyRole::BottomCase)
        .map(|(index, _)| index)
        .collect()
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

fn chamfer_shell_perimeter(
    ctx: &CompileContext<'_>,
    shell: &mut CaseIR,
    requested: f64,
    top: bool,
    diagnostics: &mut Vec<Finding>,
) {
    let label = if top { "Top" } else { "Bottom" };
    let Some(size) = clamp_chamfer(ctx, shell, requested, label, diagnostics) else {
        return;
    };
    let (lo, hi) = contour_bounds(&shell.contours);
    if hi.x <= lo.x || hi.y <= lo.y {
        return;
    }
    let op_base = if top { "chamfer:top" } else { "chamfer:bottom" };
    let body = &mut shell.body;
    let target_normal = (!top).then_some(()).and_then(|_| {
        body.ops.iter().rev().find_map(|op| match op {
            BodyOp::ClipPlane { normal, .. } => {
                let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                if !len.is_finite() || len <= 1e-9 {
                    return None;
                }
                let unit = Vec3 {
                    x: normal.x / len,
                    y: normal.y / len,
                    z: normal.z / len,
                };
                (unit.z < -0.5 && unit.x.hypot(unit.y) > 1e-4).then_some(unit)
            }
            _ => None,
        })
    });
    let id = unique_op_id_in_ops(&body.ops, op_base);
    body.ops.push(BodyOp::PerimeterChamfer {
        id,
        size,
        top,
        target_normal,
        semantic: Some(FeatureSemantic::ExteriorChamfer),
    });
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
