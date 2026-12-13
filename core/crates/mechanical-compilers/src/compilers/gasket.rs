//! Gasket-mount enclosure architecture compiler (delegates to internal gasket generator).
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, build_base_enclosure, closure_joint,
};
use crate::mechanical::gasket::shared::{GasketSettings, GasketSpec, part_method};
use crate::mechanical::types::expanded_outline;
use crate::model::{
    BodyRole, CaseClosureSpec, Contour, ExplosionGroup, Finding, GasketCarrier, GasketStyle,
    LiveGasketContext, LiveGasketTower, LiveMagneticShell, MagneticRailEndCap, MagneticRailProfile,
    MechanicalConfiguration, MechanicalStackLayer, PlateMethod, PlateMode, ProjectDoc, Scope,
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
                let openings: Vec<crate::model::CaseOpening> = b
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

fn sanitized_nonneg(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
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
    let step_dims = spec
        .two_piece
        .and_then(|tp| tp.lip.as_ref())
        .map(|lip| (lip.width, lip.radial_clearance))
        .or(match spec.closure {
            CaseClosureSpec::Magnets {
                radial_clearance_mm,
                ..
            }
            | CaseClosureSpec::MagneticRails {
                radial_clearance_mm,
                ..
            } => Some((1.0, *radial_clearance_mm)),
            _ => None,
        });
    let groove_inner = step_dims.map_or(0.0, |(w, rc)| (wall + rc).max(w + rc + 0.4));
    let fallback_offset = match spec.closure {
        CaseClosureSpec::Magnets { diameter_mm, .. } => {
            Some(rail_inner + 2.1 + clearance + diameter_mm + groove_inner + 0.002)
        }
        CaseClosureSpec::MagneticRails {
            strip_width_mm,
            recess_clearance_mm,
            min_wall_mm,
            ..
        } => Some(
            rail_inner
                + 2.0 * (min_wall_mm + recess_clearance_mm)
                + strip_width_mm
                + groove_inner
                + 0.002,
        ),
        _ => None,
    }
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
    let width = fallback_offset.unwrap_or(config.wall_thickness + config.clearance)
        - spec.compression.tolerance_mm
        - front;
    let tower =
        (!o_ring && width.is_finite() && width > 0.0 && contact > floor).then(|| LiveGasketTower {
            inner: front,
            width,
            extra_length: if spec.style == GasketStyle::GasketSock {
                1.8
            } else {
                1.0
            },
            z_band: (floor, contact),
        });
    let live_gasket = LiveGasketContext {
        style: spec.style,
        pad_inner: sanitized_nonneg(front) + 0.5,
        upper_z_band: (!o_ring
            && compressed.is_finite()
            && compressed > 0.0
            && carrier_top.is_finite())
        .then_some((carrier_top, carrier_top + compressed)),
        tadpole_stem: (spec.style == GasketStyle::Tadpole && carrier_top > carrier_bottom).then(
            || {
                let group = match carrier {
                    GasketCarrier::Plate => ExplosionGroup::Plate,
                    GasketCarrier::Pcb => ExplosionGroup::Pcb,
                };
                ((carrier_bottom, carrier_top), group)
            },
        ),
        tower,
    };
    let magnetic_shell = match spec.closure {
        CaseClosureSpec::Magnets {
            depth_mm,
            diameter_mm,
            ..
        } => {
            let r = (diameter_mm + 0.1) / 2.0;
            Some((
                *depth_mm,
                1.0,
                Some((
                    r,
                    (parting - depth_mm, parting),
                    (parting, parting + depth_mm),
                )),
            ))
        }
        CaseClosureSpec::MagneticRails {
            strip_depth_mm,
            min_wall_mm,
            ..
        } => Some((*strip_depth_mm, *min_wall_mm, None)),
        _ => None,
    }
    .map(|(pocket_depth, min_wall, pocket)| {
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
        let step_interior = if groove_inner > 0.0 {
            outer_shell_contours
                .iter()
                .filter(|r| !r.hole)
                .flat_map(|r| {
                    crate::case::offset_polygon(
                        &r.points,
                        -groove_inner,
                        "gasket-alignment-interior",
                    )
                    .unwrap_or_default()
                })
                .map(|points| Contour {
                    points,
                    hole: false,
                })
                .collect()
        } else {
            Vec::new()
        };
        let rounded = |part_id: &str| match spec.closure {
            CaseClosureSpec::MagneticRails {
                profile: MagneticRailProfile::Bar { end_cap },
                ..
            } => match end_cap {
                MagneticRailEndCap::Rounded => true,
                MagneticRailEndCap::Square => false,
                MagneticRailEndCap::Auto => *part_method(config, part_id) == PlateMethod::Cnc,
            },
            _ => false,
        };
        LiveMagneticShell {
            floor,
            seam: parting,
            roof,
            step_interior,
            top_cutouts: Vec::new(),
            gasket_grooves: Vec::new(),
            magnet_pocket_radius: pocket.map(|(r, _, _)| r),
            lower_pocket: pocket.map(|(_, lo, _)| lo),
            upper_pocket: pocket.map(|(_, _, hi)| hi),
            lower_bar_rounded: rounded("bottom"),
            upper_bar_rounded: rounded("top-case"),
        }
    });
    (outer_shell_contours, live_gasket, magnetic_shell)
}
