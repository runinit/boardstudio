//! Exterior housing sculpting compiler: typing-angle wedges, flush angled
//! underside weights, exterior top/bottom chamfers, front cherry lips, and
//! horizontal side-panel fastener cross-bores (Wave 6B).
use super::shared::CompileContext;
use crate::model::*;
use boardstudio_core_mechanical_base::mechanical::shell_builder::unique_op_id_in_ops;
use boardstudio_core_mechanical_base::mechanical::types::case_finding;

mod chamfers;
mod cross_bores;
#[cfg(test)]
mod tests;
mod wedge;

use chamfers::{apply_cherry_lip, apply_exterior_chamfers};
use cross_bores::apply_side_panel_cross_bores;
use wedge::{apply_flat_floor_battery_pocket, apply_typing_wedge};

pub(crate) use boardstudio_core_mechanical_base::mechanical::tilt::SlopedUnderside;

pub fn compile_sculpting(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
) -> (Option<Pose3>, Option<SlopedPlaneSpec>) {
    let profile = &ctx.config.exterior_profile;
    if profile.is_default()
        && ctx.config.attachments.side_panels.is_empty()
        && !ctx.datums.battery_recessed
    {
        return (None, None);
    }
    let (battery_pose, underside_plane) = if SlopedUnderside::has_underside_tilt(profile) {
        apply_typing_wedge(ctx, bodies, diagnostics)
    } else {
        apply_flat_floor_battery_pocket(ctx, bodies, diagnostics);
        (None, None)
    };
    apply_exterior_chamfers(ctx, bodies, diagnostics);
    if let Some(lip) = &ctx.config.exterior_profile.cherry_lip {
        apply_cherry_lip(ctx, bodies, lip, diagnostics);
    }
    if !ctx.config.attachments.side_panels.is_empty() {
        apply_side_panel_cross_bores(ctx, bodies, diagnostics);
    }
    (battery_pose, underside_plane)
}

fn push_warning(diagnostics: &mut Vec<Finding>, code: &str, message: String, targets: Vec<String>) {
    diagnostics.push(case_finding(
        format!("mechanical:{code}"),
        Severity::Warning,
        message,
        targets,
    ));
}

fn shell_index(bodies: &[CaseIR], role: BodyRole) -> Option<usize> {
    bodies.iter().position(|shell| shell.body.role == role)
}
