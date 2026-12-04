//! Exterior housing sculpting compiler: typing-angle wedges, flush angled
//! underside weights, exterior top/bottom chamfers, front cherry lips, and
//! horizontal side-panel fastener cross-bores (Wave 6B).
use super::exact_lowering::{
    FilletOps, MountShellSpan, extrude_op, has_arcs, lower_legacy_features_to_ops,
    lower_mounts_to_ops, unique_op_id_in_ops,
};
use super::shared::CompileContext;
use crate::case::offset_polygon;
use crate::mechanical::datums::shell_stock_bands;
use crate::model::*;

mod chamfers;
mod cross_bores;
#[cfg(test)]
mod tests;
mod wedge;

use chamfers::{apply_cherry_lip, apply_exterior_chamfers};
use cross_bores::apply_side_panel_cross_bores;
use wedge::apply_typing_wedge;

pub(in crate::mechanical) fn compile_sculpting(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
) {
    let profile = &ctx.config.exterior_profile;
    if profile.is_default() && ctx.config.attachments.side_panels.is_empty() {
        return;
    }
    let wedge = apply_typing_wedge(ctx, bodies, diagnostics, fillet_ops);
    apply_exterior_chamfers(ctx, bodies, wedge.as_ref(), diagnostics, fillet_ops);
    if let Some(lip) = &ctx.config.exterior_profile.cherry_lip {
        apply_cherry_lip(ctx, bodies, lip, diagnostics, fillet_ops);
    }
    if !ctx.config.attachments.side_panels.is_empty() {
        apply_side_panel_cross_bores(ctx, bodies, diagnostics, fillet_ops);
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

/// Lower a legacy housing shell (`BottomCase` / `TopCase`) into self-consistent
/// `BodyOp`s so sculpting clips and bores compose without mixing legacy
/// `mounts` / `features` / `openings` (rejected by `case::prepare`).
/// `shell.contours` and the scalar `z` / `thickness` / wall fields stay intact
/// so preparation still populates `regions` for DFM and module occupancy.
fn ensure_ops_shell(shell: &mut CaseIR, fillet_ops: &mut FilletOps) -> Result<(), String> {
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
    let (mut ops, exact) = stock_extrusions(shell, slab_z_min, slab_z_max, wall_z_min, wall_z_max)?;
    let span = MountShellSpan::from_body(&shell.body);
    let mounts = shell.body.mounts.take();
    lower_mounts_to_ops(
        span,
        mounts.as_deref().unwrap_or(&[]),
        shell.body.features.as_deref().unwrap_or(&[]),
        &shell.body.feature_semantics,
        &mut ops,
    );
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
        shell.body.mounts = mounts;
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
    for op in exact {
        fillet_ops.push(&shell.body.id, op);
    }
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
) -> Result<(Vec<BodyOp>, Vec<BodyOp>), String> {
    // Shell contours are already-booleaned outlines, so cleaned grouping
    // replaces the dummy-body `prepare` re-validation.
    let mut ops = Vec::new();
    let mut replacements = Vec::new();
    for (i, (outer, holes)) in crate::case::group_outer_and_holes(&shell.contours, &shell.body.id)?
        .into_iter()
        .enumerate()
    {
        ops.push(extrude_op(
            format!("sculpt:slab:{i}"),
            &outer,
            &holes,
            slab_z_min,
            slab_z_max,
        ));
        if wall_z_max > wall_z_min {
            let wall = shell.body.wall_thickness.unwrap_or(0.0);
            if !wall.is_finite() || wall <= 0.0 {
                return Err(format!(
                    "Case body '{}' has no wall thickness for its sculpted wall band.",
                    shell.body.id
                ));
            }
            let raw_inner = offset_polygon(&outer, -wall, &shell.body.id)?;
            let filleted = shell.body.cavity_corner_radius.and_then(|radius| {
                crate::case::fillet_profile_with_arcs(&outer, &raw_inner, &outer, radius, false)
            });
            let (mut inner_polys, exact) = filleted
                .map_or((raw_inner, None), |((_, sampled), exact)| {
                    (sampled, Some(exact))
                });
            inner_polys.extend(holes.iter().cloned());
            let wall = extrude_op(
                format!("sculpt:wall:{i}"),
                &outer,
                &inner_polys,
                wall_z_min,
                wall_z_max,
            );
            if let Some((_, exact)) = exact
                && exact.iter().any(has_arcs)
            {
                let mut replacement = wall.clone();
                if let BodyOp::Extrude { holes, .. } = &mut replacement {
                    for (sampled, exact) in holes.iter_mut().zip(exact) {
                        *sampled = exact;
                    }
                }
                replacements.push(replacement);
            }
            ops.push(wall);
        }
    }
    Ok((ops, replacements))
}
