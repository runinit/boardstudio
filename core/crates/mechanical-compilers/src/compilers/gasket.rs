//! Gasket-mount enclosure architecture compiler (delegates to internal gasket generator).
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, build_base_enclosure, closure_joint,
};
use crate::mechanical::gasket::shared::{
    GasketSettings, GasketSpec, LiveGasketOutputsInput, build_live_gasket_outputs,
    closure_magnetic_hints, offset_step_interior, sanitized_nonneg,
};
use crate::mechanical::types::expanded_outline;
use crate::model::{
    BodyRole, CaseClosureSpec, Contour, Finding, GasketCarrier, GasketStyle, LiveGasketContext,
    LiveMagneticShell, MechanicalConfiguration, MechanicalStackLayer, PlateMode, ProjectDoc, Scope,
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
            .find(|b| b.body.role == BodyRole::BottomCase)
            .map(|b| {
                b.body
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
                                crate::model::RingSegment::Line { end }
                                | crate::model::RingSegment::Arc { end, .. } => end,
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
                    .collect()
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
            live_placement,
            ..
        } = staging;
        if let Some(lp) = live_placement {
            out.outer_shell_contours = lp.outer_shell_contours;
            out.live_gasket = lp.gasket;
            out.live_magnetic_shell = lp.magnetic_shell;
        }
        out.bodies = case.bodies;
        out.stack = stack;
        out.diagnostics = diagnostics;
        out.generated_hardware = generated_hardware;
        out.generated_materials = generated_materials;
        out.gasket_outputs = Some(super::shared::GasketCompiledOutputs {
            supports: gasket_supports,
            tracks: gasket_tracks,
            closure_sites,
            magnetic_rails,
        });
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

    fn post_prepare_validate(
        &self,
        resolver: &mut crate::mechanical::types::MechanicalResolver<'_>,
        component_volumes: &[(String, crate::model::CaseOpening)],
        prepared: &crate::model::PreparedCaseAssemblyIR,
    ) {
        crate::gasket::internal::motion::validation::validate_motion(
            resolver,
            component_volumes,
            prepared,
        );
    }
}

pub(crate) fn fallback_gasket_live_outputs(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
    frame_contours: &[Contour],
    stack: &[MechanicalStackLayer],
    bottom_contours: Option<&[Contour]>,
    spec: GasketSpec<'_>,
) -> (Vec<Contour>, LiveGasketContext, Option<LiveMagneticShell>) {
    let settings = GasketSettings::resolve(spec);
    let clearance = config.clearance.max(spec.compression.tolerance_mm).max(0.0);
    let compressed = spec.compression.free_thickness_mm * (1.0 - spec.compression.preload_ratio);
    let front = (spec.tuning.support_clearance_mm.unwrap_or(config.clearance)
        + spec.compression.tolerance_mm)
        .max(spec.compression.lateral_clearance_mm);
    let o_ring = spec.style == GasketStyle::ORing;
    let rail_inner = front
        + if o_ring {
            spec.compression.free_thickness_mm.clamp(1.5, 4.0) + clearance
        } else {
            0.0
        };
    let wall = spec.two_piece.map_or(config.wall_thickness, |tp| {
        config.wall_thickness.max(tp.bezel_margin)
    });
    let (step_rc, fallback_offset, pocket_depth, min_wall, is_magnetic) = match spec.closure {
        CaseClosureSpec::Magnets {
            diameter_mm: d,
            depth_mm: z,
            radial_clearance_mm: rc,
            ..
        } => (*rc, Some(rail_inner + 2.1 + clearance + d), *z, 1.0, true),
        CaseClosureSpec::MagneticRails {
            strip_width_mm: w,
            strip_depth_mm: z,
            recess_clearance_mm: rec,
            min_wall_mm: mw,
            radial_clearance_mm: rc,
            ..
        } => (*rc, Some(rail_inner + 2.0 * (mw + rec) + w), *z, *mw, true),
        _ => (0.0, None, 0.0, 0.0, false),
    };
    let step_dims = spec
        .two_piece
        .and_then(|tp| tp.lip.as_ref())
        .map(|lip| (lip.width, lip.radial_clearance))
        .or_else(|| is_magnetic.then_some((1.0, step_rc)));
    let groove_inner = step_dims.map_or(0.0, |(w, rc)| (wall + rc).max(w + rc + 0.4));
    let fallback_offset = fallback_offset
        .map(|base| base + groove_inner + 0.002)
        .filter(|o| o.is_finite());
    let outer_shell_contours = fallback_offset
        .filter(|&o| o > config.wall_thickness + config.clearance)
        .and_then(|o| expanded_outline(contours, o, document.revision).ok())
        .filter(|r| !r.is_empty())
        .or_else(|| {
            bottom_contours
                .filter(|r| r.iter().any(|c| !c.hole && c.points.len() >= 3))
                .map(<[Contour]>::to_vec)
        })
        .unwrap_or_else(|| frame_contours.to_vec());

    let carrier = if spec.plate_mode == PlateMode::Plateless && o_ring {
        GasketCarrier::Pcb
    } else {
        spec.carrier
    };
    let (carrier_bottom, carrier_top) = match carrier {
        GasketCarrier::Plate => (
            config.plate_to_pcb,
            config.plate_to_pcb + config.plate_thickness,
        ),
        GasketCarrier::Pcb => (-config.pcb_thickness, 0.0),
    };
    let (contact, seam) = (carrier_bottom - compressed, carrier_top + compressed);
    let parting = spec
        .two_piece
        .and_then(|tp| tp.parting_seam_z)
        .unwrap_or(seam);
    let occupied_bottom = stack
        .iter()
        .filter(|l| matches!(l.id.as_str(), "pcb" | "bottom-foam" | "battery"))
        .map(|l| l.z)
        .fold(-config.pcb_thickness, f64::min);
    let floor = crate::mechanical::datums::gasket_floor_and_bottom(
        config,
        &settings,
        -config.pcb_thickness,
        occupied_bottom,
        spec.compression.downward_travel_mm,
    )
    .0;
    let tower_width = fallback_offset.unwrap_or(config.wall_thickness + config.clearance)
        - spec.compression.tolerance_mm
        - front;
    let bezel_top = spec.two_piece.map_or(
        if spec.plate_mode == PlateMode::Plateless {
            8.0
        } else {
            8.5
        },
        |tp| tp.bezel_top_height,
    );
    let roof = bezel_top
        .max(parting + pocket_depth + min_wall)
        .max(parting + settings.hardware.roof);
    let step_interior = if is_magnetic {
        offset_step_interior(&outer_shell_contours, groove_inner)
    } else {
        Vec::new()
    };
    let (pockets, bar_rounded) = closure_magnetic_hints(config, spec.closure, parting);
    let (live_gasket, magnetic_shell) = build_live_gasket_outputs(LiveGasketOutputsInput {
        style: spec.style,
        carrier,
        is_magnetic,
        front,
        pad_inner: sanitized_nonneg(front) + 0.5,
        tower_width,
        floor,
        contact,
        seam: parting,
        roof,
        carrier_bottom,
        carrier_top,
        compressed,
        step_interior,
        top_cutouts: Vec::new(),
        gasket_grooves: Vec::new(),
        pockets,
        bar_rounded,
    });
    (outer_shell_contours, live_gasket, magnetic_shell)
}
