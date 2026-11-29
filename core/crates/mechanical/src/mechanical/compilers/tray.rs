//! Tray-mount enclosure architecture compiler.
use super::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, apply_opening_allowance,
    build_base_enclosure, emit_suspension_and_closure_joints, push_spacer_bodies,
};
use crate::mechanical::joints::JointKind;

pub(super) struct TrayCompiler;

impl ArchitectureCompiler for TrayCompiler {
    fn name(&self) -> &'static str {
        "tray"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        let mut out = CompiledEnclosure::default();
        let integrated = ctx.config.integrated_plate_frame;
        let sheet_bottom = super::super::rules::uses_sheet_bottom(ctx.config);
        let middle_frame = ctx.config.middle_frame.unwrap_or(false);
        let has_middle_frame = sheet_bottom && middle_frame && !integrated;

        build_base_enclosure(ctx, false, integrated, sheet_bottom, middle_frame, &mut out);
        if sheet_bottom {
            push_spacer_bodies(ctx, &mut out);
        }
        emit_suspension_and_closure_joints(
            ctx,
            JointKind::TrayStandoff,
            integrated,
            has_middle_frame,
            &mut out,
        );
        apply_opening_allowance(ctx, &mut out);
        out
    }
}
