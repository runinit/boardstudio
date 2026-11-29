//! Gasket-mount enclosure architecture compiler (delegates to internal gasket generator).
use super::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, build_base_enclosure, closure_joint,
};
use crate::model::{Finding, GasketStyle, Scope, Severity};

pub(super) struct GasketCompiler {
    pub(super) style: GasketStyle,
}

impl ArchitectureCompiler for GasketCompiler {
    fn name(&self) -> &'static str {
        "gasket"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        let mut out = CompiledEnclosure::default();
        if self.style != GasketStyle::PoronStrip {
            out.diagnostics.push(Finding {
                id: "mechanical:gasket-style-fallback".into(),
                severity: Severity::Warning,
                scope: Scope::Case,
                message: "Selected gasket style uses the Poron strip generator until Wave 5A adds dedicated style compilation.".into(),
                target_ids: vec!["plate".into()],
            });
        }
        let integrated = ctx.config.integrated_plate_frame;
        let sheet_bottom = super::super::rules::uses_sheet_bottom(ctx.config);
        let middle_frame = ctx.config.middle_frame.unwrap_or(false);

        build_base_enclosure(ctx, true, integrated, sheet_bottom, middle_frame, &mut out);

        let mut staging = super::super::empty_assembly(ctx.document.revision, ctx.plate_contours);
        staging.case.bodies = std::mem::take(&mut out.bodies);
        staging.stack = std::mem::take(&mut out.stack);
        staging.diagnostics = std::mem::take(&mut out.diagnostics);
        staging.generation_blocked = ctx.prior_blocked || out.generation_blocked;

        crate::mechanical_checks::apply_allowance(ctx.config, &mut staging);
        if !staging.generation_blocked
            && let Err(message) = super::super::gasket::generate(
                ctx.document,
                ctx.config,
                &mut staging,
                ctx.component_volumes,
                ctx.keepouts,
                ctx.contours,
            )
        {
            staging.generation_blocked = true;
            staging.diagnostics.push(Finding {
                id: "mechanical:gasket-layout".into(),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec!["plate".into()],
            });
        }

        // Preserve PCB mount requirements for any saved gasket closure mounts
        // without adding duplicate mechanical mounts onto the gasket shells.
        for mount in ctx.config.closure_mounts.iter().flatten() {
            out.joints.push(closure_joint(
                mount,
                ctx.datums,
                ctx.config.clearance,
                "",
                Vec::new(),
                true,
            ));
        }

        out.bodies = staging.case.bodies;
        out.stack = staging.stack;
        out.diagnostics = staging.diagnostics;
        out.generated_hardware = staging.generated_hardware;
        out.generated_materials = staging.generated_materials;
        out.gasket_supports = staging.gasket_supports;
        out.gasket_tracks = staging.gasket_tracks;
        out.suggested_mounts = Some(staging.suggested_mounts);
        out.plate_contours = Some(staging.plate_contours);
        out.nominal_plate_contours = Some(staging.nominal_plate_contours);
        out.generation_blocked = staging.generation_blocked;
        out
    }
}
