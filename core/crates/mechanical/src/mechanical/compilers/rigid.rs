//! Rigid-mount enclosure architecture compiler (integrated plate frame, middle frame, sheet spacers).
use super::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, apply_opening_allowance,
    build_base_enclosure, effective_rigid_flags, emit_suspension_and_closure_joints, push_issue,
    push_spacer_bodies,
};
use crate::mechanical::joints::JointKind;
use crate::model::Severity;

pub(super) struct RigidCompiler {
    pub(super) pending_architecture: Option<&'static str>,
}

impl ArchitectureCompiler for RigidCompiler {
    fn name(&self) -> &'static str {
        if self.pending_architecture.is_some() {
            "rigid-pending"
        } else {
            "rigid"
        }
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        let mut out = CompiledEnclosure::default();
        if let Some(arch) = self.pending_architecture {
            push_issue(
                &mut out,
                "architecture-pending",
                Severity::Warning,
                &format!(
                    "Architecture '{arch}' currently routes through the rigid base compiler pending full Wave 5B compilation."
                ),
                vec![],
            );
        }

        let (integrated, sheet_bottom, middle_frame) = effective_rigid_flags(ctx.config);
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
