//! Rigid-mount enclosure architecture compiler (integrated plate frame, middle frame, sheet spacers).
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, apply_opening_allowance,
    build_base_enclosure, emit_suspension_and_closure_joints, push_spacer_bodies,
};
use crate::mechanical::joints::JointKind;

pub(super) struct RigidCompiler {}

impl ArchitectureCompiler for RigidCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "rigid"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        let mut out = CompiledEnclosure::default();
        let (integrated, sheet_bottom, middle_frame) =
            crate::mechanical::rules::rigid_flags(ctx.config);
        let has_middle_frame = sheet_bottom && middle_frame && !integrated;

        build_base_enclosure(ctx, false, integrated, sheet_bottom, middle_frame, &mut out);
        if sheet_bottom {
            push_spacer_bodies(ctx, &mut out);
        }
        emit_suspension_and_closure_joints(
            ctx,
            JointKind::RigidSupport,
            integrated,
            has_middle_frame,
            &mut out,
        );
        apply_opening_allowance(ctx, &mut out);
        out
    }
}
