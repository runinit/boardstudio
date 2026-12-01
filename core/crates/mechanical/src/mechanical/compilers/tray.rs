//! Tray-mount enclosure architecture compiler.
use super::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, add_tray_plate_driver_holes,
    apply_opening_allowance, build_base_enclosure, emit_suspension_and_closure_joints,
    emit_tray_monolithic_joints, emit_tray_stack_joints, push_spacer_bodies, raise_tray_rim,
};
use crate::mechanical::joints::JointKind;

pub(super) struct TrayCompiler;

impl ArchitectureCompiler for TrayCompiler {
    #[cfg(test)]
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
        if !integrated && !sheet_bottom {
            // Monolithic tub: raise the perimeter wall to the configured rim
            // top instead of stopping flush at the plate underside.
            raise_tray_rim(ctx, &mut out);
        }
        if sheet_bottom {
            push_spacer_bodies(ctx, &mut out);
        }
        if integrated {
            emit_suspension_and_closure_joints(
                ctx,
                JointKind::TrayStandoff,
                integrated,
                has_middle_frame,
                &mut out,
            );
        } else if has_middle_frame {
            emit_tray_stack_joints(ctx, &mut out);
        } else {
            emit_tray_monolithic_joints(ctx, &mut out);
        }
        apply_opening_allowance(ctx, &mut out);
        if !integrated {
            add_tray_plate_driver_holes(ctx, &mut out);
        }
        out
    }
}
