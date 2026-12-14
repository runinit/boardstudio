//! Gasket-mount enclosure architecture compiler (delegates to internal gasket generator).
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, build_base_enclosure, closure_joint,
};
pub(crate) use crate::gasket::shared::fallback_gasket_live_outputs;
use crate::gasket::shared::{GasketSpec, closure_needs_pcb_hole};
use crate::model::{
    BodyOp, BodyRole, CaseClosureSpec, CaseOpening, Finding, PlateMode, RingSegment, Scope,
    Severity,
};

pub(super) struct GasketCompiler {
    pub(super) style: crate::model::GasketStyle,
    pub(super) carrier: crate::model::GasketCarrier,
    pub(super) plate_mode: PlateMode,
    pub(super) compression: crate::model::GasketCompressionSpec,
    pub(super) closure: CaseClosureSpec,
    pub(super) tuning: crate::model::GasketTuningSpec,
    pub(super) pad: crate::model::GasketPadSpec,
    pub(super) two_piece: Option<crate::model::TwoPieceSpec>,
}

fn bottom_shell_openings(bodies: &[crate::model::CaseIR]) -> Vec<CaseOpening> {
    bodies
        .iter()
        .find(|b| b.body.role == BodyRole::BottomCase)
        .map(|b| {
            b.body
                .ops
                .iter()
                .filter_map(|op| match op {
                    BodyOp::SubtractPrism {
                        id,
                        ring,
                        z_min,
                        z_max,
                        ..
                    } if id.starts_with("opening:") => {
                        let mut points = vec![ring.start];
                        points.extend(ring.segments.iter().map(|segment| match *segment {
                            RingSegment::Line { end } | RingSegment::Arc { end, .. } => end,
                        }));
                        if points.last() == points.first() && points.len() > 1 {
                            points.pop();
                        }
                        Some(CaseOpening {
                            points,
                            z: *z_min,
                            height: z_max - z_min,
                        })
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

impl ArchitectureCompiler for GasketCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "gasket"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        let mut out = CompiledEnclosure {
            generation_blocked: ctx.prior_blocked,
            gasket_outputs: Some(Default::default()),
            suggested_mounts: Some(Vec::new()),
            ..Default::default()
        };
        let (integrated, sheet_bottom, middle_frame) =
            crate::mechanical::rules::rigid_flags(ctx.config);

        build_base_enclosure(ctx, true, integrated, sheet_bottom, middle_frame, &mut out);

        let mut plate_contours = ctx.plate_contours.to_vec();
        let mut nominal_plate_contours = Vec::new();
        crate::mechanical_checks::apply_allowance_to(
            ctx.config,
            &mut plate_contours,
            &mut nominal_plate_contours,
            &mut out.bodies,
            &mut out.diagnostics,
            &mut out.generation_blocked,
        );
        out.plate_contours = Some(plate_contours);
        out.nominal_plate_contours = Some(nominal_plate_contours);

        // Capture shell openings before the shells are re-planned: the
        // replacement bottom/top are rebuilt from scratch, so the input can
        // no longer be read back off a body mid-build.
        let shell_openings = bottom_shell_openings(&out.bodies);
        if !out.generation_blocked
            && let Err(message) = crate::gasket::generate(
                ctx.document,
                ctx.config,
                GasketSpec {
                    style: self.style,
                    carrier: self.carrier,
                    plate_mode: self.plate_mode,
                    compression: &self.compression,
                    closure: &self.closure,
                    tuning: &self.tuning,
                    pad: &self.pad,
                    two_piece: self.two_piece.as_ref(),
                },
                &mut out,
                crate::gasket::GasketInputs {
                    component_volumes: ctx.component_volumes,
                    keepouts: ctx.keepouts,
                    accepted_contours: ctx.contours,
                    shell_openings: &shell_openings,
                    battery_has_gasket_clearance: ctx.datums.battery_recessed
                        || ctx.datums.battery_gasket_clearance > 1e-6,
                },
            )
        {
            out.generation_blocked = true;
            out.diagnostics.push(Finding {
                id: "mechanical:gasket-layout".into(),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec!["plate".into()],
            });
        }

        // Preserve PCB drill requirements for saved non-magnetic closure mounts
        // that `styles.rs` did not emit onto `out.joints` (e.g., fit-failed or
        // blocked-build mounts whose PCB hole must still be tracked).
        let is_magnetic_closure = matches!(
            self.closure,
            CaseClosureSpec::Magnets { .. } | CaseClosureSpec::MagneticRails { .. }
        );
        if !is_magnetic_closure {
            for closure in ctx.config.active_closure_mounts() {
                let mount = &closure.mount;
                if out.joints.iter().any(|joint| joint.id == mount.id) {
                    continue;
                }
                let needs_pcb_hole =
                    closure_needs_pcb_hole(mount, ctx.config.clearance, ctx.contours);
                out.joints.push(closure_joint(
                    mount,
                    ctx.datums,
                    ctx.config.clearance,
                    "",
                    Vec::new(),
                    needs_pcb_hole,
                ));
            }
        }

        // A plateless build has no switch plate to fabricate: clear even the
        // nominal pre-gasket plate so FR4 export stays empty.
        if self.plate_mode == PlateMode::Plateless {
            out.nominal_plate_contours = Some(Vec::new());
        }
        out
    }

    fn post_prepare_validate(
        &self,
        resolver: &mut crate::mechanical::types::MechanicalResolver<'_>,
        component_volumes: &[(String, CaseOpening)],
        prepared: &crate::model::PreparedCaseAssemblyIR,
    ) {
        crate::gasket::internal::motion::validation::validate_motion(
            resolver,
            component_volumes,
            prepared,
        );
    }
}
