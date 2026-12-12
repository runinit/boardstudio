//! Gasket-mount enclosure architecture compiler (delegates to internal gasket generator).
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, build_base_enclosure, closure_joint,
};
use crate::model::{BodyRole, CaseClosureSpec, Finding, PlateMode, Scope, Severity};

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

impl ArchitectureCompiler for GasketCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "gasket"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        let mut out = CompiledEnclosure::default();
        let (integrated, sheet_bottom, middle_frame) =
            crate::mechanical::rules::rigid_flags(ctx.config);

        build_base_enclosure(ctx, true, integrated, sheet_bottom, middle_frame, &mut out);

        let mut staging =
            crate::mechanical::profiles::empty_assembly(ctx.document.revision, ctx.plate_contours);
        staging.case.bodies = std::mem::take(&mut out.bodies);
        staging.stack = std::mem::take(&mut out.stack);
        staging.diagnostics = std::mem::take(&mut out.diagnostics);
        staging.generation_blocked = ctx.prior_blocked || out.generation_blocked;

        crate::mechanical_checks::apply_allowance(ctx.config, &mut staging);
        // Capture shell openings before the shells are re-planned: the
        // replacement bottom/top are rebuilt from scratch, so the input can
        // no longer be read back off a body mid-build.
        let shell_openings: Vec<crate::model::CaseOpening> = staging
            .case
            .bodies
            .iter()
            .find(|b| b.body.role == Some(BodyRole::BottomCase))
            .map(|b| {
                let mut openings: Vec<crate::model::CaseOpening> = b
                    .body
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        crate::model::BodyOp::SubtractPrism {
                            id,
                            ring,
                            z_min,
                            z_max,
                            ..
                        } if id.starts_with("opening:") => {
                            let mut points = vec![ring.start];
                            points.extend(ring.segments.iter().map(|segment| match *segment {
                                crate::model::RingSegment::Line { end } => end,
                                crate::model::RingSegment::Arc { end, .. } => end,
                            }));
                            if points.last() == points.first() && points.len() > 1 {
                                points.pop();
                            }
                            Some(crate::model::CaseOpening {
                                points,
                                z: *z_min,
                                height: z_max - z_min,
                            })
                        }
                        _ => None,
                    })
                    .collect();
                if openings.is_empty() {
                    if let Some(legacy) = &b.body.openings {
                        openings = legacy.clone();
                    }
                }
                openings
            })
            .unwrap_or_default();
        if !staging.generation_blocked
            && let Err(message) = crate::mechanical::gasket::generate(
                ctx.document,
                ctx.config,
                crate::mechanical::gasket::shared::GasketSpec {
                    style: self.style,
                    carrier: self.carrier,
                    plate_mode: self.plate_mode,
                    compression: &self.compression,
                    closure: &self.closure,
                    tuning: &self.tuning,
                    pad: &self.pad,
                    two_piece: self.two_piece.as_ref(),
                },
                &mut staging,
                crate::mechanical::gasket::GasketInputs {
                    component_volumes: ctx.component_volumes,
                    keepouts: ctx.keepouts,
                    accepted_contours: ctx.contours,
                    shell_openings: &shell_openings,
                    resolve_author: &crate::resolve::resolve,
                },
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
        // Magnetic closure carries no screws or PCB drills, so stale saved
        // screw mounts must not project spurious PCB holes.
        let is_magnetic_closure = matches!(
            self.closure,
            CaseClosureSpec::Magnets { .. } | CaseClosureSpec::MagneticRails { .. }
        );
        if !is_magnetic_closure {
            for closure in ctx.config.active_closure_mounts() {
                let mount = &closure.mount;
                let keepout =
                    mount.boss_diameter.unwrap_or(mount.hole_diameter) + 2.0 * ctx.config.clearance;
                let needs_pcb_hole = ctx.contours.is_empty()
                    || crate::mechanical::clearance::overlaps_pcb(mount.at, keepout, ctx.contours);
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

        // `generate`/`apply_allowance` are typed on `MechanicalAssembly`
        // while compilers emit `CompiledEnclosure`; the staging assembly is
        // that type boundary. Everything moves (no payload copies): fields
        // are `mem::take`n in above and destructured out here.
        let crate::model::MechanicalAssembly {
            case,
            stack,
            diagnostics,
            generated_hardware,
            generated_materials,
            gasket_supports,
            gasket_tracks,
            closure_sites,
            magnetic_rails,
            suggested_mounts,
            plate_contours,
            nominal_plate_contours,
            generation_blocked,
            ..
        } = staging;
        out.bodies = case.bodies;
        out.stack = stack;
        out.diagnostics = diagnostics;
        out.generated_hardware = generated_hardware;
        out.generated_materials = generated_materials;
        out.gasket_supports = gasket_supports;
        out.gasket_tracks = gasket_tracks;
        out.closure_sites = closure_sites;
        out.magnetic_rails = magnetic_rails;
        out.suggested_mounts = Some(suggested_mounts);
        out.plate_contours = Some(plate_contours);
        // A plateless build has no switch plate to fabricate: clear even the
        // nominal pre-gasket plate so FR4 export stays empty.
        out.nominal_plate_contours = Some(if self.plate_mode == PlateMode::Plateless {
            Vec::new()
        } else {
            nominal_plate_contours
        });
        out.generation_blocked = generation_blocked;
        out
    }
}
