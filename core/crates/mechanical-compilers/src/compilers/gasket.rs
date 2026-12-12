//! Gasket-mount enclosure architecture compiler (delegates to internal gasket generator).
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, build_base_enclosure, closure_joint,
};
use crate::model::{CaseClosureSpec, Finding, PlateMode, Scope, Severity};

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

        if !staging.generation_blocked
            && let Err(message) = exact_shell_ops_for_lip_step(self, ctx, &staging, &mut out)
        {
            staging.generation_blocked = true;
            staging.diagnostics.push(Finding {
                id: "mechanical:gasket-lip".into(),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec!["bottom".into(), "top-case".into()],
            });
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

/// Deferred exact-shell stock, cavity, and alignment-lip/step ops for gasket
/// shells.
///
/// Legacy [`CaseFeature`](crate::model::CaseFeature)s cannot express a ring
/// groove, so an authored [`TwoPieceSpec`](crate::model::TwoPieceSpec) lip and
/// the magnetic-closure interlocking step lower through
/// [`lower_pending_exact_shells`](super::two_piece::lower_pending_exact_shells):
/// this only stages stock, cavity, and [`BodyOp::StepRabbet`](crate::model::BodyOp)
/// ops here, while mounts, features, and openings lower from the built bodies
/// themselves at the end of Stage 3. Housings without a lip or magnetic step
/// use the shared shell lowering at that stage.
fn exact_shell_ops_for_lip_step(
    compiler: &GasketCompiler,
    ctx: &CompileContext<'_>,
    staging: &crate::model::MechanicalAssembly,
    out: &mut CompiledEnclosure,
) -> Result<(), String> {
    use crate::model::{BodyOp, ExactRing};

    struct Step {
        width: f64,
        height: f64,
        radial_clearance: f64,
        vertical_clearance: f64,
    }
    // An explicitly authored lip wins; otherwise magnetic closure brings its
    // own interlocking step (Cherish-75: 3.0 mm tall).
    let step = compiler
        .two_piece
        .as_ref()
        .and_then(|spec| spec.lip.clone())
        .map(|lip| Step {
            width: lip.width,
            height: lip.height,
            radial_clearance: lip.radial_clearance,
            vertical_clearance: lip.vertical_clearance,
        })
        .or(match &compiler.closure {
            CaseClosureSpec::Magnets {
                step_height_mm,
                radial_clearance_mm,
                ..
            } => Some(Step {
                width: 1.0,
                height: *step_height_mm,
                radial_clearance: *radial_clearance_mm,
                vertical_clearance: 0.15,
            }),
            CaseClosureSpec::MagneticRails {
                step_height_mm,
                radial_clearance_mm,
                ..
            } => Some(Step {
                width: 1.0,
                height: *step_height_mm,
                radial_clearance: *radial_clearance_mm,
                vertical_clearance: 0.15,
            }),
            _ => None,
        });
    let Some(step) = step else {
        return Ok(());
    };
    if !step.width.is_finite()
        || !step.height.is_finite()
        || !step.radial_clearance.is_finite()
        || !step.vertical_clearance.is_finite()
        || step.width <= 0.0
        || step.height <= 0.0
        || step.radial_clearance < 0.0
        || step.vertical_clearance < 0.0
    {
        return Err(
            "The gasket alignment lip/step needs finite positive width/height and nonnegative clearances."
                .into(),
        );
    }
    let bottom = staging
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.id == "bottom")
        .ok_or_else(|| "Generated gasket case is missing its bottom body".to_string())?;
    let top = staging
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.id == "top-case")
        .ok_or_else(|| "Generated gasket case is missing its top-case body".to_string())?;
    let parting = top.body.z.unwrap_or(0.0);
    let bezel_top = parting + top.body.thickness;
    let bottom_z = bottom.body.z.unwrap_or(0.0);
    let floor_z = bottom_z + bottom.body.thickness;
    let wall = bottom
        .body
        .wall_thickness
        .unwrap_or(ctx.config.wall_thickness);
    if step.width >= wall || step.radial_clearance >= step.width {
        return Err(
            "The gasket alignment lip/step and its clearance must fit within the mating wall."
                .into(),
        );
    }
    let lip_top = parting + step.height;
    if lip_top + step.vertical_clearance >= bezel_top {
        return Err(
            "The gasket alignment lip/step and its clearance must fit below the bezel top.".into(),
        );
    }
    let outer: Vec<crate::model::Contour> = bottom
        .contours
        .iter()
        .filter(|ring| !ring.hole)
        .cloned()
        .collect();
    if outer.is_empty() {
        return Err("Generated gasket case is missing its outer shell contour.".into());
    }
    // Bottom stock runs through the lip tongue; the interior void matches the
    // legacy tray cavity (walls of `wall` around the full outer silhouette).
    let mut bottom_ops = Vec::new();
    for (index, ring) in outer.iter().enumerate() {
        bottom_ops.push(BodyOp::Extrude {
            id: format!("bottom-stock:{index}"),
            outer: ExactRing::from_polygon(&ring.points),
            holes: Vec::new(),
            z_min: bottom_z,
            z_max: lip_top,
            semantic: None,
        });
    }
    let mut inner = Vec::new();
    for ring in &outer {
        inner.extend(
            crate::case::offset_polygon(&ring.points, -wall, "gasket-alignment-step").map_err(
                |message| {
                    format!("The gasket alignment lip/step needs a hollowable shell: {message}")
                },
            )?,
        );
    }
    for (index, points) in inner.iter().enumerate() {
        bottom_ops.push(BodyOp::SubtractPrism {
            id: format!("cavity:{index}"),
            ring: ExactRing::from_polygon(points),
            z_min: floor_z,
            z_max: lip_top,
            semantic: None,
        });
    }
    super::shared::emit_alignment_lip_ops(
        Some(&mut bottom_ops),
        None,
        &super::shared::AlignmentLipRequest {
            outer: &outer,
            rabbet_rings: &[],
            seam_z: parting,
            tongue_height: step.height,
            groove_depth: 0.0,
            tongue_inset: step.width,
            groove_inset: 0.0,
        },
    );
    // The top bezel keeps its key/window holes; the rabbet groove mirrors the
    // tongue with radial and vertical clearance.
    let rabbet_rings = if step.radial_clearance == 0.0 {
        outer.clone()
    } else {
        crate::mechanical::types::expanded_outline(
            &outer,
            2.0 * step.radial_clearance,
            ctx.document.revision,
        )?
    };
    let top_holes: Vec<ExactRing> = top
        .contours
        .iter()
        .filter(|ring| ring.hole)
        .map(|ring| ExactRing::from_polygon(&ring.points))
        .collect();
    let mut top_ops = Vec::new();
    for (index, ring) in outer.iter().enumerate() {
        // Holes match their containing outer shell by start-point containment;
        // an unmatched hole joins the first shell so no window is dropped.
        let holes = top_holes
            .iter()
            .filter(|hole| {
                let owner = outer.iter().position(|candidate| {
                    boardstudio_contracts::polygon_contains(&candidate.points, hole.start)
                });
                owner == Some(index) || (owner.is_none() && index == 0)
            })
            .cloned()
            .collect();
        top_ops.push(BodyOp::Extrude {
            id: format!("top-stock:{index}"),
            outer: ExactRing::from_polygon(&ring.points),
            holes,
            z_min: parting,
            z_max: bezel_top,
            semantic: None,
        });
    }
    let inset = step.width + step.radial_clearance;
    let depth = step.height + step.vertical_clearance;
    let groove_inner_offset = (wall + step.radial_clearance).max(inset + 0.4);
    for (index, ring) in rabbet_rings.iter().enumerate() {
        top_ops.push(super::shared::alignment_rabbet_op(
            index, ring, parting, depth, inset,
        ));
        // Restore the interior solid inside the annular tongue groove so upper
        // gasket seats and inboard magnet/screw pockets retain full stock from
        // the parting seam up to the bezel top.
        if let Ok(interior) = crate::case::offset_polygon(
            &ring.points,
            -groove_inner_offset,
            "gasket-alignment-interior",
        ) {
            for (sub, points) in interior.into_iter().enumerate() {
                let holes = top_holes
                    .iter()
                    .filter(|hole| boardstudio_contracts::polygon_contains(&points, hole.start))
                    .cloned()
                    .collect();
                top_ops.push(BodyOp::Extrude {
                    id: format!("alignment-interior:{index}:{sub}"),
                    outer: ExactRing::from_polygon(&points),
                    holes,
                    z_min: parting,
                    z_max: parting + depth,
                    semantic: None,
                });
            }
        }
    }
    out.pending_exact_shells.push(("bottom".into(), bottom_ops));
    out.pending_exact_shells.push(("top-case".into(), top_ops));
    Ok(())
}
