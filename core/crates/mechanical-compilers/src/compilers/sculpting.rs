//! Exterior housing sculpting compiler: typing-angle wedges, flush angled
//! underside weights, exterior top/bottom chamfers, front cherry lips, and
//! horizontal side-panel fastener cross-bores (Wave 6B).
use super::exact_lowering::{FilletOps, unique_op_id_in_ops};
use super::shared::CompileContext;
use crate::model::*;

mod chamfers;
mod cross_bores;
#[cfg(test)]
mod tests;
mod wedge;

use chamfers::{apply_cherry_lip, apply_exterior_chamfers};
use cross_bores::apply_side_panel_cross_bores;
use wedge::apply_typing_wedge;

pub(crate) use boardstudio_core_mechanical_base::mechanical::tilt::SlopedUnderside;

pub fn compile_sculpting(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
    fillet_ops: &mut FilletOps,
) -> Option<Pose3> {
    // 1B-XD COORDINATOR: `fillet_ops` is dead (sculpting no longer lowers
    // legacy shells). Drop the parameter here and the `resolve.rs` argument
    // with the `exact_lowering` deletion.
    let _ = fillet_ops;
    let profile = &ctx.config.exterior_profile;
    if profile.is_default() && ctx.config.attachments.side_panels.is_empty() {
        return None;
    }
    let battery_pose = apply_typing_wedge(ctx, bodies, diagnostics);
    apply_exterior_chamfers(ctx, bodies, diagnostics);
    if let Some(lip) = &ctx.config.exterior_profile.cherry_lip {
        apply_cherry_lip(ctx, bodies, lip, diagnostics);
    }
    if !ctx.config.attachments.side_panels.is_empty() {
        apply_side_panel_cross_bores(ctx, bodies, diagnostics);
    }
    battery_pose
}

fn push_finding(
    diagnostics: &mut Vec<Finding>,
    code: &str,
    severity: Severity,
    message: String,
    targets: Vec<String>,
) {
    diagnostics.push(Finding {
        id: format!("mechanical:{code}"),
        severity,
        scope: Scope::Case,
        message,
        target_ids: targets,
    });
}

fn push_warning(diagnostics: &mut Vec<Finding>, code: &str, message: String, targets: Vec<String>) {
    push_finding(diagnostics, code, Severity::Warning, message, targets);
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
